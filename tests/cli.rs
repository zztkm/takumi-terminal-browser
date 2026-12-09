//! Launch the actual PE with redirected handles. No terminal or Python needed.
use std::{
    os::windows::process::CommandExt,
    process::{Command, Output, Stdio},
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ttb"))
        .creation_flags(CREATE_NO_WINDOW)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn help_uses_ttb_for_the_browser_and_probes() {
    let root = run(&["--help"]);
    assert!(root.status.success());
    let help = String::from_utf8(root.stdout).unwrap();
    assert!(help.starts_with("Takumi Terminal Browser (TTB)"));
    assert!(help.lines().any(|line| line.starts_with("ttb browse ")));

    for subcommand in ["browse", "bench", "compare", "scroll"] {
        let r = run(&[subcommand, "--help"]);
        assert!(r.status.success());
        assert!(
            String::from_utf8(r.stdout)
                .unwrap()
                .starts_with(&format!("ttb {subcommand} "))
        );
    }
}

#[test]
fn version_and_self_update_usage_do_not_need_a_terminal() {
    let version = run(&["--version"]);
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout).unwrap().trim_end(),
        concat!("ttb ", env!("CARGO_PKG_VERSION"))
    );

    let help = run(&["self", "update", "--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("ttb self update [--check]"));
    for args in [
        &["self"][..],
        &["self", "other"],
        &["self", "update", "--other"],
        &["self", "update", "--check", "extra"],
    ] {
        let r = run(args);
        assert_eq!(r.status.code(), Some(1));
        assert!(r.stdout.is_empty());
        assert!(String::from_utf8_lossy(&r.stderr).contains("ttb self update [--check]"));
    }
}

#[test]
fn encode_bench_needs_no_terminal_and_emits_complete_samples() {
    let r = run(&[
        "bench",
        "--encode-only",
        "--pixels",
        "32x32",
        "--frames",
        "3",
    ]);
    assert!(r.status.success());
    assert!(r.stdout.is_empty());
    let log = std::str::from_utf8(&r.stderr).unwrap();
    let lines: Vec<_> = log.lines().collect();
    assert_eq!(lines.len(), 5);
    assert!(lines[0].starts_with("READY pixels=32x32 raw=4096 frames=3 "));
    assert!(lines[0].contains("mode=encode"));
    for (i, line) in lines[1..4].iter().enumerate() {
        assert!(line.starts_with(&format!("frame={} chunks=2 wire=", i + 1)));
        let (wire, time) = line
            .split_once("wire=")
            .unwrap()
            .1
            .split_once(" encode_ms=")
            .unwrap();
        assert!(wire.parse::<u32>().unwrap() > 5464); // Base64 plus APC framing.
        assert!(time.parse::<f64>().unwrap().is_finite());
    }
    assert!(lines[4].starts_with("summary n=3 encode_p50_ms="));
}

#[test]
fn encode_bench_rejects_live_experiment_options() {
    for options in [
        &["--repair-resize"][..],
        &["--expect-keys", "ab"],
        &["--interval-ms", "1"],
        &["--batch-apcs", "4"],
    ] {
        let mut args = vec!["bench", "--encode-only", "--frames", "1"];
        args.extend_from_slice(options);
        let r = run(&args);
        assert_eq!(r.status.code(), Some(1));
        assert!(r.stdout.is_empty());
        assert!(String::from_utf8_lossy(&r.stderr).contains("does not support live bench options"));
    }
}

#[test]
fn stdout_is_wire_only_even_under_trace() {
    let r = run(&["chunked", "--trace", "--cells", "14x3"]);
    assert!(r.status.success());
    let wire = std::str::from_utf8(&r.stdout).unwrap();
    let frames: Vec<_> = wire
        .split("\x1b_G")
        .skip(1)
        .map(|tail| tail.split_once("\x1b\\").unwrap().0)
        .collect();
    assert_eq!(frames.len(), 12);
    for (i, frame) in frames.iter().enumerate() {
        let (keys, data) = frame.split_once(';').unwrap();
        assert_eq!(data.len(), 4096);
        assert!(
            data.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
        );
        if i == 0 {
            assert!(keys.contains("p=1,c=14,r=3"));
        }
        assert!(keys.ends_with(if i == 11 { "m=0" } else { "m=1" }));
    }
    assert!(!wire.contains("sent "));
    assert!(!wire.contains("tx "));
    assert!(String::from_utf8_lossy(&r.stderr).contains("chunks=12"));
    assert!(!r.stderr.contains(&0x1b));
}

#[test]
fn sixel_is_one_dcs_without_kitty_or_raw_diagnostics() {
    let r = run(&["sixel", "--trace"]);
    assert!(r.status.success());
    let wire = std::str::from_utf8(&r.stdout).unwrap();
    let image = wire.strip_prefix("\x1bP0;1;0q\"1;1;80;48").unwrap();
    let image = image.strip_suffix("\x1b\\\r\n").unwrap();
    assert!(!image.contains('\x1b'));
    assert_eq!(image.matches('-').count(), 7);
    assert!(String::from_utf8_lossy(&r.stderr).contains("sent Sixel 80x48"));
    assert!(!r.stderr.contains(&0x1b));
}

#[test]
fn never_queries_redirected_output() {
    for args in [
        &["query"][..],
        &["bench", "--frames", "1"],
        &["scroll", "cached"],
        &["browse"],
        &["browse", "file:///C:/docs/index.html"],
        &["browse", "--graphics", "sixel"],
        &["compare", "--mode", "auto", "--case", "input"],
        &["rgb", "--ack"],
        &["rgb", "--cells", "0x1"],
    ] {
        let r = run(args);
        assert!(!r.status.success());
        assert!(r.stdout.is_empty());
    }
    let r = run(&["size", "--cell-px", "7x14"]);
    let log = String::from_utf8_lossy(&r.stderr);
    assert!(!r.status.success());
    assert!(log.contains("7x14 (configured fallback"));
    assert!(log.contains("unknown"));
}
