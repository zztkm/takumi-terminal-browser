//! Page-sized, one-frame-in-flight experiment. No browser and no renderer timing claims.
mod batch;
pub(crate) mod compare;
pub(crate) mod scroll;
use crate::{
    console::{self, Port},
    diagnostics::Wire,
    fresh_id,
    input::{self, Reader},
    invalid, pair,
    size::{Pair, Sizes},
};
use batch::{ApcBatch, MAX_APCS};
use std::{
    hint::black_box,
    io::{self, IsTerminal},
    num::NonZeroU32 as Id,
    time::{Duration, Instant},
};
use takumi_terminal_browser::{
    graphics::{self, Pixels, Placement, Replies},
    response::{Parser, Reply},
};

const HELP: &str = "ttb bench [--pixels WxH] [--frames N] [--interval-ms N] [--expect-keys abc...] [--repair-resize] [--batch-apcs N] [--encode-only]\nRedirect stderr to a log. Alternates two cached RGBA pages. Default mode needs a dedicated Rex pane.\n--encode-only measures APC encoding without a terminal; use --pixels and --frames only.\n--batch-apcs 1..16 sets the maximum complete APCs per write (default 1, live only).\nDefaults: 1280x720, 8 frames, no interval. Max 3840x2160 (8,294,400 pixels), 120 frames,\n3000 ms interval, 120 s run. Expected keys are unique lowercase ASCII in the order sent.\nExit 0 completed, 1 I/O/protocol/usage error, 2 key mismatch. ACK is not presentation.";
const ACK_WAIT: Duration = Duration::from_secs(5);
const RUN_LIMIT: Duration = Duration::from_secs(120);

struct Config {
    pixels: Pair,
    frames: u32,
    interval: Duration,
    keys: Vec<u8>,
    repair: bool,
    encode_only: bool,
    batch_apcs: usize,
}
impl Config {
    fn parse(mut args: impl Iterator<Item = String>) -> io::Result<Self> {
        let mut cfg = Self {
            pixels: (1280, 720),
            frames: 8,
            interval: Duration::ZERO,
            keys: Vec::new(),
            repair: false,
            encode_only: false,
            batch_apcs: 1,
        };
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--repair-resize" => {
                    cfg.repair = true;
                    continue;
                }
                "--encode-only" => {
                    cfg.encode_only = true;
                    continue;
                }
                _ => (),
            }
            let val = args
                .next()
                .ok_or_else(|| invalid("missing bench option value"))?;
            let integer = |min, max| {
                val.parse::<u32>()
                    .ok()
                    .filter(|n| (min..=max).contains(n))
                    .ok_or_else(|| invalid("bench value out of range"))
            };
            match arg.as_str() {
                "--pixels" => {
                    cfg.pixels = pair(&val, 3840)?;
                    if cfg.pixels.1 > 2160 {
                        return Err(invalid("maximum page height is 2160"));
                    }
                }
                "--frames" => cfg.frames = integer(1, 120)?,
                "--interval-ms" => cfg.interval = Duration::from_millis(integer(0, 3000)?.into()),
                "--batch-apcs" => cfg.batch_apcs = integer(1, MAX_APCS as u32)? as usize,
                "--expect-keys" => {
                    let bytes = val.into_bytes();
                    if bytes.is_empty()
                        || bytes.len() > 26
                        || bytes
                            .iter()
                            .enumerate()
                            .any(|(i, b)| !b.is_ascii_lowercase() || bytes[..i].contains(b))
                    {
                        return Err(invalid(
                            "expected keys must be 1..26 distinct lowercase ASCII letters",
                        ));
                    }
                    cfg.keys = bytes;
                }
                _ => return Err(invalid("unknown bench option; see bench --help")),
            }
        }
        if cfg.encode_only
            && (cfg.repair
                || !cfg.interval.is_zero()
                || !cfg.keys.is_empty()
                || cfg.batch_apcs != 1)
        {
            return Err(invalid("--encode-only does not support live bench options"));
        }
        Ok(cfg)
    }
    fn log_ready(&self, raw: usize) {
        eprintln!(
            "READY pixels={}x{} raw={raw} frames={} interval_ms={} expected_keys={} mode={} repair_resize={} batch_apcs={}",
            self.pixels.0,
            self.pixels.1,
            self.frames,
            self.interval.as_millis(),
            self.keys.len(),
            if self.encode_only { "encode" } else { "rex" },
            self.repair,
            self.batch_apcs,
        );
    }
}

// Fixed marker colors for an independent pixel observer. No compression: page
// content does not change the payload size. Prepare both frames outside timing.
fn page((w, h): Pair, odd: bool) -> Vec<u8> {
    let mut data = Vec::with_capacity(w as usize * h as usize * 4);
    let border = (w.min(h) / 48).max(1);
    for y in 0..h {
        for x in 0..w {
            let rgb = if x < border || y < border || x >= w - border || y >= h - border {
                [19, 211, 117]
            } else if x > w / 8 && x < w - w / 8 && y % 48 < 4 {
                [38, 45, 58]
            } else if odd {
                [212, 100, 43]
            } else {
                [57, 99, 219]
            };
            data.extend([rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    data
}

#[derive(Default)]
struct Keys {
    expected: Vec<u8>,
    counts: [u32; 26],
    highest: Option<usize>,
    reversed: u32,
    unexpected: u32,
    in_send: u32,
}
impl Keys {
    fn see(&mut self, b: u8, writing: bool) {
        if let Some(rank) = self.expected.iter().position(|&k| k == b) {
            if self.counts[rank] == 0 {
                if self.highest.is_some_and(|h| rank < h) {
                    self.reversed += 1;
                }
                self.highest = Some(self.highest.map_or(rank, |h| h.max(rank)));
            }
            self.counts[rank] += 1;
            self.in_send += u32::from(writing);
        } else {
            self.unexpected += 1;
        }
    }
    fn results(&self) -> (u32, usize, u32) {
        let counts = &self.counts[..self.expected.len()];
        (
            counts.iter().sum(),
            counts.iter().filter(|&&n| n == 0).count(),
            counts.iter().map(|n| n.saturating_sub(1)).sum(),
        )
    }
}

struct Stream {
    parser: Parser,
    keys: Keys,
    sizes: Sizes,
    target: (Id, Option<Id>),
    ack: Option<(Instant, String)>,
    total: usize,
}
impl Stream {
    fn new(id: Id, expected: &[u8]) -> Self {
        Self {
            parser: Parser::default(),
            keys: Keys {
                expected: expected.into(),
                ..Default::default()
            },
            sizes: Sizes::default(),
            target: (id, Some(Id::MIN)),
            ack: None,
            total: 0,
        }
    }
    fn feed(&mut self, data: &[u8], writing: bool) -> io::Result<()> {
        self.total += data.len();
        if self.total > 1 << 20 {
            return Err(io::Error::other("bench input budget exceeded"));
        }
        for &b in data {
            if self.parser.pending_len() == 0 && (0x20..=0x7e).contains(&b) {
                self.keys.see(b, writing);
                continue;
            }
            if let Some(r) = self.parser.push(b) {
                match r {
                    Reply::Graphics {
                        image,
                        placement,
                        frame,
                        message,
                    } if image == self.target.0
                        && placement == self.target.1
                        && frame == self.target.1.is_none().then_some(Id::MIN) =>
                    {
                        self.ack = Some((Instant::now(), message))
                    }
                    _ => self.sizes.record(&r),
                }
            }
        }
        Ok(())
    }
    /// Stop at an absolute deadline even when ordinary input arrives continuously.
    fn until(
        &mut self,
        reader: &Reader,
        end: Instant,
        done: impl Fn(&Self) -> bool,
    ) -> io::Result<bool> {
        while !done(self) {
            let now = Instant::now();
            if now >= end {
                return Ok(false);
            }
            let Some(bytes) = reader.packet(end - now)? else {
                return Ok(false);
            };
            self.feed(&bytes, false)?;
        }
        Ok(true)
    }
    fn poll(&mut self, reader: &Reader) -> io::Result<()> {
        // Fairness in both directions; never wait for input in the write loop.
        for _ in 0..8 {
            let Some(bytes) = reader.packet(Duration::ZERO)? else {
                break;
            };
            self.feed(&bytes, true)?;
        }
        Ok(())
    }
}

struct Screen {
    out: Port,
    id: Id,
}
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.out.write(graphics::delete(self.id, None).as_bytes());
        let _ = self.out.write(b"\x1b[?25h\x1b[?1049l");
    }
}
fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}
fn percentile(samples: &[Duration], p: usize) -> f64 {
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    ms(sorted[(sorted.len() * p).div_ceil(100) - 1])
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Geometry {
    grid: Pair,
    cell: Pair,
    area: Pair,
    win: Pair,
}
impl Geometry {
    fn snapshot(out: Port, s: &mut Stream, reader: &Reader, stop: Instant) -> io::Result<Self> {
        s.sizes = Sizes::default();
        out.write(b"\x1b[14t\x1b[16t\x1b[18t")?;
        if !s.until(reader, stop.min(Instant::now() + ACK_WAIT), |s| {
            s.sizes.complete()
        })? {
            return Err(io::Error::other(
                "incomplete size snapshot; cannot verify geometry",
            ));
        }
        Ok(Self {
            grid: s.sizes.grid.unwrap(),
            cell: s.sizes.cell.unwrap(),
            area: s.sizes.area.unwrap(),
            win: out.cells()?,
        })
    }
    fn consistent(self) -> bool {
        self.win == self.grid
            && self.grid.0.checked_mul(self.cell.0) == Some(self.area.0)
            && self.grid.1.checked_mul(self.cell.1) == Some(self.area.1)
    }
    fn placement(self, id: Id) -> io::Result<Placement> {
        let (c, r) = self.grid;
        if c < 3 || r < 3 {
            return Err(invalid("bench needs at least 3x3 cells"));
        }
        Ok(Placement {
            id,
            columns: Id::new(c - 2).unwrap(),
            rows: Id::new(r - 2).unwrap(),
        })
    }
}

// Calibrate one cell at (1,1); put the bordered page at (2,2).
const ANCHOR: &[u8] = b"\x1b[H\x1b[48;2;251;13;193m \x1b[0m\x1b[2;2H";

fn ack(s: &mut Stream, reader: &Reader, deadline: Instant) -> io::Result<Instant> {
    if !s.until(reader, deadline, |s| s.ack.is_some())? {
        return Err(io::Error::other("no matching graphics ACK"));
    }
    let (at, msg) = s.ack.take().unwrap();
    if msg == "OK" {
        Ok(at)
    } else {
        Err(io::Error::other(msg))
    }
}

struct Timing {
    chunks: usize,
    bytes: usize,
    write_calls: usize,
    write: Duration,
    send: Duration,
    ack: Duration,
}
enum Upload<'a> {
    Whole(Pixels<'a>, Placement),
    Patch {
        origin: Pair,
        size: Pair,
        rgba: &'a [u8],
    },
}
fn transmit(
    upload: Upload<'_>,
    out: Port,
    s: &mut Stream,
    reader: &Reader,
    stop: Instant,
) -> io::Result<Timing> {
    transmit_batched(upload, 1, out, s, reader, stop)
}

fn transmit_batched(
    upload: Upload<'_>,
    batch_apcs: usize,
    out: Port,
    s: &mut Stream,
    reader: &Reader,
    stop: Instant,
) -> io::Result<Timing> {
    s.target.1 = match &upload {
        Upload::Whole(_, p) => Some(p.id),
        Upload::Patch { .. } => None,
    };
    let id = s.target.0;
    s.ack = None;
    let mut bytes = 0;
    let mut chunks = 0;
    let mut write_calls = 0;
    let mut write = Duration::ZERO;
    let start = Instant::now();
    let mut written = start;
    let mut batch = ApcBatch::new(batch_apcs, |data: &[u8]| {
        let t = Instant::now();
        let calls = out.write_counted(data)?;
        written = Instant::now();
        write += written - t;
        write_calls += calls;
        Ok(())
    });
    let send_chunk = |apc: &str| {
        if chunks % 8 == 0 {
            s.poll(reader)?;
            if Instant::now() >= stop {
                return Err(io::Error::other("bench run deadline during write"));
            }
        }
        batch.push(apc)?;
        bytes += apc.len();
        chunks += 1;
        Ok(())
    };
    match upload {
        Upload::Whole(px, p) => graphics::transfer(px, id, Some(p), Replies::Request, send_chunk)?,
        Upload::Patch { origin, size, rgba } => {
            graphics::patch_rgba(id, origin, size, rgba, Replies::Request, send_chunk)?
        }
    };
    batch.finish()?;
    let send = written - start;
    let observed = ack(s, reader, stop.min(written + ACK_WAIT)).map_err(|e| {
        io::Error::other(format!(
            "image {id}, placement {:?}: {bytes} bytes written in {:.3} ms: {e}",
            s.target.1,
            ms(send)
        ))
    })?;
    Ok(Timing {
        chunks,
        bytes,
        write_calls,
        write,
        send,
        ack: observed - start,
    })
}

fn frames(
    cfg: &Config,
    out: Port,
    reader: &Reader,
    s: &mut Stream,
    pages: &[Vec<u8>; 2],
) -> io::Result<()> {
    let id = s.target.0;
    let run = Instant::now();
    let stop = run + RUN_LIMIT;
    let mut sends = Vec::new();
    let mut acks = Vec::new();
    cfg.log_ready(pages[0].len());
    for n in 1..=cfg.frames {
        if Instant::now() >= stop {
            return Err(io::Error::other("bench run deadline"));
        }
        let pre = Geometry::snapshot(out, s, reader, stop)?;
        let (cols, rows) = pre.grid;
        let (cw, ch) = pre.cell;
        let (aw, ah) = pre.area;
        let p = pre.placement(Id::new(n).unwrap())?;
        out.write(ANCHOR)?;
        let data = &pages[((n - 1) % 2) as usize];
        eprintln!("begin frame={n} t_ms={:.3}", ms(run.elapsed()));
        let Timing {
            chunks: count,
            bytes,
            write_calls,
            write: write_time,
            send,
            ack: ack_time,
        } = transmit_batched(
            Upload::Whole(Pixels::Rgba(cfg.pixels.0, cfg.pixels.1, data), p),
            cfg.batch_apcs,
            out,
            s,
            reader,
            stop,
        )?;
        sends.push(send);
        acks.push(ack_time);
        let post = Geometry::snapshot(out, s, reader, stop)?;
        let coherent = pre == post && pre.consistent();
        if cfg.repair && pre != post && post.consistent() {
            // At most one correction; no retransmission and no retry storm during a drag.
            let put = graphics::put(id, post.placement(p.id)?, Replies::Request);
            let t = Instant::now();
            s.ack = None;
            out.write(ANCHOR)?;
            out.write(put.as_bytes())?;
            let at = ack(s, reader, stop.min(t + ACK_WAIT))?;
            eprintln!(
                "repair frame={n} put_bytes={} ack_ms={:.3} grid={}x{} cell={}x{}",
                put.len(),
                ms(at - t),
                post.grid.0,
                post.grid.1,
                post.cell.0,
                post.cell.1
            );
        }
        let (before, after) = (pre.win, post.win);
        eprintln!(
            "frame={n} chunks={count} wire={bytes} write_ms={:.3} send_ms={:.3} ack_ms={:.3} grid={cols}x{rows} cell={cw}x{ch} area={aw}x{ah} before={}x{} after={}x{} post_grid={}x{} post_cell={}x{} post_area={}x{} coherent={coherent} processed_send_keys={} t_ms={:.3} write_calls={write_calls}",
            ms(write_time),
            ms(send),
            ms(ack_time),
            before.0,
            before.1,
            after.0,
            after.1,
            post.grid.0,
            post.grid.1,
            post.cell.0,
            post.cell.1,
            post.area.0,
            post.area.1,
            s.keys.in_send,
            ms(run.elapsed())
        );
        s.until(reader, stop.min(Instant::now() + cfg.interval), |_| false)?;
    }
    // Finite grace period for the input-injection experiment, excluded from timings.
    s.until(
        reader,
        stop.min(Instant::now() + Duration::from_millis(300)),
        |_| false,
    )?;
    eprintln!(
        "summary n={} send_p50_ms={:.3} send_p95_ms={:.3} ack_p50_ms={:.3} ack_p95_ms={:.3}",
        sends.len(),
        percentile(&sends, 50),
        percentile(&sends, 95),
        percentile(&acks, 50),
        percentile(&acks, 95)
    );
    Ok(())
}

// Use the same pixel sequence as the live benchmark. The sink makes the APC
// bytes observable to the optimizer without copying them or doing any I/O.
fn encode_frames(cfg: &Config) -> io::Result<()> {
    let (w, h) = cfg.pixels;
    let pages = [page(cfg.pixels, false), page(cfg.pixels, true)];
    let id = Id::new(1_234_567_890).unwrap();
    let mut samples = Vec::with_capacity(cfg.frames as usize);
    for n in 1..=cfg.frames {
        let place = Placement {
            id: Id::new(n).unwrap(),
            columns: Id::new(80).unwrap(),
            rows: Id::new(24).unwrap(),
        };
        let data = &pages[((n - 1) % 2) as usize];
        let mut bytes = 0;
        let start = Instant::now();
        let chunks = graphics::transfer(
            Pixels::Rgba(w, h, data),
            id,
            Some(place),
            Replies::Request,
            |apc| {
                bytes += black_box(apc).len();
                Ok(())
            },
        )?;
        samples.push((start.elapsed(), chunks, bytes));
    }
    cfg.log_ready(pages[0].len());
    for (i, &(elapsed, chunks, bytes)) in samples.iter().enumerate() {
        eprintln!(
            "frame={} chunks={chunks} wire={bytes} encode_ms={:.3}",
            i + 1,
            ms(elapsed)
        );
    }
    let elapsed: Vec<_> = samples.iter().map(|s| s.0).collect();
    eprintln!(
        "summary n={} encode_p50_ms={:.3} encode_p95_ms={:.3}",
        samples.len(),
        percentile(&elapsed, 50),
        percentile(&elapsed, 95),
    );
    Ok(())
}

pub fn cli(mut args: impl Iterator<Item = String>) -> io::Result<u8> {
    let mut args = args.by_ref().peekable();
    if args.peek().is_some_and(|a| a == "--help") {
        println!("{HELP}");
        return Ok(0);
    }
    let cfg = Config::parse(args)?;
    if cfg.encode_only {
        encode_frames(&cfg)?;
        return Ok(0);
    }
    let out = Port::stdout()?;
    out.mode()?;
    if io::stderr().is_terminal() {
        return Err(invalid("redirect stderr to a log file for bench"));
    }
    let pages = [page(cfg.pixels, false), page(cfg.pixels, true)];
    let _out = console::output_mode(out)?;
    let mut w = Wire::new(out, false);
    let (_mode, reader) = input::start(&mut w, false, true)?;
    let id = fresh_id();
    let mut stream = Stream::new(id, &cfg.keys);
    let _screen = Screen { out, id };
    out.write(b"\x1b[?1049h\x1b[?25l")?;
    let result = frames(&cfg, out, &reader, &mut stream, &pages);
    let k = &stream.keys;
    let (seen, missing, duplicate) = k.results();
    eprintln!(
        "keys expected={} received={seen} missing={missing} duplicates={duplicate} out_of_order={} unexpected_printable={} processed_during_send={}",
        k.expected.len(),
        k.reversed,
        k.unexpected,
        k.in_send
    );
    result?;
    Ok(
        if !cfg.keys.is_empty() && (missing > 0 || duplicate + k.reversed + k.unexpected > 0) {
            2
        } else {
            0
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_and_fragmented_replies() {
        let mut s = Stream::new(Id::MIN, b"abcde");
        s.feed(b"a\x1b_Gi=1,p=2;OK\x1b\\b\x1b[6;20;", true).unwrap();
        assert!(s.ack.is_none());
        s.feed(b"10tdb!\x1b_Gi=1,p=1;OK\x1b\\c", false).unwrap();
        assert_eq!(s.ack.unwrap().1, "OK");
        assert_eq!(s.sizes.cell, Some((10, 20)));
        assert_eq!(s.keys.results(), (5, 1, 1));
        assert_eq!(
            (s.keys.reversed, s.keys.unexpected, s.keys.in_send),
            (1, 1, 2)
        );
    }
    #[test]
    fn edit_ack_is_for_root_of_this_image() {
        let mut s = Stream::new(Id::MIN, &[]);
        s.target.1 = None;
        s.feed(
            b"\x1b_Gi=1;OK\x1b\\\x1b_Gi=2,r=1;OK\x1b\\\x1b_Gi=1,r=2;OK\x1b\\",
            false,
        )
        .unwrap();
        assert!(s.ack.is_none());
        s.feed(b"\x1b_Gr=1,i=1;O", false).unwrap();
        s.feed(b"K\x1b\\", false).unwrap();
        assert_eq!(s.ack.unwrap().1, "OK");
    }
    #[test]
    fn cell_only_transition_is_observable() {
        let pre = Geometry {
            grid: (80, 24),
            cell: (8, 16),
            area: (640, 384),
            win: (80, 24),
        };
        let post = Geometry {
            cell: (12, 24),
            area: (960, 576),
            ..pre
        };
        assert!(pre.consistent() && post.consistent() && pre != post);
        assert!(
            !Geometry {
                area: pre.area,
                ..post
            }
            .consistent()
        );
        assert_eq!(post.placement(Id::MIN).unwrap().columns.get(), 78);
    }
    #[test]
    fn bounds_and_quantiles() {
        for (a, b) in [
            ("--frames", "0"),
            ("--batch-apcs", "0"),
            ("--batch-apcs", "17"),
            ("--pixels", "3840x2161"),
            ("--expect-keys", "aba"),
            ("--expect-keys", "a\n"),
        ] {
            assert!(Config::parse([a.into(), b.into()].into_iter()).is_err());
        }
        let d = [
            Duration::from_millis(3),
            Duration::from_millis(1),
            Duration::from_millis(2),
        ];
        assert_eq!(percentile(&d, 50), 2.);
        assert_eq!(percentile(&d, 95), 3.);
        let page = page((32, 32), false);
        assert_eq!(page.len(), 4096);
        assert_eq!(&page[..4], &[19, 211, 117, 255]);
    }
}
