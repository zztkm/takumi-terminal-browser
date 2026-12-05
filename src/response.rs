//! Incremental parser for the subset requested by this probe; not a keyboard decoder.
use std::num::NonZeroU32;

#[derive(Debug, PartialEq, Eq)]
pub enum Reply {
    Graphics {
        image: NonZeroU32,
        placement: Option<NonZeroU32>,
        frame: Option<NonZeroU32>,
        message: String,
    },
    AreaPixels(u32, u32),
    CellPixels(u32, u32),
    Cells(u32, u32),
    PrimaryAttributes,
    Other,
    Malformed,
}

fn number(s: &str) -> Option<NonZeroU32> {
    s.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| s.parse().ok())
        .flatten()
}

fn graphics(body: &[u8]) -> Option<Reply> {
    let (keys, msg) = std::str::from_utf8(body).ok()?.split_once(';')?;
    if msg.is_empty() || !msg.bytes().all(|b| (32..127).contains(&b)) {
        return None;
    }
    let (mut image, mut placement, mut frame) = (None, None, None);
    for key in keys.split(',') {
        let (k, v) = key.split_once('=')?;
        match k {
            "i" if image.is_none() => image = Some(number(v)?),
            "p" if placement.is_none() => placement = Some(number(v)?),
            "r" if frame.is_none() => frame = Some(number(v)?),
            "I" => {
                number(v)?;
            }
            _ => return None,
        }
    }
    Some(Reply::Graphics {
        image: image?,
        placement,
        frame,
        message: msg.into(),
    })
}

fn csi(body: &[u8], final_byte: u8) -> Reply {
    let Ok(s) = std::str::from_utf8(body) else {
        return Reply::Malformed;
    };
    match final_byte {
        b'c' if s.strip_prefix('?').is_some_and(|p| {
            p.split(';')
                .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        }) =>
        {
            Reply::PrimaryAttributes
        }
        b't' => {
            let mut parts = s.split(';');
            let (Some(kind), Some(h), Some(w), None) = (
                parts.next(),
                parts.next().and_then(number),
                parts.next().and_then(number),
                parts.next(),
            ) else {
                return Reply::Malformed;
            };
            let (w, h) = (w.get(), h.get());
            match kind {
                "4" => Reply::AreaPixels(w, h),
                "6" => Reply::CellPixels(w, h),
                "8" => Reply::Cells(w, h),
                _ => Reply::Other,
            }
        }
        _ => Reply::Other,
    }
}

const MAX_PENDING: usize = 1024;

/// Byte-at-a-time parser for 7-bit Kitty APC and the CSI replies listed in
/// `Reply`. At most 1024 bytes are retained, excluding a terminating byte
/// that can be handled without buffering it.
#[derive(Default)]
pub struct Parser {
    pending: Vec<u8>,
}

impl Parser {
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    pub fn push(&mut self, b: u8) -> Option<Reply> {
        if b == 0x1b {
            // In APC, ESC may start ST. Else ESC resynchronizes after partial input.
            if !self.pending.starts_with(b"\x1b_G")
                || self.pending.ends_with(b"\x1b")
                || self.pending.len() >= MAX_PENDING
            {
                self.pending.clear();
            }
            self.pending.push(b);
            return None;
        }
        if self.pending.is_empty() {
            return None;
        }
        // A terminator (or a restart from an ESC already buffered) need not
        // fit in the buffer. Enforce the limit only if we will append below.
        if self.pending.starts_with(b"\x1b_G") && self.pending.ends_with(b"\x1b") {
            if b == b'\\' {
                let reply =
                    graphics(&self.pending[3..self.pending.len() - 1]).unwrap_or(Reply::Malformed);
                self.pending.clear();
                return Some(reply);
            }
            self.pending.clear();
            self.pending.push(0x1b);
        }
        match self.pending.as_slice() {
            b"\x1b" if b == b'[' || b == b'_' => (),
            b"\x1b_" if b == b'G' => (),
            buf if buf.starts_with(b"\x1b[") && (0x40..=0x7e).contains(&b) => {
                let reply = csi(&buf[2..], b);
                self.pending.clear();
                return Some(reply);
            }
            buf if buf.starts_with(b"\x1b[") && (0x20..=0x3f).contains(&b) => (),
            buf if buf.starts_with(b"\x1b_G") && (0x20..0x7f).contains(&b) => (),
            _ => {
                self.pending.clear();
                return Some(Reply::Other);
            }
        }
        if self.pending.len() >= MAX_PENDING {
            self.pending.clear();
            return Some(Reply::Malformed);
        }
        self.pending.push(b);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(p: &mut Parser, data: &[u8]) -> Vec<Reply> {
        data.iter().filter_map(|&b| p.push(b)).collect()
    }

    #[test]
    fn fragments_and_keyboard() {
        let input = b"k\x1b[A\x1b_Gp=1,i=31;OK\x1b\\z\x1b_Gi=31;ENOENT:no image\x1b\\\x1b[?1;2c";
        for split in 0..=input.len() {
            let mut p = Parser::default();
            let mut r = parse(&mut p, &input[..split]);
            r.extend(parse(&mut p, &input[split..]));
            assert_eq!(
                r,
                [
                    Reply::Other,
                    Reply::Graphics {
                        image: number("31").unwrap(),
                        placement: number("1"),
                        frame: None,
                        message: "OK".into()
                    },
                    Reply::Graphics {
                        image: number("31").unwrap(),
                        placement: None,
                        frame: None,
                        message: "ENOENT:no image".into()
                    },
                    Reply::PrimaryAttributes
                ]
            );
            assert_eq!(p.pending_len(), 0);
        }
    }

    #[test]
    fn sizes_and_malformed() {
        let mut p = Parser::default();
        assert_eq!(parse(&mut p,b"\x1b[4;600;800t\x1b[6;16;8t\x1b[8;40;80t\x1b[4;0;9t\x1b[4;4294967296;9t\x1b_Gi=0;OK\x1b\\\x1b_Gi=1,i=2;oops\x1b\\"),
            [Reply::AreaPixels(800,600),Reply::CellPixels(8,16),Reply::Cells(80,40),Reply::Malformed,Reply::Malformed,Reply::Malformed,Reply::Malformed]);
    }

    #[test]
    fn unrelated_csi_is_not_a_primary_attributes_reply() {
        let mut p = Parser::default();
        for bytes in [
            b"\x1b[c".as_slice(),
            b"\x1b[?c",
            b"\x1b[?;1c",
            b"\x1b[?1;?2c",
            b"\x1b[1;2c",
        ] {
            assert_eq!(parse(&mut p, bytes), [Reply::Other], "{bytes:?}");
            assert_eq!(p.pending_len(), 0);
        }
    }

    #[test]
    fn ids_require_positive_ascii_decimal() {
        let mut p = Parser::default();
        for fields in [
            "i=+1",
            "i= 1",
            "i=4294967296",
            "i=1,I=0",
            "i=1,p=0",
            "i=1,r=0",
            "p=1",
        ] {
            let apc = format!("\x1b_G{fields};OK\x1b\\");
            assert_eq!(
                parse(&mut p, apc.as_bytes()),
                [Reply::Malformed],
                "{fields}"
            );
            assert_eq!(p.pending_len(), 0);
        }
    }

    #[test]
    fn restarts_after_torn_sequences_and_rejects_non_protocol_bytes() {
        let mut p = Parser::default();
        for prefix in [b"\x1b[8;1;".as_slice(), b"\x1b_Gi=1;OK\x1b", b"\x1b_"] {
            assert!(parse(&mut p, prefix).is_empty());
            assert_eq!(parse(&mut p, b"\x1b[8;24;80t"), [Reply::Cells(80, 24)]);
            assert_eq!(p.pending_len(), 0);
        }
        for bytes in [
            b"\x1bO".as_slice(),
            b"\x1b_Z",
            b"\x1b[8;\0",
            b"\x1b_Gi=1;A\x7f",
        ] {
            assert_eq!(parse(&mut p, bytes), [Reply::Other], "{bytes:?}");
            assert_eq!(p.pending_len(), 0);
        }
    }

    #[test]
    fn exact_pending_limit_and_resync() {
        let mut p = Parser::default();
        let mut at_limit = b"\x1b_Gi=42;".to_vec();
        at_limit.resize(1023, b'x');
        assert!(parse(&mut p, &at_limit).is_empty());
        assert_eq!(p.push(0x1b), None);
        assert_eq!(p.pending_len(), 1024);
        assert_eq!(
            p.push(b'\\'),
            Some(Reply::Graphics {
                image: NonZeroU32::new(42).unwrap(),
                placement: None,
                frame: None,
                message: "x".repeat(1015),
            })
        );
        assert_eq!(p.pending_len(), 0);

        assert!(parse(&mut p, &at_limit).is_empty());
        assert_eq!(parse(&mut p, b"\x1b[8;9;12t"), [Reply::Cells(12, 9)]);
        assert_eq!(p.pending_len(), 0);

        at_limit.push(b'x');
        assert!(parse(&mut p, &at_limit).is_empty());
        assert_eq!(p.push(b'x'), Some(Reply::Malformed));
        assert_eq!(p.pending_len(), 0);

        // A full, unterminated APC must leave room for a fresh ESC.
        assert!(parse(&mut p, &at_limit).is_empty());
        assert_eq!(p.push(0x1b), None);
        assert!(p.pending_len() <= 1024);
        assert_eq!(parse(&mut p, b"[8;9;12t"), [Reply::Cells(12, 9)]);

        at_limit.clear();
        at_limit.extend_from_slice(b"\x1b[?");
        at_limit.resize(1024, b'1');
        assert!(parse(&mut p, &at_limit).is_empty());
        assert_eq!(p.push(b'c'), Some(Reply::PrimaryAttributes));
        assert_eq!(p.pending_len(), 0);
    }

    #[test]
    fn bounded_and_resyncs() {
        let mut p = Parser::default();
        parse(&mut p, b"\x1b_Gi=");
        for _ in 0..20000 {
            p.push(b'1');
            assert!(p.pending_len() <= 1024);
        }
        assert_eq!(
            parse(&mut p, b"\x1b_Gi=3;OK\x1b[6;12;6t"),
            [Reply::CellPixels(6, 12)]
        );
        assert!(parse(&mut p, b"\x1b_Gi=3;OK\x1b").is_empty());
        assert!(p.pending_len() > 0);
    }
}
