pub const PNG: &[u8] = include_bytes!("../fixtures/tiles.png");

/// Opaque gradient or a gradient with alternating alpha. Inputs here are fixed,
/// small fixture dimensions, never read from external data.
pub fn gradient(w: u16, h: u16, alpha: bool, swap: bool) -> Vec<u8> {
    let mut data = Vec::with_capacity(w as usize * h as usize * if alpha { 4 } else { 3 });
    for y in 0..h {
        for x in 0..w {
            let r = (u32::from(x) * 255 / u32::from(w - 1)) as u8;
            let g = (u32::from(y) * 255 / u32::from(h - 1)) as u8;
            data.extend(if swap { [255 - r, 32, g] } else { [r, g, 220] });
            if alpha {
                data.push(if (x / 4 + y / 4) % 2 == 0 { 245 } else { 65 });
            }
        }
    }
    data
}
#[test]
fn fixture_sizes() {
    assert_eq!(gradient(24, 16, false, false).len(), 24 * 16 * 3);
    let rgba = gradient(24, 16, true, false);
    assert_eq!(rgba.len(), 24 * 16 * 4);
    assert!(rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 128));
    assert_eq!(&PNG[..8], b"\x89PNG\r\n\x1a\n");
}
