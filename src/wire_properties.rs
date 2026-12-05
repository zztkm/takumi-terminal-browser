//! Public wire contracts; no console, subprocess or terminal needed.
use crate::{
    graphics::*,
    response::{Parser, Reply},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use proptest::{collection::vec, prelude::*};
use std::{collections::BTreeMap, io, num::NonZeroU32 as Id};

fn apc(s: &str) -> (BTreeMap<&str, &str>, &str) {
    let (meta, body) = s
        .strip_prefix("\x1b_G")
        .unwrap()
        .strip_suffix("\x1b\\")
        .unwrap()
        .split_once(';')
        .unwrap();
    let mut fields = BTreeMap::new();
    for pair in meta.split(',') {
        let (k, v) = pair.split_once('=').unwrap();
        assert!(fields.insert(k, v).is_none(), "duplicate {k}");
    }
    (fields, body)
}

proptest! {
    #[test]
    fn kitty_payload_matches_rfc4648(
        format in 0..4u8,
        units in prop_oneof![1..7000usize, 1022..1027usize, 767..771usize, 3070..3076usize, 6142..6147usize],
        seed in any::<[u8; 31]>(), show in any::<bool>(), quiet in any::<bool>(),
        id in 1..=u32::MAX,
    ) {
        let id = Id::new(id).unwrap();
        let channels = [1, 3, 4, 4][usize::from(format)];
        let data: Vec<u8> = seed.into_iter().cycle().take(units * channels).collect();
        let mut frames = Vec::new();
        let send = |s: &str| { frames.push(s.to_owned()); Ok(()) };
        let place = show.then_some(Placement { id: Id::new(2).unwrap(), columns: Id::new(5).unwrap(), rows: Id::new(7).unwrap() });
        let replies = if quiet { Replies::Quiet } else { Replies::Request };
        let w = units as u32;
        let count = if format == 3 {
            patch_rgba(id, (11, 13), (w, 1), &data, replies, send).unwrap()
        } else {
            let pixels = match format {
                0 => Pixels::Png(&data),
                1 => Pixels::Rgb(w, 1, &data),
                _ => Pixels::Rgba(w, 1, &data),
            };
            transfer(pixels, id, place, replies, send).unwrap()
        };
        let image = id.to_string();
        let b64 = STANDARD.encode(&data);
        let expected: Vec<_> = b64.as_bytes().chunks(4096).collect();
        prop_assert_eq!(count, expected.len());
        prop_assert_eq!(frames.len(), expected.len());
        for (n, (frame, want)) in frames.iter().zip(expected).enumerate() {
            let (mut meta, got) = apc(frame);
            prop_assert_eq!(got.as_bytes(), want);
            prop_assert_eq!(meta.remove("m"), Some(if n + 1 == count { "0" } else { "1" }));
            prop_assert_eq!(meta.remove("q"), Some(if quiet { "2" } else { "0" }));
            if format == 3 {
                prop_assert_eq!(meta.remove("a"), Some("f"));
            }
            if n == 0 {
                prop_assert_eq!(meta.remove("t"), Some("d"));
                prop_assert_eq!(meta.remove("i"), Some(image.as_str()));
                prop_assert_eq!(meta.remove("f"), Some(["100", "24", "32", "32"][usize::from(format)]));
                if format != 0 {
                    let width = w.to_string();
                    prop_assert_eq!(meta.remove("s"), Some(width.as_str()));
                    prop_assert_eq!(meta.remove("v"), Some("1"));
                }
                if format == 3 {
                    for (key, value) in [("r", "1"), ("X", "1"), ("x", "11"), ("y", "13")] {
                        prop_assert_eq!(meta.remove(key), Some(value));
                    }
                } else if show {
                    for (key, value) in [("a", "T"), ("p", "2"), ("c", "5"), ("r", "7"), ("C", "1")] {
                        prop_assert_eq!(meta.remove(key), Some(value));
                    }
                } else {
                    prop_assert_eq!(meta.remove("a"), Some("t"));
                }
            }
            prop_assert!(meta.is_empty());
        }
    }

    #[test]
    fn kitty_stops_on_first_write_error(chunks in 2..7usize, fail_at in 0..7usize, patch in any::<bool>()) {
        let data = vec![0; chunks * 3072];
        let fail_at = fail_at % chunks;
        let mut calls = 0;
        let send = |_: &str| {
            let call = calls;
            calls += 1;
            if call == fail_at { Err(io::Error::other("injected write error")) } else { Ok(()) }
        };
        let result = if patch {
            patch_rgba(Id::MIN, (0, 0), (768, chunks as u32), &data, Replies::Quiet, send)
        } else {
            transfer(Pixels::Png(&data), Id::MIN, None, Replies::Quiet, send)
        };
        prop_assert_eq!(calls, fail_at + 1);
        prop_assert_eq!(result.unwrap_err().to_string(), "injected write error");
    }

    #[test]
    fn raw_dimensions_match_wide_integer_model(
        w in prop_oneof![0..6u32, any::<u32>(), Just(u32::MAX)],
        h in prop_oneof![0..6u32, any::<u32>(), Just(u32::MAX)],
        x in prop_oneof![0..6u32, any::<u32>(), Just(u32::MAX)],
        y in prop_oneof![0..6u32, any::<u32>(), Just(u32::MAX)],
        n in 0..101usize, rgba in any::<bool>(),
    ) {
        let buf = [0; 100];
        let area = u128::from(w) * u128::from(h);
        let data = &buf[..n];
        let pixels = if rgba { Pixels::Rgba(w, h, data) } else { Pixels::Rgb(w, h, data) };
        let mut calls = 0;
        let got = transfer(pixels, Id::MIN, None, Replies::Request, |_| { calls += 1; Ok(()) });
        let valid = n != 0 && n as u128 == area * if rgba { 4 } else { 3 };
        prop_assert_eq!(got.is_ok(), valid);
        prop_assert_eq!(calls, usize::from(valid));
        if let Err(e) = got { prop_assert_eq!(e.kind(), io::ErrorKind::InvalidInput); }
        calls = 0;
        let got = patch_rgba(Id::MIN, (x, y), (w, h), data, Replies::Request, |_| { calls += 1; Ok(()) });
        let limit = u64::from(u32::MAX);
        let valid = n != 0 && n as u128 == area * 4 && u64::from(x) + u64::from(w) <= limit
            && u64::from(y) + u64::from(h) <= limit;
        prop_assert_eq!(got.is_ok(), valid);
        prop_assert_eq!(calls, usize::from(valid));
        if let Err(e) = got { prop_assert_eq!(e.kind(), io::ErrorKind::InvalidInput); }
    }

    #[test]
    fn typed_replies_in_stream_order(
        samples in vec((1..=u32::MAX, 1..=u32::MAX, 0..8u8, "[A-Za-z0-9: ;]{1,40}"), 0..40),
        fragment_size in 1..32usize,
    ) {
        let mut stream = Vec::new();
        let mut expected = Vec::new();
        for (a, b, kind, msg) in samples {
            stream.extend_from_slice(b"plain text\x1b[A");
            expected.push(Reply::Other);
            let (encoded, reply) = match kind {
                0 => (format!("\x1b[4;{b};{a}t"), Reply::AreaPixels(a, b)),
                1 => (format!("\x1b[6;{b};{a}t"), Reply::CellPixels(a, b)),
                2 => (format!("\x1b[8;{b};{a}t"), Reply::Cells(a, b)),
                3 => (format!("\x1b[?{a};{b}c"), Reply::PrimaryAttributes),
                4 => (format!("\x1b_Gp={b},r=1,I=3,i={a};{msg}\x1b\\"), Reply::Graphics {
                    image: Id::new(a).unwrap(), placement: Id::new(b), frame: Some(Id::MIN), message: msg,
                }),
                5 => (format!("\x1b_Gi={a},p={b},p={a};{msg}\x1b\\"), Reply::Malformed),
                6 => (format!("\x1b_Gi={a},r={b},r={a};{msg}\x1b\\"), Reply::Malformed),
                _ => (format!("\x1b_Gi={a};\x1b\\"), Reply::Malformed),
            };
            stream.extend_from_slice(encoded.as_bytes());
            expected.push(reply);
        }
        let mut parser = Parser::default();
        let mut got = Vec::new();
        for part in stream.chunks(fragment_size) {
            got.extend(part.iter().filter_map(|&b| parser.push(b)));
        }
        prop_assert_eq!(got, expected);
        prop_assert_eq!(parser.pending_len(), 0);
    }

    #[test]
    fn arbitrary_prefix_does_not_hide_next_reply(
        garbage in vec(any::<u8>(), 0..4096),
        partial_apc_len in prop_oneof![Just(0), 1019..1027usize],
    ) {
        let mut parser = Parser::default();
        for b in garbage.into_iter().chain(b"\x1b_Gi=1;".iter().copied()
            .chain(std::iter::repeat_n(b'x', partial_apc_len)).take(partial_apc_len)) {
            parser.push(b);
            prop_assert!(parser.pending_len() <= 1024);
        }
        let got: Vec<_> = b"\x1b[8;1;2t".iter().filter_map(|&b| parser.push(b)).collect();
        prop_assert_eq!(got.last(), Some(&Reply::Cells(2, 1)));
        prop_assert_eq!(parser.pending_len(), 0);
    }
}
