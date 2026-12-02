//! 300 different viewports into one finite synthetic document. The GUI observer
//! decodes document rows, not an independently updated frame counter.
use super::*;
use std::{io::IsTerminal, thread};

const W: u32 = 1920;
const H: u32 = 1080;
const STEP: u32 = 19;
const FRAMES: u32 = 300;
const DOC: u32 = H + STEP * FRAMES;
// Mirror a 60-band ring so even a viewport crossing the seam needs only one put.
const RING: u32 = 60 * STEP;
const HELP: &str = "kitty-probe scroll cached|refill|ring|omit-band\nDedicated Rex console; redirect stderr. 300 cropped puts at 30 Hz, 1920x1080 source.\ncached preloads the entire document. refill reserves the same atlas but fills each new 19-row band before its put. ring uses a bounded mirrored atlas and refills outside the old and new viewports. Negative control omit-band leaves band 151 blank. Use scripts/Test-RexScroll.ps1 to measure visible IDs, not ACK FPS.";
fn color(y: u32) -> [u8; 4] {
    let b = y / STEP;
    [
        32 + 24 * (b & 7) as u8,
        32 + 24 * ((b >> 3) & 7) as u8,
        32 + 24 * ((b >> 6) & 7) as u8,
        255,
    ]
}
fn paint(data: &mut [u8], first: u32) {
    for (dy, row) in data
        .as_chunks_mut::<{ W as usize * 4 }>()
        .0
        .iter_mut()
        .enumerate()
    {
        let y = first + dy as u32;
        let tag = color(y);
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let c = if x < 64 {
                tag
            } else if y % 57 < 4 || (y % 57 < 19 && x % 211 < 95) {
                [48, 68, 89, 255]
            } else if (y / 57).is_multiple_of(2) {
                [217, 228, 241, 255]
            } else {
                [237, 240, 247, 255]
            };
            px.copy_from_slice(&c);
        }
    }
}
// At frame n the new band starts 1102 rows beyond its origin, i.e.
// beyond the current crop and also outside the previous crop modulo RING.
fn ring_band(n: u32) -> u32 {
    RING - STEP + (n - 1) * STEP
}
fn crop(
    out: Port,
    s: &mut Stream,
    r: &Reader,
    p: Placement,
    y: u32,
    stop: Instant,
) -> io::Result<usize> {
    s.target.1 = Some(p.id);
    s.ack = None;
    let cmd = graphics::crop_put(
        s.target.0,
        p,
        y,
        Id::new(W).unwrap(),
        Id::new(H).unwrap(),
        Replies::Request,
    );
    out.write(cmd.as_bytes())?;
    ack(s, r, stop.min(Instant::now() + ACK_WAIT))?;
    Ok(cmd.len())
}

pub(crate) fn cli(mut args: impl Iterator<Item = String>) -> io::Result<u8> {
    let mode = args.next();
    if mode.as_deref() == Some("--help") {
        println!("{HELP}");
        return Ok(0);
    }
    let ring = mode.as_deref() == Some("ring");
    let omit = mode.as_deref() == Some("omit-band");
    let refill = match (mode.as_deref(), args.next()) {
        (Some("cached"), None) => false,
        (Some("refill" | "ring" | "omit-band"), None) => true,
        _ => return Err(invalid(HELP)),
    };
    let out = Port::stdout()?;
    out.mode()?;
    if io::stderr().is_terminal() {
        return Err(invalid("redirect stderr for scroll"));
    }
    let _out = console::output_mode(out)?;
    let mut w = Wire::new(out, false);
    let (_mode, r) = input::start(&mut w, false, true)?;
    let id = fresh_id();
    let mut s = Stream::new(id, &[]);
    let stop = Instant::now() + RUN_LIMIT;
    let _screen = Screen { out, id };
    out.write(b"\x1b[?1049h\x1b[?25l")?;
    let geo = Geometry::snapshot(out, &mut s, &r, stop)?;
    if !geo.consistent() {
        return Err(invalid("inconsistent scroll geometry"));
    }
    let p = geo.placement(Id::MIN)?;
    // Delimit the true viewport by two independently observable one-cell markers.
    out.write(
        format!(
            "\x1b[{};{}H\x1b[48;2;13;241;193m \x1b[0m",
            geo.grid.1, geo.grid.0
        )
        .as_bytes(),
    )?;
    out.write(ANCHOR)?;
    let height = if ring { 2 * RING } else { DOC };
    let mut atlas = vec![255; (W * height * 4) as usize];
    let rows = if ring {
        RING - STEP
    } else if refill {
        H
    } else {
        DOC
    };
    let seed_len = (W * rows * 4) as usize;
    paint(&mut atlas[..seed_len], 0);
    if ring {
        atlas.copy_within(..seed_len, (W * RING * 4) as usize);
    }
    let seed = transmit(
        Upload::Whole(Pixels::Rgba(W, height, &atlas), p),
        out,
        &mut s,
        &r,
        stop,
    )?;
    drop(atlas);
    crop(out, &mut s, &r, p, 0, stop)?;
    eprintln!(
        "READY mode={} grid={}x{} cell={}x{} seed_bytes={} seed_ack_ms={:.3}",
        mode.unwrap(),
        geo.grid.0,
        geo.grid.1,
        geo.cell.0,
        geo.cell.1,
        seed.bytes,
        ms(seed.ack)
    );
    let mut band = vec![0; (W * STEP * 4) as usize];
    let start = Instant::now() + Duration::from_millis(2000);
    for n in 1..=FRAMES {
        let due = start + Duration::from_secs_f64((n - 1) as f64 / 30.);
        thread::sleep(due.saturating_duration_since(Instant::now()));
        let begin = Instant::now();
        let mut bytes = 0;
        if refill && !(omit && n == 151) {
            let doc_y = if ring {
                ring_band(n)
            } else {
                H + STEP * (n - 1)
            };
            paint(&mut band, doc_y);
            for copy in 0..if ring { 2 } else { 1 } {
                let y = if ring {
                    doc_y % RING + copy * RING
                } else {
                    doc_y
                };
                bytes += transmit(
                    Upload::Patch {
                        origin: (0, y),
                        size: (W, STEP),
                        rgba: &band,
                    },
                    out,
                    &mut s,
                    &r,
                    stop,
                )?
                .bytes;
            }
        }
        let after_band = Instant::now();
        let offset = if ring { (n * STEP) % RING } else { n * STEP };
        let put = crop(out, &mut s, &r, p, offset, stop)?;
        let end = Instant::now();
        eprintln!(
            "frame={n} y={} band_bytes={bytes} put_bytes={put} start_ms={:.3} band_ms={:.3} done_ms={:.3}",
            n * STEP,
            ms(begin - start),
            ms(after_band - begin),
            ms(end - start)
        );
    }
    if Geometry::snapshot(out, &mut s, &r, stop)? != geo {
        return Err(invalid("geometry changed: invalidate scroll measurement"));
    }
    thread::sleep(Duration::from_millis(350));
    eprintln!("complete frames={FRAMES}");
    Ok(0)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ring_preserves_both_viewports_across_wraps() {
        let mut atlas = vec![None; (2 * RING) as usize];
        for y in 0..RING - STEP {
            atlas[y as usize] = Some(y);
            atlas[(RING + y) as usize] = Some(y);
        }
        for n in 1..=FRAMES {
            let y = ring_band(n);
            for dy in 0..STEP {
                for i in [0, RING] {
                    atlas[(y % RING + dy + i) as usize] = Some(y + dy);
                }
            }
            for origin in [(n - 1) * STEP, n * STEP] {
                for row in 0..H {
                    assert_eq!(atlas[(origin % RING + row) as usize], Some(origin + row));
                }
            }
        }
    }
    #[test]
    fn visible_ids_and_exposed_rows() {
        for n in 0..=FRAMES {
            for (off, band) in [(8, 0), (540, 28), (1072, 56)] {
                let [r, g, b, _] = color(n * STEP + off);
                assert_eq!(
                    u32::from((r - 32) / 24)
                        + 8 * u32::from((g - 32) / 24)
                        + 64 * u32::from((b - 32) / 24),
                    n + band
                );
            }
        }
        assert_eq!(DOC, 6780);
    }
}
