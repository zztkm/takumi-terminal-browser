//! Decode the emitted Sixel subset to an independent raster of RGB percentages.
use crate::sixel;
use proptest::{collection::vec, prelude::*};
use std::iter::Peekable;

fn number(bytes: &mut Peekable<impl Iterator<Item = u8>>) -> usize {
    let mut n = 0_usize;
    assert!(bytes.peek().is_some_and(u8::is_ascii_digit));
    while let Some(b) = bytes.next_if(u8::is_ascii_digit) {
        n = n.checked_mul(10).unwrap() + usize::from(b - b'0');
    }
    n
}

fn decode(w: usize, h: usize, wire: &str) -> Vec<[usize; 3]> {
    let header = format!("\x1bP0;1;0q\"1;1;{w};{h}");
    let mut bytes = wire
        .strip_prefix(&header)
        .unwrap()
        .strip_suffix("\x1b\\")
        .unwrap()
        .bytes()
        .peekable();
    let mut palette = [None; 256];
    let mut raster = vec![None; w * h];
    let (mut x, mut y, mut color) = (0, 0, 0);
    while let Some(op) = bytes.next() {
        match op {
            b'#' => {
                color = number(&mut bytes);
                assert!(color < 240);
                if bytes.next_if_eq(&b';').is_some() {
                    assert_eq!(number(&mut bytes), 2); // RGB percentages
                    let rgb = std::array::from_fn(|_| {
                        assert_eq!(bytes.next(), Some(b';'));
                        let n = number(&mut bytes);
                        assert!(n <= 100);
                        n
                    });
                    assert!(palette[color].replace(rgb).is_none());
                }
            }
            b'$' => x = 0,
            b'-' => {
                x = 0;
                y += 6;
                assert!(y < h);
            }
            b'!' | b'?'..=b'~' => {
                let (count, mask) = if op == b'!' {
                    (number(&mut bytes), bytes.next().unwrap())
                } else {
                    (1, op)
                };
                assert!(count > 0 && count <= w - x);
                assert!((b'?'..=b'~').contains(&mask));
                let mask = mask - b'?';
                for row in 0..6 {
                    if mask & (1 << row) != 0 {
                        assert!(y + row < h, "painted below the requested raster");
                        for col in x..x + count {
                            let slot = &mut raster[(y + row) * w + col];
                            assert!(
                                slot.replace(palette[color].unwrap()).is_none(),
                                "double paint"
                            );
                        }
                    }
                }
                x += count;
            }
            _ => panic!("invalid Sixel byte {op}"),
        }
    }
    raster
        .into_iter()
        .map(|p| p.expect("unpainted pixel"))
        .collect()
}

fn nearest(pixel: [u8; 3]) -> [usize; 3] {
    // Minimize distance to the uniformly spaced points before converting the
    // chosen color to on-wire percentages. No use of the encoder's index math.
    let nearest_level = |pixel, intervals: i32| {
        (0..=intervals)
            .min_by_key(|i| (255 * i - i32::from(pixel) * intervals).abs())
            .unwrap()
    };
    if pixel[0] == pixel[1] && pixel[1] == pixel[2] {
        let level = nearest_level(pixel[0], 23);
        [(f64::from(level) * 100.0 / 23.0).round() as usize; 3]
    } else {
        pixel.map(|c| (nearest_level(c, 5) * 20) as usize)
    }
}

proptest! {
    #[test]
    fn raster_has_exactly_one_nearest_palette_color_per_pixel(
        w in 1..22usize, h in 1..20usize,
        colors in vec(prop_oneof![any::<[u8; 3]>(), any::<u8>().prop_map(|v| [v; 3])], 1..14),
        layout in vec(any::<u8>(), 418),
    ) {
        let pixels: Vec<_> = layout.iter().take(w * h)
            .map(|&i| colors[usize::from(i) % colors.len()]).collect();
        let rgb: Vec<_> = pixels.iter().flatten().copied().collect();
        let wire = sixel::encode(w as u32, h as u32, &rgb).unwrap();
        let expected: Vec<_> = pixels.into_iter().map(nearest).collect();
        prop_assert_eq!(decode(w, h, &wire), expected);
    }
}

#[test]
fn inclusive_dimension_and_area_limits() {
    for (w, h, len) in [
        (1, 1, Some(3)),
        (4096, 1, Some(12_288)),
        (1, 4096, Some(12_288)),
        (4096, 2025, Some(24_883_200)),
        (2025, 4096, Some(24_883_200)),
        (4096, 2026, None),
        (4097, 1, None),
        (1, 4097, None),
        (1, 0, None),
        (0, 1, None),
        (u32::MAX, u32::MAX, None),
    ] {
        assert_eq!(sixel::rgb_len(w, h), len, "{w}x{h}");
    }
}
