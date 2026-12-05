//! Opaque, square-pixel Sixel frames for Windows Terminal. No terminal state or I/O.
use std::{fmt::Write as _, io};

const COLORS: usize = 240; // 6×6×6 color cube + 24 grays
const MAX_WIRE: usize = 24 * 1024 * 1024;

pub fn rgb_len(width: u32, height: u32) -> Option<usize> {
    if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) || width * height > 8_294_400 {
        None
    } else {
        Some((width * height * 3) as usize)
    }
}

fn index([r, g, b]: [u8; 3]) -> u8 {
    if r == g && g == b {
        return 216 + ((u32::from(r) * 23 + 127) / 255) as u8;
    }
    let q = |c: u8| ((u16::from(c) + 25) / 51) as u8;
    q(r) * 36 + q(g) * 6 + q(b)
}

fn definition(i: usize) -> (usize, usize, usize) {
    if i >= 216 {
        let gray = ((i - 216) * 100 + 11) / 23;
        (gray, gray, gray)
    } else {
        (i / 36 * 20, i / 6 % 6 * 20, i % 6 * 20)
    }
}

fn rle(out: &mut String, mut mask: &[u8]) {
    while let Some((&first, _)) = mask.split_first() {
        let count = mask.iter().take_while(|&&x| x == first).count();
        let c = char::from(first + b'?');
        if count >= 4 {
            write!(out, "!{count}{c}").unwrap();
        } else {
            out.extend(std::iter::repeat_n(c, count));
        }
        mask = &mask[count..];
    }
}

/// Emit a single self-contained DCS. Every pixel is painted (P2=1 leaves only
/// the padding in the final six-row band transparent). No alpha or dithering.
pub fn encode(width: u32, height: u32, rgb: &[u8]) -> io::Result<String> {
    encode_bounded(width, height, rgb, MAX_WIRE)
}

fn encode_bounded(width: u32, height: u32, rgb: &[u8], budget: usize) -> io::Result<String> {
    if rgb_len(width, height) != Some(rgb.len()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid Sixel RGB dimensions or length",
        ));
    }
    let width = width as usize;
    let mut used = [false; COLORS];
    let pixels: Vec<_> = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&p| {
            let i = index(p);
            used[usize::from(i)] = true;
            i
        })
        .collect();
    let mut out = format!("\x1bP0;1;0q\"1;1;{width};{height}");
    let active: Vec<_> = (0..COLORS).filter(|&i| used[i]).collect();
    for &i in &active {
        let (r, g, b) = definition(i);
        write!(out, "#{i};2;{r};{g};{b}").unwrap();
    }
    let mut masks = vec![0_u8; width * COLORS];
    for (band, six) in pixels.chunks(width * 6).enumerate() {
        if band != 0 {
            out.push('-');
        }
        let mut end = [0; COLORS];
        for (y, row) in six.chunks_exact(width).enumerate() {
            for (x, &i) in row.iter().enumerate() {
                let i = usize::from(i);
                masks[i * width + x] |= 1 << y;
                end[i] = end[i].max(x + 1);
            }
        }
        let mut first = true;
        for &i in &active {
            if end[i] == 0 {
                continue;
            }
            if !first {
                out.push('$');
            }
            first = false;
            write!(out, "#{i}").unwrap();
            let mask = &mut masks[i * width..i * width + end[i]];
            rle(&mut out, mask);
            mask.fill(0);
            if out.len() + 2 > budget {
                return Err(io::Error::other("Sixel frame exceeds output budget"));
            }
        }
    }
    out.push_str("\x1b\\");
    Ok(out)
}

#[cfg(kani)]
mod proofs {
    use super::*;

    #[kani::proof]
    fn rgb_size_budget() {
        let (w, h): (u32, u32) = kani::any();
        let area = u64::from(w) * u64::from(h);
        let valid = w <= 4096 && h <= 4096 && area != 0 && area <= 8_294_400;
        if let Some(n) = rgb_len(w, h) {
            assert!(valid && n as u64 == area * 3);
        } else {
            assert!(!valid);
        }
        kani::cover!(area == 8_294_400 && valid, "exact area limit");
        kani::cover!(!valid, "rejected dimensions");
    }

    #[kani::proof]
    fn palette_index_in_bounds() {
        let pixel: [u8; 3] = kani::any();
        let i = usize::from(index(pixel));
        assert!(i < COLORS);
        let (r, g, b) = definition(i);
        assert!(r <= 100 && g <= 100 && b <= 100);
        kani::cover!(i == 239, "last palette slot");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_gaps_and_partial_last_band() {
        let mut rgb = vec![0; 2 * 7 * 3];
        for row in rgb.as_chunks_mut::<6>().0 {
            row[0] = 255;
        }
        assert_eq!(
            encode(2, 7, &rgb).unwrap(),
            "\x1bP0;1;0q\"1;1;2;7#180;2;100;0;0#216;2;0;0;0#180~$#216?~-#180@$#216?@\x1b\\"
        );
    }

    #[test]
    fn exact_wire_budget_includes_st() {
        assert_eq!(MAX_WIRE, 25_165_824); // 24 MiB
        let rgb = [0; 21];
        let frame = encode(1, 7, &rgb).unwrap();
        assert_eq!(encode_bounded(1, 7, &rgb, frame.len()).unwrap(), frame);
        assert!(encode_bounded(1, 7, &rgb, frame.len() - 1).is_err());
    }

    #[test]
    fn solid_color_runs_and_bounds() {
        assert_eq!(
            encode(20, 6, &[255; 360]).unwrap(),
            "\x1bP0;1;0q\"1;1;20;6#239;2;100;100;100#239!20~\x1b\\"
        );
        for (w, h, data) in [
            (0, 1, &[][..]),
            (4096, 4096, &[]),
            (u32::MAX, 1, &[]),
            (2, 2, &[0; 11]),
        ] {
            assert!(encode(w, h, data).is_err());
        }
    }
}
