#[cfg(not(all(target_arch = "x86_64", target_os = "windows", target_env = "msvc")))]
compile_error!("Build ttb for x86_64-pc-windows-msvc");
mod bench;
mod browser;
mod console;
mod diagnostics;
mod display;
mod ffi;
mod input;
mod pattern;
mod size;
mod update;

use console::Port;
use diagnostics::Wire;
use size::{Pair, Sizes};
use std::{
    env,
    hash::{BuildHasher, RandomState},
    io,
    num::NonZeroU32 as Id,
    process::ExitCode,
    time::Duration,
};
use takumi_terminal_browser::{graphics, response::Reply};

const HELP: &str = "Takumi Terminal Browser (TTB)

ttb --version
ttb self update [--check] (GitHub Releases)
ttb browse [--graphics kitty|sixel] [--vim] [https://URL] (interactive WebView2 prototype; see browse --help)
ttb scroll cached|refill|ring (30 Hz visual experiment; see scroll --help)
ttb compare --mode full|dirty|auto --case blink|input|scroll|idle|mixed (see compare --help)
ttb bench [--pixels WxH] [--frames N] [--interval-ms N] [--expect-keys abc...] [--repair-resize] [--batch-apcs N] [--encode-only] (see bench --help)
ttb info | console | query | size | rgb | rgba | png | chunked | placement | update | delete | demo
ttb sixel         fixed 80x48 visual probe, no acknowledgement
  --trace                 escaped wire diagnostics to stderr (payload previews)
  --input MODE            vt (ReadFile), events (ReadConsoleInputW), raw (ReadFile VT off), vt-events
  --ack                   request per-transfer/put replies during display probes
  --timeout-ms N          response deadline 1..10000 (default 1200)
  --cells COLSxROWS       display box 1..100 each (default 12x4)
  --pause-ms N            time between visible steps 0..10000 (default 900)
  --cell-px WxH           configured fallback if CSI 16 t unanswered
  --area-px WxH           configured fallback if CSI 14 t unanswered
Display probes default to quiet (q=2). Use a dedicated terminal; reply readers consume foreground input.
Exit: 0 completed (not proof of rendering), 1 API/usage/protocol error, 2 query inconclusive.";

struct Options {
    command: String,
    trace: bool,
    events: bool,
    vt: bool,
    ack: bool,
    deadline: Duration,
    pause: Duration,
    cells: Pair,
    cell_px: Option<Pair>,
    area_px: Option<Pair>,
}
fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}
fn pair(s: &str, max: u32) -> io::Result<Pair> {
    let parse = |v: &str| v.parse::<u32>().ok().filter(|n| (1..=max).contains(n));
    s.split_once('x')
        .and_then(|(w, h)| Some((parse(w)?, parse(h)?)))
        .ok_or_else(|| invalid("expected positive WxH in range"))
}
impl Options {
    fn parse(command: String, mut args: impl Iterator<Item = String>) -> io::Result<Self> {
        let mut o = Self {
            command,
            trace: false,
            events: false,
            vt: true,
            ack: false,
            deadline: Duration::from_millis(1200),
            pause: Duration::from_millis(900),
            cells: (12, 4),
            cell_px: None,
            area_px: None,
        };
        while let Some(arg) = args.next() {
            let mut val = || args.next().ok_or_else(|| invalid("missing option value"));
            match arg.as_str() {
                "--trace" => o.trace = true,
                "--ack" => o.ack = true,
                "--input" => {
                    (o.events, o.vt) = match val()?.as_str() {
                        "vt" => (false, true),
                        "raw" => (false, false),
                        "events" => (true, false),
                        "vt-events" => (true, true),
                        _ => return Err(invalid("unknown input mode; see --help")),
                    }
                }
                "--cells" => o.cells = pair(&val()?, 100)?,
                "--cell-px" => o.cell_px = Some(pair(&val()?, u32::MAX)?),
                "--area-px" => o.area_px = Some(pair(&val()?, u32::MAX)?),
                "--timeout-ms" | "--pause-ms" => {
                    let ms = val()?
                        .parse::<u64>()
                        .ok()
                        .filter(|n| *n <= 10000 && (*n > 0 || arg == "--pause-ms"))
                        .ok_or_else(|| invalid("milliseconds out of range"))?;
                    if arg == "--pause-ms" {
                        o.pause = Duration::from_millis(ms);
                    } else {
                        o.deadline = Duration::from_millis(ms);
                    }
                }
                _ => return Err(invalid("unknown option; see --help")),
            }
        }
        Ok(o)
    }
}

fn fresh_id() -> Id {
    // No protocol namespace is exclusive; use a per-run randomized, nonzero ID.
    Id::new(RandomState::new().hash_one(std::process::id()) as u32).unwrap_or(Id::MIN)
}

fn console_test(out: Port, o: &Options) -> io::Result<()> {
    diagnostics::info();
    let inp = Port::stdin()?;
    let (old_in, old_out) = (inp.mode()?, out.mode()?);
    {
        let _out = console::output_mode(out)?;
        let _in = console::input_mode(inp, o.vt)?;
        eprintln!(
            "active stdin=0x{:04x} stdout=0x{:04x}",
            inp.mode()?,
            out.mode()?
        );
        out.write(b"\x1b[32mVT color test: green\x1b[0m\r\n")?;
    }
    let (i, u) = (inp.mode()?, out.mode()?);
    eprintln!("restored stdin=0x{i:04x} stdout=0x{u:04x}");
    if (i, u) != (old_in, old_out) {
        return Err(io::Error::other("mode readback differs after restore"));
    }
    Ok(())
}

fn inquire(w: &mut Wire, o: &Options, id: Id) -> io::Result<u8> {
    let size = o.command == "size";
    if size {
        match w.port.cells() {
            Ok((c, r)) => eprintln!("Win32 viewport: {c}x{r} cells"),
            Err(e) => eprintln!("Win32 viewport: unknown: {e}"),
        }
    }
    let mut sizes = Sizes::default();
    let mut answer = None;
    let mut da = false;
    let attempt = (|| -> io::Result<()> {
        w.port.mode()?; // do not send requests to a file and then read unrelated console input
        let (_mode, reader) = input::start(w, o.events, o.vt)?;
        if size {
            for s in ["\x1b[14t", "\x1b[16t", "\x1b[18t"] {
                w.send(s)?;
            }
        } else {
            w.send(&graphics::query(id))?;
            w.send("\x1b[c")?;
        }
        reader.replies(w, o.deadline, |r| {
            match r {
                Reply::Graphics {
                    image,
                    placement: None,
                    frame: None,
                    message,
                } if image == id => answer = Some(message),
                Reply::PrimaryAttributes => da = true,
                _ => sizes.record(&r),
            }
            if size {
                sizes.complete()
            } else {
                answer.is_some() && da
            }
        })?;
        Ok(())
    })();
    if size {
        size::report("CSI 18 t grid (cells)", sizes.grid, None);
        size::report("CSI 14 t area (px)", sizes.area, o.area_px);
        size::report("CSI 16 t cell (px)", sizes.cell, o.cell_px);
    }
    attempt?;
    if size {
        return Ok(0);
    }
    eprintln!(
        "query i={id}: {} ; DA1={da}",
        answer.as_deref().unwrap_or("no matching APC reply")
    );
    Ok(match answer.as_deref() {
        Some("OK") => 0,
        None => 2,
        _ => 1,
    })
}

fn run() -> io::Result<u8> {
    let mut args = env::args().skip(1);
    let cmd = args.next().unwrap_or_else(|| "--help".into());
    match cmd.as_str() {
        "--help" | "-h" | "help" => {
            println!("{HELP}");
            return Ok(0);
        }
        "--version" => {
            if args.next().is_some() {
                return Err(invalid("usage: ttb --version"));
            }
            println!("ttb {}", env!("CARGO_PKG_VERSION"));
            return Ok(0);
        }
        "self" => return update::cli(args),
        "compare" => return bench::compare::cli(args),
        "browse" => return browser::cli(args),
        "scroll" => return bench::scroll::cli(args),
        "bench" => return bench::cli(args),
        "__read-vt" | "__read-events" => {
            let parent = args
                .next()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| invalid("reader needs parent PID"))?;
            input::helper(cmd == "__read-events", parent)?;
            return Ok(0);
        }
        "info" | "console" | "query" | "size" | "rgb" | "rgba" | "png" | "chunked"
        | "placement" | "update" | "delete" | "demo" | "sixel" => (),
        _ => return Err(invalid("unknown command; see --help")),
    }
    let o = Options::parse(cmd, args)?;
    if o.command == "info" {
        diagnostics::info();
        return Ok(0);
    }
    let port = Port::stdout()?;
    if o.command == "console" {
        console_test(port, &o)?;
        return Ok(0);
    }
    let _out = if matches!(port.kind(), "pipe" | "disk") {
        if o.ack {
            return Err(invalid("--ack requires console stdout"));
        }
        eprintln!("stdout redirected ({}): no output mode change", port.kind());
        None
    } else {
        let guard = console::output_mode(port)?;
        eprintln!("stdout VT mode=0x{:04x}", port.mode()?);
        Some(guard)
    };
    let mut w = Wire::new(port, o.trace);
    match o.command.as_str() {
        "query" | "size" => inquire(&mut w, &o, fresh_id()),
        _ => {
            display::draw(&mut w, &o)?;
            Ok(0)
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(n) => ExitCode::from(n),
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
