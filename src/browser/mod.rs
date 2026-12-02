//! Interactive milestone: a persistent WebView2 document, PNG transport on demand.
//! Browser input is never interpreted as a shell command or terminal markup.
mod engine;
use crate::{
    console::{self, InputEvent, Port},
    fresh_id,
    input::Reader,
    size::{Pair, Sizes},
};
use engine::{Engine, png_size};
use kitty_probe::{
    graphics::{self, Pixels, Placement, Replies},
    response::{Parser, Reply},
};
use std::{
    collections::VecDeque,
    io,
    num::NonZeroU32 as Id,
    time::{Duration, Instant},
};
const HOME: &str = "https://rex-browser.invalid/index.html";
const HELP: &str = "kitty-probe browse [--vim] [http(s)://URL]
Build with scripts/Build-Browser.ps1; run in a Rex pane. Default: offline HTML home.
Left-click a link, wheel to scroll, Tab to focus, Enter to activate, Esc to dismiss, Ctrl+C to quit.
Vim shortcuts are off by default. Pass --vim to enable the single-letter commands:
  j/k scroll, n select next link, b/f history, r reload, v redraw, q quit
  o enter a URL, i compose ASCII text in a focused field (Enter confirms, Esc cancels).
Temporary profile, snapshots on actions, not a 30 fps live browser compositor.";
fn bad(s: &str) -> io::Error {
    io::Error::other(s)
}
fn url_ok(s: &str) -> bool {
    let Some((scheme, rest)) = s.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        && !host.is_empty()
        && !host.contains('@')
        && s.len() <= 4096
        && s.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
}
const GEOMETRY_TIMEOUT: Duration = Duration::from_secs(3);
const SAMPLE_TIMEOUT: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_millis(60);
fn unsettled(reason: String) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, reason)
}
// Rex's three CSI replies and the console viewport do not change atomically.
// Retry only transient samples. One deadline and one input budget cover all rounds.
fn retry_geometry(
    end: Instant,
    mut sample: impl FnMut(Instant) -> io::Result<Geometry>,
) -> io::Result<Geometry> {
    loop {
        let now = Instant::now();
        match sample(end.min(now + SAMPLE_TIMEOUT)) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                if end.saturating_duration_since(Instant::now()) <= SETTLE {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("viewport did not settle: {e}"),
                    ));
                }
                std::thread::sleep(SETTLE);
            }
            result => return result,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Geometry {
    grid: Pair,
    px: Pair,
}
impl Geometry {
    fn page_point(self, cell: (i16, i16), origin: (i16, i16), bottom_line: bool) -> Option<Pair> {
        let col = u32::try_from(i32::from(cell.0) - i32::from(origin.0)).ok()?;
        let row = u32::try_from(i32::from(cell.1) - i32::from(origin.1)).ok()?;
        if col >= self.grid.0 || row >= self.grid.1 - u32::from(bottom_line) {
            return None;
        }
        let (cw, ch) = (self.px.0 / self.grid.0, self.px.1 / self.grid.1);
        Some((col * cw + cw / 2, row * ch + ch / 2))
    }
    fn placement(self, bottom_line: bool) -> Placement {
        Placement {
            id: Id::MIN,
            columns: Id::new(self.grid.0).unwrap(),
            rows: Id::new(self.grid.1 - u32::from(bottom_line)).unwrap(),
        }
    }
    fn measure(inp: Port, out: Port) -> io::Result<Self> {
        let _vt = console::input_mode(inp, true)?;
        let r = Reader::start(false)?;
        let mut received = 0;
        retry_geometry(Instant::now() + GEOMETRY_TIMEOUT, |end| {
            Self::sample(&r, out, end, &mut received)
        })
    }
    fn sample(r: &Reader, out: Port, end: Instant, received: &mut usize) -> io::Result<Self> {
        let before = out.cells()?;
        let id = fresh_id();
        out.write(graphics::query(id).as_bytes())?;
        out.write(b"\x1b[14t\x1b[16t\x1b[18t")?;
        let (mut parser, mut sz, mut ok) = (Parser::default(), Sizes::default(), false);
        while !ok || !sz.complete() {
            let wait = end.saturating_duration_since(Instant::now());
            let packet = if wait.is_zero() {
                None
            } else {
                r.packet(wait)?
            };
            let Some(packet) = packet else {
                return Err(unsettled(format!(
                    "incomplete Rex replies: graphics ACK={ok}, Win32={before:?}, Rex grid={:?} cell={:?} area={:?}",
                    sz.grid, sz.cell, sz.area
                )));
            };
            *received += packet.len();
            if *received > 16384 {
                return Err(bad("viewport query input limit exceeded"));
            }
            for b in packet {
                if let Some(reply) = parser.push(b) {
                    match reply {
                        Reply::Graphics {
                            image,
                            placement: None,
                            frame: None,
                            message,
                        } if image == id => {
                            if message != "OK" {
                                return Err(bad("graphics query rejected"));
                            }
                            ok = true;
                        }
                        _ => sz.record(&reply),
                    }
                }
            }
        }
        Self::from_sizes(before, out.cells()?, sz)
    }
    fn from_sizes(before: Pair, grid: Pair, s: Sizes) -> io::Result<Self> {
        let (Some((cw, ch)), Some(area), Some(vt_grid)) = (s.cell, s.area, s.grid) else {
            return Err(bad("missing size response"));
        };
        if before != grid
            || vt_grid != grid
            || cw.checked_mul(grid.0) != Some(area.0)
            || ch.checked_mul(grid.1) != Some(area.1)
            || grid.0 < 10
            || grid.1 < 4
        {
            return Err(unsettled(format!(
                "Win32 before={before:?} after={grid:?}, Rex grid={vt_grid:?} cell=({cw}, {ch}) area={area:?}; need matching geometry and at least 10x4 cells"
            )));
        }
        let px = area;
        if px.0 == 0 || px.1 == 0 || px.0 > 4096 || px.1 > 4096 || px.0 * px.1 > 8294400 {
            return Err(bad("browser viewport outside capture budget"));
        }
        Ok(Self { grid, px })
    }
}
// Merge only adjacent wheel reports for the same hit target and direction.
// A key, direction change or new cell remains queued in input order.
fn wheel_delta(cell: (i16, i16), delta: i16, queue: &mut VecDeque<InputEvent>) -> i32 {
    let mut total = i32::from(delta);
    while let Some(&InputEvent::Wheel {
        cell: next,
        delta: d,
    }) = queue.front()
    {
        if next != cell || delta.signum() != d.signum() {
            break;
        }
        total += i32::from(d);
        queue.pop_front();
    }
    -total.clamp(-3840, 3840) // Win32 positive is up; Chromium positive deltaY is down
}
// Report a click once, on release in the same visible cell as the press.
fn click_point(pressed: &mut Option<Pair>, down: bool, hit: Option<Pair>) -> Option<Pair> {
    if down {
        *pressed = hit;
        None
    } else {
        pressed.take().filter(|p| Some(*p) == hit)
    }
}
struct Screen {
    out: Port,
    id: Id,
    has_image: bool,
    line_row: Option<u32>,
}
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.out.write(graphics::delete(self.id, None).as_bytes());
        let _ = self
            .out
            .write(b"\x1b[?1000l\x1b[?1006l\x1b[0m\x1b[?25h\x1b[?1049l");
    }
}
fn safe_text(s: &str, limit: usize) -> String {
    s.chars()
        .take(limit)
        .map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                c
            } else {
                '?'
            }
        })
        .collect()
}
impl Screen {
    fn line(&mut self, g: Geometry, msg: &str) -> io::Result<()> {
        // Only a prompt or an operation notice temporarily covers the last row.
        // Crop the existing placement; don't reflow the page or retransmit it on each keystroke.
        if self.line_row.is_none() && self.has_image {
            self.out.write(b"\x1b[H")?;
            let height = g.px.1 - g.px.1 / g.grid.1;
            self.out.write(
                graphics::crop_put(
                    self.id,
                    g.placement(true),
                    0,
                    Id::new(g.px.0).unwrap(),
                    Id::new(height).unwrap(),
                    Replies::Quiet,
                )
                .as_bytes(),
            )?;
        }
        self.line_row = Some(g.grid.1);
        self.out.write(
            format!(
                "\x1b[{};1H\x1b[2K{}",
                g.grid.1,
                safe_text(msg, (g.grid.0 - 1) as usize)
            )
            .as_bytes(),
        )
    }
    fn erase_line(&mut self) -> io::Result<()> {
        if let Some(row) = self.line_row.take() {
            self.out.write(format!("\x1b[{row};1H\x1b[2K").as_bytes())?;
        }
        Ok(())
    }
    fn dismiss(&mut self, g: Geometry) -> io::Result<()> {
        if self.line_row.is_some() {
            self.erase_line()?;
            if self.has_image {
                self.out.write(b"\x1b[H")?;
                self.out
                    .write(graphics::put(self.id, g.placement(false), Replies::Quiet).as_bytes())?;
            }
        }
        Ok(())
    }
    fn show(&mut self, g: Geometry, engine: &mut Engine, cmd: &str) -> io::Result<bool> {
        let f = engine.request(cmd)?;
        self.erase_line()?;
        if !f.png.is_empty() {
            if png_size(&f.png) != Some(g.px) {
                return Err(bad("WebView2 capture size != measured viewport"));
            }
            self.out.write(b"\x1b[H")?;
            let p = g.placement(false);
            graphics::transfer(
                Pixels::Png(&f.png),
                self.id,
                Some(p),
                Replies::Quiet,
                |apc| self.out.write(apc.as_bytes()),
            )?;
        } else {
            // The engine may already have navigated. Do not leave a stale page
            // on screen under an error status.
            self.out.write(graphics::delete(self.id, None).as_bytes())?;
        }
        self.has_image = !f.png.is_empty();
        if f.notice || !self.has_image {
            self.line(g, &f.status)?;
        }
        Ok(f.edit_ready)
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prompt {
    Address,
    Text,
}
impl Prompt {
    fn prefix(self) -> &'static str {
        match self {
            Self::Address => "Open: ",
            Self::Text => "Insert: ",
        }
    }
    fn limit(self) -> usize {
        match self {
            Self::Address => 4096,
            Self::Text => 1024,
        }
    }
    fn display(self, s: &str, cols: u32) -> String {
        let keep = (cols as usize).saturating_sub(self.prefix().len() + 1);
        format!("{}{}", self.prefix(), &s[s.len().saturating_sub(keep)..])
    }
}
struct BrowseOptions {
    url: String,
    vim: bool,
}

impl BrowseOptions {
    fn parse(args: impl Iterator<Item = String>) -> io::Result<Option<Self>> {
        let (mut vim, mut url) = (false, None);
        for arg in args {
            match arg.as_str() {
                "--help" | "-h" => return Ok(None),
                "--vim" if !vim => vim = true,
                _ if url.is_none() && url_ok(&arg) => url = Some(arg),
                _ => return Err(bad("expected [--vim] [http(s)://URL] (browse --help)")),
            }
        }
        Ok(Some(Self {
            url: url.unwrap_or_else(|| HOME.into()),
            vim,
        }))
    }

    // Outside a draft, only standard control keys are commands unless opted in.
    fn accepts_command_key(&self, b: u8) -> bool {
        self.vim || matches!(b, 27 | b'\t' | b'\r')
    }
}

pub(crate) fn cli(args: impl Iterator<Item = String>) -> io::Result<u8> {
    let Some(options) = BrowseOptions::parse(args)? else {
        println!("{HELP}");
        return Ok(0);
    };
    let inp = Port::stdin()?;
    let out = Port::stdout()?;
    inp.mode()?;
    out.mode()?;
    let _out = console::output_mode(out)?;
    let _in = console::browser_input_mode(inp)?;
    let mut g = Geometry::measure(inp, out)?;
    let mut engine = Engine::start(g.px)?;
    let mut screen = Screen {
        out,
        id: fresh_id(),
        has_image: false,
        line_row: None,
    };
    out.write(b"\x1b[?1049h\x1b[?25l\x1b[?1006h\x1b[?1000h")?;
    screen.show(g, &mut engine, &format!("open {}", options.url))?;
    let mut edit: Option<(Prompt, String)> = None;
    let mut pending = VecDeque::new();
    let mut pressed = None;
    loop {
        let viewport = out.viewport()?;
        if viewport.size != g.grid {
            g = Geometry::measure(inp, out)?;
            screen.show(g, &mut engine, &format!("resize {}x{}", g.px.0, g.px.1))?;
            edit = None;
            pressed = None;
            continue; // Re-read the origin too; the resize may have settled on a later grid.
        }
        if pending.is_empty() {
            if !inp.has_event(150)? {
                continue;
            }
            pending = inp.browser_events()?;
        }
        let Some(event) = pending.pop_front() else {
            continue;
        };
        if !matches!(event, InputEvent::LeftButton { .. }) {
            pressed = None;
        }
        let (unit, repeat) = match event {
            InputEvent::CancelClick => continue,
            InputEvent::LeftButton { cell, down } => {
                let hit = if edit.is_none() && screen.has_image {
                    g.page_point(cell, viewport.origin, screen.line_row.is_some())
                } else {
                    None
                };
                if let Some((x, y)) = click_point(&mut pressed, down, hit) {
                    screen.show(g, &mut engine, &format!("click {x} {y}"))?;
                }
                continue;
            }
            InputEvent::Key(k, r) => (k, r),
            InputEvent::Wheel { cell, delta } => {
                let dy = wheel_delta(cell, delta, &mut pending);
                if let Some((x, y)) = g.page_point(cell, viewport.origin, screen.line_row.is_some())
                {
                    screen.show(g, &mut engine, &format!("wheel {x} {y} {dy}"))?;
                    if let Some((prompt, s)) = &edit {
                        // Scrolling the page must not commit or discard a draft.
                        screen.line(g, &prompt.display(s, g.grid.0))?;
                    }
                }
                continue;
            }
        };
        if unit == 3 {
            break;
        }
        let Ok(b) = u8::try_from(unit) else {
            continue;
        };
        let cmd = if let Some((prompt, s)) = edit.as_mut() {
            match b {
                27 => {
                    edit = None;
                    screen.dismiss(g)?;
                    continue;
                }
                b'\r' => {
                    if *prompt == Prompt::Address && !url_ok(s) {
                        edit = None;
                        screen.line(g, "Invalid HTTP(S) address")?;
                        continue;
                    }
                    let c = match prompt {
                        Prompt::Address => format!("open {s}"),
                        Prompt::Text => format!("insert {s}"),
                    };
                    edit = None;
                    c
                }
                8 | 127 => {
                    s.pop();
                    screen.line(g, &prompt.display(s, g.grid.0))?;
                    continue;
                }
                32..=126 if b != 32 || *prompt == Prompt::Text => {
                    for _ in 0..usize::from(repeat).min(prompt.limit() - s.len()) {
                        s.push(b as char);
                    }
                    screen.line(g, &prompt.display(s, g.grid.0))?;
                    continue;
                }
                _ => continue,
            }
        } else {
            if !options.accepts_command_key(b) {
                continue;
            }
            match b {
                27 => {
                    screen.dismiss(g)?;
                    continue;
                }
                b'q' => break,
                b'j' => "down".into(),
                b'k' => "up".into(),
                b'n' => "next".into(),
                b'\r' => "follow".into(),
                b'b' => "back".into(),
                b'f' => "forward".into(),
                b'r' => "reload".into(),
                b'v' => {
                    let next = Geometry::measure(inp, out)?;
                    if next == g {
                        "paint".into()
                    } else {
                        g = next;
                        format!("resize {}x{}", g.px.0, g.px.1)
                    }
                }
                b'\t' => "tab".into(),
                b'i' => {
                    if screen.show(g, &mut engine, "begin-text")? {
                        edit = Some((Prompt::Text, String::new()));
                    }
                    continue;
                }
                b'o' => {
                    edit = Some((Prompt::Address, String::new()));
                    screen.line(g, "Open: ")?;
                    continue;
                }
                _ => continue,
            }
        };
        screen.show(g, &mut engine, &cmd)?;
    }
    Ok(0)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vim_commands_require_an_explicit_startup_flag() {
        let parse = |args: &[&str]| BrowseOptions::parse(args.iter().map(|s| s.to_string()));
        for (args, url, enabled) in [
            (&[][..], HOME, false),
            (&["https://example.org/"], "https://example.org/", false),
            (&["--vim"], HOME, true),
            (
                &["--vim", "https://example.org/"],
                "https://example.org/",
                true,
            ),
            (
                &["https://example.org/", "--vim"],
                "https://example.org/",
                true,
            ),
        ] {
            let options = parse(args).unwrap().unwrap();
            assert_eq!(options.url, url);
            for &key in b"jknbfroivq" {
                assert_eq!(options.accepts_command_key(key), enabled);
            }
            for key in [27, b'\t', b'\r'] {
                assert!(options.accepts_command_key(key));
            }
        }
        for args in [
            &["--unknown"][..],
            &["--vim", "--vim"],
            &["--vim", "file:///a"],
            &[HOME, HOME],
        ] {
            assert!(parse(args).is_err());
        }
    }
    #[test]
    fn url_and_safe_prompt_text() {
        assert!(url_ok("https://example.org/path?q=x"));
        for s in [
            "https:///path",
            "file:///tmp/a",
            "https://a@b/",
            "https://x/\nq",
            "https://x\\bad",
            "javascript:alert(1)",
        ] {
            assert!(!url_ok(s));
        }
        assert_eq!(safe_text("a\x1b[H漢", 5), "a?[H?");
    }
    #[test]
    fn pointer_targets_only_content_relative_to_buffer_window() {
        let g = Geometry {
            grid: (80, 24),
            px: (800, 480),
        };
        let origin = (4, 7);
        assert_eq!(g.page_point(origin, origin, false), Some((5, 10)));
        assert_eq!(g.page_point((83, 30), origin, false), Some((795, 470)));
        assert_eq!(g.page_point((83, 30), origin, true), None);
        assert_eq!(g.page_point((83, 29), origin, true), Some((795, 450)));
        for outside in [(4, 6), (3, 9), (84, 9), (4, 31)] {
            assert_eq!(g.page_point(outside, origin, false), None);
        }
    }
    #[test]
    fn left_click_needs_a_matching_press_and_release() {
        let mut pressed = None;
        let p = Some((35, 50));
        for (down, hit, expected) in [
            (false, p, None),
            (true, p, None),
            (false, None, None),
            (true, None, None),
            (false, p, None),
            (true, p, None),
            (false, Some((45, 50)), None),
            (true, p, None),
            (false, p, p),
            (false, p, None),
        ] {
            assert_eq!(click_point(&mut pressed, down, hit), expected);
        }
    }
    #[test]
    fn wheel_bursts_preserve_direction_cell_and_key_order() {
        let cell = (1, 4);
        let wheel = |cell, delta| InputEvent::Wheel { cell, delta };
        for fence in [
            InputEvent::Key(113, 1),
            InputEvent::LeftButton { cell, down: true },
            wheel(cell, 120),
            wheel((2, 4), -120),
        ] {
            let mut q = [wheel(cell, -60), fence, wheel(cell, -120)].into();
            assert_eq!(wheel_delta(cell, -120, &mut q), 180);
            assert_eq!(q.front(), Some(&fence));
        }
        assert_eq!(wheel_delta(cell, 120, &mut VecDeque::new()), -120);
    }
    #[test]
    fn split_retries_torn_samples_without_using_stale_dimensions() {
        let old = (80, 24);
        let split = (64, 61);
        let px = (704, 1342);
        let mut reports = [
            (old, split, old, (640, 384), (8, 16)), // console changed during query
            (split, split, old, (640, 384), (8, 16)), // Rex still has old pane
            (split, split, split, (640, 384), (11, 22)), // mixed CSI replies
            (split, split, split, px, (11, 22)),
        ]
        .into_iter();
        let g = retry_geometry(Instant::now() + GEOMETRY_TIMEOUT, |_| {
            let (before, after, grid, area, cell) = reports.next().unwrap();
            Geometry::from_sizes(
                before,
                after,
                Sizes {
                    grid: Some(grid),
                    area: Some(area),
                    cell: Some(cell),
                },
            )
        })
        .unwrap();
        assert_eq!((g.grid, g.px), (split, px));
        assert_eq!(g.page_point((63, 60), (0, 0), false), Some((698, 1331)));
    }
    #[test]
    fn persistent_mismatch_has_a_deadline_and_useful_error() {
        let err = retry_geometry(Instant::now(), |_| {
            Geometry::from_sizes(
                (64, 61),
                (64, 61),
                Sizes {
                    grid: Some((80, 24)),
                    area: Some((640, 384)),
                    cell: Some((8, 16)),
                },
            )
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(err.to_string().contains("Win32 before=(64, 61)"));
        assert!(err.to_string().contains("Rex grid=(80, 24)"));
    }
    #[test]
    fn normal_viewport_and_placement_fill_pane() {
        let s = Sizes {
            grid: Some((80, 24)),
            cell: Some((10, 20)),
            area: Some((800, 480)),
        };
        let g = Geometry::from_sizes((80, 24), (80, 24), s).unwrap();
        assert_eq!(g.px, (800, 480));
        assert_eq!(g.placement(false).rows.get(), 24);
        assert_eq!(g.placement(true).rows.get(), 23);
    }
}
