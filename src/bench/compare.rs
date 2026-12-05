//! Paired experiments on identical opaque page content and translucent caret edges.
//! Each run starts with an ACKed full image. No playback or appended frames.
use super::{
    ANCHOR, Geometry, RUN_LIMIT, Screen, Stream, Timing, Upload, ms, percentile, transmit,
};
use crate::{
    console::{self, Port},
    diagnostics::Wire,
    fresh_id, input, invalid,
};
use std::{
    io::{self, IsTerminal},
    num::NonZeroU32 as Id,
    time::{Duration, Instant},
};
use takumi_terminal_browser::graphics::Pixels;

const W: usize = 1920;
const H: usize = 1080;
type Pixel = [u8; 4];
const HELP: &str = "ttb compare --mode full|dirty|auto --case blink|input|scroll|idle|mixed [--frames 1..120] [--hold-ms 0..3000]\nDedicated Rex console; redirect stderr. Fixed 1920x1080 RGBA. Warm full seed is logged separately.\nDirty edits the bounding rectangle of changed pixels; auto uses full at >=50% coverage.\nNo-change is a local skip (no ACK). A changed geometry or failed ACK invalidates the run.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Blink,
    Input,
    Scroll,
    Idle,
    Mixed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Full,
    Dirty,
    Auto,
}
struct Config {
    mode: Mode,
    case: Case,
    frames: u32,
    hold: Duration,
}
impl Config {
    fn parse(mut args: impl Iterator<Item = String>) -> io::Result<Self> {
        let (mut mode, mut case, mut frames, mut hold) = (None, None, 20, Duration::ZERO);
        while let Some(arg) = args.next() {
            let v = args
                .next()
                .ok_or_else(|| invalid("missing compare option value"))?;
            match arg.as_str() {
                "--mode" => {
                    mode = Some(match v.as_str() {
                        "full" => Mode::Full,
                        "dirty" => Mode::Dirty,
                        "auto" => Mode::Auto,
                        _ => return Err(invalid("bad mode")),
                    })
                }
                "--case" => {
                    case = Some(match v.as_str() {
                        "blink" => Case::Blink,
                        "input" => Case::Input,
                        "scroll" => Case::Scroll,
                        "idle" => Case::Idle,
                        "mixed" => Case::Mixed,
                        _ => return Err(invalid("bad case")),
                    })
                }
                "--frames" => {
                    frames = v
                        .parse()
                        .ok()
                        .filter(|n| (1..=120).contains(n))
                        .ok_or_else(|| invalid("bad frame count"))?
                }
                "--hold-ms" => {
                    hold = Duration::from_millis(
                        v.parse()
                            .ok()
                            .filter(|n| *n <= 3000)
                            .ok_or_else(|| invalid("bad hold time"))?,
                    )
                }
                _ => return Err(invalid("unknown compare option")),
            }
        }
        Ok(Self {
            mode: mode.ok_or_else(|| invalid("specify --mode"))?,
            case: case.ok_or_else(|| invalid("specify --case"))?,
            frames,
            hold,
        })
    }
}

// Deterministic render results, not damage hints. Scrolling moves the body
// by 19 source pixels beneath a fixed toolbar, NOT just the newly exposed strip.
fn render(case: Case, phase: usize) -> Vec<Pixel> {
    let mut pixels = Vec::with_capacity(W * H);
    let typed =
        (case == Case::Input && phase == 1) || (case == Case::Mixed && (1..=2).contains(&phase));
    let shift =
        usize::from((case == Case::Scroll && phase == 1) || (case == Case::Mixed && phase >= 2))
            * 19;
    for y in 0..H {
        for x in 0..W {
            let mut px = if !(5..W - 5).contains(&x) || !(5..H - 5).contains(&y) {
                [19, 211, 117, 255]
            } else if y < 96 {
                [196, 219, 239, 255]
            } else {
                let doc = y + shift;
                if doc % 73 < 6 && x % 367 < 275 {
                    [40, 60, 81, 255]
                } else if doc % 73 < 30 && x % 131 < 67 {
                    [95, 120, 147, 255]
                } else if (doc / 73) % 2 == 0 {
                    [227, 235, 243, 255]
                } else {
                    [202, 214, 234, 255]
                }
            };
            if (24..64).contains(&y) {
                let caret = 323 + usize::from(typed) * 32;
                if x >= caret && x < caret + 4 && !(phase == 1 && case == Case::Blink) {
                    px = if x == caret {
                        [32, 50, 72, 128]
                    } else {
                        [9, 27, 46, 255]
                    };
                }
                if typed
                    && (323..349).contains(&x)
                    && (!(327..345).contains(&x) || (40..45).contains(&y))
                {
                    px = [51, 34, 19, 255];
                }
            }
            pixels.push(px);
        }
    }
    pixels
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}
impl Rect {
    fn pack(self, src: &[Pixel], stride: usize, scratch: &mut Vec<Pixel>) {
        scratch.clear();
        scratch.reserve(self.w * self.h);
        for y in self.y..self.y + self.h {
            let i = y * stride + self.x;
            scratch.extend_from_slice(&src[i..i + self.w]);
        }
    }
}
fn damage(prev: &[Pixel], next: &[Pixel], stride: usize) -> Option<Rect> {
    debug_assert_eq!(prev.len(), next.len());
    debug_assert_eq!(prev.len() % stride, 0);
    let (mut x0, mut x1, mut y0, mut y1) = (stride, 0, usize::MAX, 0);
    for (y, (a, b)) in prev
        .chunks_exact(stride)
        .zip(next.chunks_exact(stride))
        .enumerate()
    {
        if a == b {
            continue;
        }
        y0 = y0.min(y);
        y1 = y + 1;
        // Only search outside the extent already known to be dirty.
        if let Some(x) = a[..x0].iter().zip(&b[..x0]).position(|(p, q)| p != q) {
            x0 = x;
        }
        if let Some(x) = a[x1..].iter().zip(&b[x1..]).rposition(|(p, q)| p != q) {
            x1 += x + 1;
        }
    }
    (y1 > 0).then(|| Rect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    })
}
#[derive(Debug, PartialEq)]
enum Plan {
    Full,
    Patch(Rect),
    Skip,
}
fn plan(mode: Mode, prev: &[Pixel], next: &[Pixel], stride: usize) -> Plan {
    if mode == Mode::Full {
        return Plan::Full;
    }
    match damage(prev, next, stride) {
        None => Plan::Skip,
        Some(r) if mode == Mode::Auto && r.w * r.h >= next.len().div_ceil(2) => Plan::Full,
        Some(r) => Plan::Patch(r),
    }
}

pub(crate) fn cli(args: impl Iterator<Item = String>) -> io::Result<u8> {
    let mut args = args.peekable();
    if args.peek().is_some_and(|a| a == "--help") {
        println!("{HELP}");
        return Ok(0);
    }
    let cfg = Config::parse(args)?;
    let out = Port::stdout()?;
    out.mode()?;
    if io::stderr().is_terminal() {
        return Err(invalid("redirect stderr for compare"));
    }
    let period = if cfg.case == Case::Mixed { 4 } else { 2 };
    let pages: Vec<_> = (0..period).map(|i| render(cfg.case, i)).collect();
    let mut scratch = Vec::new();
    let _out = console::output_mode(out)?;
    let mut wire = Wire::new(out, false);
    let (_mode, reader) = input::start(&mut wire, false, true)?;
    let id = fresh_id();
    let mut s = Stream::new(id, &[]);
    let stop = Instant::now() + RUN_LIMIT;
    let _screen = Screen { out, id };
    out.write(b"\x1b[?1049h\x1b[?25l")?;
    let geo = Geometry::snapshot(out, &mut s, &reader, stop)?;
    if !geo.consistent() {
        return Err(invalid("inconsistent initial geometry"));
    }
    let p = geo.placement(Id::MIN)?;
    out.write(ANCHOR)?;
    fn whole(page: &[Pixel]) -> Pixels<'_> {
        Pixels::Rgba(W as u32, H as u32, page.as_flattened())
    }
    let seed = transmit(
        Upload::Whole(whole(&pages[0]), p),
        out,
        &mut s,
        &reader,
        stop,
    )?;
    eprintln!(
        "seed mode={:?} case={:?} grid={}x{} cell={}x{} wire={} ack_ms={:.3}",
        cfg.mode,
        cfg.case,
        geo.grid.0,
        geo.grid.1,
        geo.cell.0,
        geo.cell.1,
        seed.bytes,
        ms(seed.ack)
    );
    s.until(&reader, stop.min(Instant::now() + cfg.hold), |_| false)?;
    let mut totals = Vec::new();
    let mut wire_sum = 0;
    for n in 1..=cfg.frames {
        if Instant::now() >= stop || Geometry::snapshot(out, &mut s, &reader, stop)? != geo {
            return Err(io::Error::other(
                "deadline or geometry changed: invalidate comparison",
            ));
        }
        let phase = n as usize % period;
        let next = &pages[phase];
        let t = Instant::now();
        let choice = plan(cfg.mode, &pages[(n as usize - 1) % period], next, W);
        let (op, raw, upload) = match choice {
            Plan::Full => ("full", W * H * 4, Some(Upload::Whole(whole(next), p))),
            Plan::Patch(r) => {
                r.pack(next, W, &mut scratch);
                (
                    "patch",
                    scratch.len() * 4,
                    Some(Upload::Patch {
                        origin: (r.x as u32, r.y as u32),
                        size: (r.w as u32, r.h as u32),
                        rgba: scratch.as_flattened(),
                    }),
                )
            }
            Plan::Skip => ("skip", 0, None),
        };
        let prep = t.elapsed();
        let (wire, chunks, send, ack) = if let Some(upload) = upload {
            let Timing {
                bytes,
                chunks,
                send,
                ack,
                ..
            } = transmit(upload, out, &mut s, &reader, stop)?;
            (bytes, chunks, send, Some(ack))
        } else {
            (0, 0, Duration::ZERO, None)
        };
        let total = t.elapsed();
        totals.push(total);
        wire_sum += wire;
        if Geometry::snapshot(out, &mut s, &reader, stop)? != geo {
            return Err(io::Error::other(
                "geometry changed during update: invalidate comparison",
            ));
        }
        eprintln!(
            "frame={n} phase={phase} op={op} raw={raw} wire={wire} chunks={chunks} prep_ms={:.3} send_ms={:.3} tx_ack_ms={} total_ms={:.3}",
            ms(prep),
            ms(send),
            ack.map_or_else(|| "NA".into(), |d| format!("{:.3}", ms(d))),
            ms(total)
        );
        s.until(&reader, stop.min(Instant::now() + cfg.hold), |_| false)?;
    }
    eprintln!(
        "summary n={} wire_sum={wire_sum} total_p50_ms={:.3} total_p95_ms={:.3}",
        totals.len(),
        percentile(&totals, 50),
        percentile(&totals, 95)
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bbox_reconstructs_edges_and_alpha() {
        let a = vec![[4; 4]; 35];
        for indices in [&[0][..], &[34], &[6, 28], &[9, 10, 24]] {
            let mut b = a.clone();
            for &i in indices {
                b[i][3] = 1;
            }
            let r = damage(&a, &b, 7).unwrap();
            let mut packed = Vec::new();
            r.pack(&b, 7, &mut packed);
            let mut composed = a.clone();
            for (j, row) in packed.chunks_exact(r.w).enumerate() {
                let i = (r.y + j) * 7 + r.x;
                composed[i..i + r.w].copy_from_slice(row);
            }
            assert_eq!(composed, b);
            assert_eq!(damage(&b, &a, 7), Some(r));
        }
        assert_eq!(plan(Mode::Auto, &a, &a, 7), Plan::Skip);
        assert_eq!(plan(Mode::Auto, &a, &[[0; 4]; 35], 7), Plan::Full);
    }
    #[test]
    fn fixtures_exercise_local_and_dense_updates() {
        for (case, expected) in [
            (
                Case::Blink,
                Some(Rect {
                    x: 323,
                    y: 24,
                    w: 4,
                    h: 40,
                }),
            ),
            (
                Case::Input,
                Some(Rect {
                    x: 323,
                    y: 24,
                    w: 36,
                    h: 40,
                }),
            ),
            (Case::Idle, None),
        ] {
            assert_eq!(damage(&render(case, 0), &render(case, 1), W), expected);
        }
        assert_eq!(
            plan(
                Mode::Auto,
                &render(Case::Scroll, 0),
                &render(Case::Scroll, 1),
                W
            ),
            Plan::Full
        );
    }
}
