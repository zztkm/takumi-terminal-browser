#![no_main]

use libfuzzer_sys::fuzz_target;
use takumi_terminal_browser::response::{Parser, Reply};

fuzz_target!(|data: &[u8]| {
    let mut p = Parser::default();
    for &b in data {
        p.push(b);
        assert!(p.pending_len() <= 1024);
    }
    // A fresh ESC must resynchronize even if the previous response was torn.
    let mut last = None;
    for &b in b"\x1b[8;24;80t" {
        if let Some(reply) = p.push(b) {
            last = Some(reply);
        }
    }
    assert_eq!(last, Some(Reply::Cells(80, 24)));
    assert_eq!(p.pending_len(), 0);
});
