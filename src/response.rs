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
                || self.pending.len() >= 1024
            {
                self.pending.clear();
            }
            self.pending.push(b);
            return None;
        }
        if self.pending.is_empty() {
            return None;
        }
        if self.pending.len() >= 1024 {
            self.pending.clear();
            return Some(Reply::Malformed);
        }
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
