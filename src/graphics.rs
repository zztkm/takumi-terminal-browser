//! Direct (t=d), uncompressed Kitty graphics using 7-bit APC and ST.
use crate::base64;
use std::{io, num::NonZeroU32 as Id};

pub enum Pixels<'a> {
    Rgb(u32, u32, &'a [u8]),
    Rgba(u32, u32, &'a [u8]),
    /// A complete PNG file; decoding/validation is the terminal's responsibility.
    Png(&'a [u8]),
}

#[derive(Clone, Copy)]
pub struct Placement {
    pub id: Id,
    pub columns: Id,
    pub rows: Id,
}

impl Placement {
    fn keys(self) -> String {
        format!("p={},c={},r={},C=1", self.id, self.columns, self.rows)
    }
}

fn apc(keys: &str, data: &str) -> String {
    format!("\x1b_G{keys};{data}\x1b\\")
}

pub fn query(id: Id) -> String {
    apc(&format!("a=q,t=d,f=24,s=1,v=1,i={id}"), "AAAA")
}

#[derive(Clone, Copy)]
pub enum Replies {
    Request,
    Quiet,
}
impl Replies {
    fn value(self) -> u8 {
        match self {
            Self::Request => 0,
            Self::Quiet => 2,
        }
    }
}

/// One callback per complete APC, in wire order. None = store without displaying.
/// Request replies only with an active receiver.
pub fn transfer(
    pixels: Pixels<'_>,
    id: Id,
    place: Option<Placement>,
    replies: Replies,
    send: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<usize> {
    let (format, dims, data) = match pixels {
        Pixels::Rgb(w, h, d) => (24, Some((w, h)), d),
        Pixels::Rgba(w, h, d) => (32, Some((w, h)), d),
        Pixels::Png(d) => (100, None, d),
    };
    let mut keys = format!(
        "a={},t=d,f={format},i={id},q={}",
        if place.is_some() { 'T' } else { 't' },
        replies.value()
    );
    if let Some((w, h)) = dims {
        let expected = (w as usize)
            .checked_mul(h as usize)
            .and_then(|n| n.checked_mul(format / 8));
        if expected != Some(data.len()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "raw dimensions do not match payload",
            ));
        }
        keys += &format!(",s={w},v={h}");
    }
    if data.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty image"));
    }
    if let Some(p) = place {
        keys += &format!(",{}", p.keys());
    }

    direct(&keys, data, replies, false, send)
}

fn patch_len((x, y): (u32, u32), (w, h): (u32, u32)) -> Option<usize> {
    x.checked_add(w)?;
    y.checked_add(h)?;
    if w == 0 || h == 0 {
        return None;
    }
    (w as usize).checked_mul(h as usize)?.checked_mul(4)
}

/// Edit the existing root frame in source pixel coordinates; no frame creation,
/// blending, placement changes or animation playback.
pub fn patch_rgba(
    id: Id,
    (x, y): (u32, u32),
    (w, h): (u32, u32),
    data: &[u8],
    replies: Replies,
    send: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<usize> {
    if patch_len((x, y), (w, h)) != Some(data.len()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid RGBA patch",
        ));
    }
    let keys = format!(
        "a=f,r=1,X=1,t=d,f=32,i={id},x={x},y={y},s={w},v={h},q={}",
        replies.value()
    );
    direct(&keys, data, replies, true, send)
}

fn direct(
    keys: &str,
    data: &[u8],
    replies: Replies,
    frame: bool,
    mut send: impl FnMut(&str) -> io::Result<()>,
) -> io::Result<usize> {
    // 3072 raw bytes => 4096 base64 bytes, no intermediate '=' padding.
    let chunks = data.chunks(3072);
    let count = chunks.len();
    let continuation = format!("{}q={}", if frame { "a=f," } else { "" }, replies.value());
    for (n, chunk) in chunks.enumerate() {
        let meta = if n == 0 { keys } else { &continuation };
        send(&apc(
            &format!("{meta},m={}", usize::from(n + 1 < count)),
            &base64::encode(chunk),
        ))?;
    }
    Ok(count)
}

pub fn put(id: Id, p: Placement, replies: Replies) -> String {
    apc(
        &format!("a=p,i={id},{},q={}", p.keys(), replies.value()),
        "",
    )
}

/// Replace a placement, displaying a subrectangle in source pixels.
pub fn crop_put(id: Id, p: Placement, y: u32, w: Id, h: Id, replies: Replies) -> String {
    apc(
        &format!(
            "a=p,i={id},{},x=0,y={y},w={w},h={h},q={}",
            p.keys(),
            replies.value()
        ),
        "",
    )
}

pub fn delete(id: Id, placement: Option<Id>) -> String {
    let target = match placement {
        Some(p) => format!("d=i,i={id},p={p}"),
        None => format!("d=I,i={id}"),
    };
    apc(&format!("a=d,{target},q=2"), "")
}

#[cfg(kani)]
mod proofs {
    use super::*;

    #[kani::proof]
    fn patch_geometry_and_byte_count() {
        let (x, y, w, h): (u32, u32, u32, u32) = kani::any();
        let len = patch_len((x, y), (w, h));
        let bytes = u128::from(w) * u128::from(h) * 4;
        let axis_limit = u64::from(u32::MAX);
        let fits = bytes != 0
            && bytes <= usize::MAX as u128
            && u64::from(x) + u64::from(w) <= axis_limit
            && u64::from(y) + u64::from(h) <= axis_limit;
        if let Some(n) = len {
            assert!(fits && n as u128 == bytes);
        } else {
            assert!(!fits);
        }
        kani::cover!(len.is_some(), "nonempty representable patch");
        kani::cover!(bytes > usize::MAX as u128, "byte-length overflow");
        kani::cover!(
            u64::from(y) + u64::from(h) > axis_limit,
            "bottom-edge overflow"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ID: Id = Id::new(31).unwrap();
    #[test]
    fn commands() {
        let p = Placement {
            id: Id::new(7).unwrap(),
            columns: ID,
            rows: ID,
        };
        assert_eq!(query(ID), "\x1b_Ga=q,t=d,f=24,s=1,v=1,i=31;AAAA\x1b\\");
        assert_eq!(
            put(ID, p, Replies::Quiet),
            "\x1b_Ga=p,i=31,p=7,c=31,r=31,C=1,q=2;\x1b\\"
        );
        assert_eq!(
            crop_put(ID, p, 19, ID, p.id, Replies::Request),
            "\x1b_Ga=p,i=31,p=7,c=31,r=31,C=1,x=0,y=19,w=31,h=7,q=0;\x1b\\"
        );
        assert!(delete(ID, Some(p.id)).contains("d=i,i=31,p=7,"));
        assert!(delete(ID, None).contains("d=I,i=31,"));
        let mut frames = Vec::new();
        transfer(
            Pixels::Rgb(1, 1, &[1, 2, 3]),
            ID,
            Some(p),
            Replies::Quiet,
            |s| {
                frames.push(s.to_owned());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            frames,
            ["\x1b_Ga=T,t=d,f=24,i=31,q=2,s=1,v=1,p=7,c=31,r=31,C=1,m=0;AQID\x1b\\"]
        );
    }

    #[test]
    fn boundaries() {
        for n in [1, 3071, 3072, 3073, 6144, 6145] {
            let data = vec![0xfa; n];
            let mut concat = String::new();
            let mut index = 0;
            let count = transfer(Pixels::Png(&data), ID, None, Replies::Quiet, |s| {
                let (meta, b64) = s.strip_suffix("\x1b\\").unwrap().split_once(';').unwrap();
                let last = (index + 1) * 3072 >= n;
                assert!(meta.ends_with(if last { "m=0" } else { "m=1" }));
                if index > 0 {
                    assert!(meta.starts_with("\x1b_Gq=2,m="));
                }
                assert!(b64.len() <= 4096);
                if !last {
                    assert_eq!(b64.len(), 4096);
                    assert!(!b64.contains('='));
                }
                concat.push_str(b64);
                index += 1;
                Ok(())
            })
            .unwrap();
            assert_eq!(count, n.div_ceil(3072));
            assert_eq!(concat, base64::encode(&data));
        }
    }

    #[test]
    fn root_patch_chunks_and_bounds() {
        let mut got = Vec::new();
        patch_rgba(ID, (5, 7), (769, 1), &[9; 3076], Replies::Request, |s| {
            got.push(s.to_owned());
            Ok(())
        })
        .unwrap();
        assert!(got[0].starts_with("\x1b_Ga=f,r=1,X=1,t=d,f=32,i=31,x=5,y=7,s=769,v=1,q=0,m=1;"));
        assert_eq!(got[1], "\x1b_Ga=f,q=0,m=0;CQkJCQ==\x1b\\");
        assert!(
            patch_rgba(
                ID,
                (u32::MAX, 0),
                (1, 1),
                &[0; 4],
                Replies::Quiet,
                |_| panic!()
            )
            .is_err()
        );
        assert!(patch_rgba(ID, (0, 0), (1, 2), &[0; 4], Replies::Quiet, |_| panic!()).is_err());
    }
    #[test]
    fn patch_requires_nonempty_pixels_and_representable_edges() {
        for (origin, size, data) in [
            ((0, 0), (0, 1), &[][..]),
            ((0, 0), (1, 0), &[]),
            ((0, u32::MAX), (1, 1), &[0; 4]),
        ] {
            let e = patch_rgba(ID, origin, size, data, Replies::Quiet, |_| {
                panic!("unexpected write")
            })
            .unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        }
        let last = u32::MAX - 1;
        assert_eq!(
            patch_rgba(
                ID,
                (last, last),
                (1, 1),
                &[0; 4],
                Replies::Quiet,
                |_| Ok(())
            )
            .unwrap(),
            1
        );
    }

    #[test]
    fn rejects_bad_lengths_before_output() {
        for p in [
            Pixels::Rgb(0, 1, &[]),
            Pixels::Rgba(1, 1, &[0; 3]),
            Pixels::Rgba(u32::MAX, u32::MAX, &[]),
        ] {
            assert!(transfer(p, ID, None, Replies::Quiet, |_| panic!("unexpected write")).is_err());
        }
    }
}
