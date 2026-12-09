//! Persistent WebView2 document, with input and coalesced paint-driven snapshots.
//! Browser input is never interpreted as a shell command or terminal markup.
mod address;
mod chrome;
mod engine;
mod keys;
mod refresh;
use crate::{
    console::{self, InputEvent, Port},
    fresh_id,
    input::Reader,
    size::{Pair, Sizes},
};
use chrome::{HEADER_ROWS, Hit, Strip, TabAction, Tabs};
use engine::{Capture, Engine, Frame};
use keys::{Effect, State};
use refresh::{REFRESH, REFRESH_SCROLL, RefreshClock};
use std::{
    collections::VecDeque,
    io,
    num::NonZeroU32 as Id,
    time::{Duration, Instant},
};
use takumi_terminal_browser::{
    graphics::{self, Pixels, Placement, Replies},
    response::{Parser, Reply},
    sixel,
};
const HOME: &str = "https://rex-browser.invalid/index.html";
const HELP: &str = "ttb browse [--graphics kitty|sixel] [--kitty-damage|--kitty-fast-capture] [--trace-frames] [--vim] [URL]
Open an HTTP(S) URL or a local file URL (file:///C:/path/to/index.html).
Requires WebView2 Evergreen Runtime. Extract the full release ZIP or build with scripts/Build-Browser.ps1.
Default: Kitty (Rex), offline HTML home.
Use --graphics sixel for Windows Terminal (experimental, bottom row reserved).
--kitty-damage enables experimental partial redraws on Rex.
--kitty-fast-capture tries faster lossless PNG capture for Kitty auto-updates (still full PNG transfers).
Kitty full-PNG auto-capture runs alongside input by default.
--trace-frames reports timings and byte counts to stderr.
Left-click a link, wheel to scroll, Tab to focus, Enter to activate, Ctrl+C to quit.
Click the URL or use Ctrl+l, Alt+d or F6 (Enter to navigate, Esc to cancel).
Click + / Ctrl+T for a new tab; click a label or Ctrl+(Shift+)Tab to switch, × / Ctrl+W to close.
Go back/forward with Alt+Left/Alt+Right and reload with F5 or Ctrl+r. No --vim needed.
Click or Tab to a plain text field to type ASCII directly; Backspace, Delete and arrows edit the field.
Esc leaves the field without undoing edits; Enter and Tab behave as form keys.
Vim shortcuts are off by default. Pass --vim to enable the single-letter commands:
  j/k scroll, n select next link, b/f history, r reload, v redraw, q quit
  o enter a URL, i start typing in a focused field.
Temporary profile; page changes refresh automatically (not a video compositor).";
const POLL_REFRESH: &str = "poll-refresh";
const DEFER_NAV: &str = "defer-nav ";
const CAPTURE_POLL: Duration = Duration::from_millis(5);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(25);
const INPUT_PRIORITY_LIMIT: usize = 8;

fn is_navigation(cmd: &str) -> bool {
    matches!(cmd, "back" | "forward" | "reload" | "follow") || cmd.starts_with("open ")
}

fn bad(s: &str) -> io::Error {
    io::Error::other(s)
}
fn url_ok(s: &str) -> bool {
    // This is the input/wire check. The host independently validates URLs and
    // decides whether a local navigation is allowed in its current context.
    if s.len() > 4096 || !s.bytes().all(|b| b.is_ascii_graphic() && b != b'\\') {
        return false;
    }
    let Some((scheme, rest)) = s.split_once("://") else {
        return false;
    };
    if scheme.eq_ignore_ascii_case("file") {
        let path = rest.split(['?', '#']).next().unwrap_or("");
        return matches!(path.as_bytes(), [b'/', drive, b':', b'/', name @ ..]
            if drive.is_ascii_alphabetic() && !name.is_empty()
                && name.first() != Some(&b'/') && name.last() != Some(&b'/'));
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        && !host.is_empty()
        && !host.contains('@')
}
const GEOMETRY_TIMEOUT: Duration = Duration::from_secs(3);
const SAMPLE_TIMEOUT: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_millis(60);
fn unsettled(reason: String) -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, reason)
}
// The terminal's three CSI replies and the console viewport do not change atomically.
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Graphics {
    #[default]
    Kitty,
    Sixel,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Geometry {
    grid: Pair,
    px: Pair,
}
impl Geometry {
    fn toolbar_size(self) -> Pair {
        (self.px.0, HEADER_ROWS * (self.px.1 / self.grid.1))
    }
    fn capture_size(self, graphics: Graphics) -> Pair {
        let rows = self.grid.1 - HEADER_ROWS - u32::from(graphics == Graphics::Sixel);
        (self.px.0, rows * (self.px.1 / self.grid.1))
    }
    fn page_origin(self) -> String {
        format!("\x1b[{};1H", HEADER_ROWS + 1)
    }
    fn page_point(self, cell: (i16, i16), origin: (i16, i16), bottom_line: bool) -> Option<Pair> {
        let col = u32::try_from(i32::from(cell.0) - i32::from(origin.0)).ok()?;
        let row = u32::try_from(i32::from(cell.1) - i32::from(origin.1)).ok()?;
        if col >= self.grid.0 || row >= self.grid.1 - u32::from(bottom_line) {
            return None;
        }
        let (cw, ch) = (self.px.0 / self.grid.0, self.px.1 / self.grid.1);
        Some((
            col * cw + cw / 2,
            row.checked_sub(HEADER_ROWS)? * ch + ch / 2,
        ))
    }
    fn placement(self, bottom_line: bool) -> Placement {
        Placement {
            id: Id::MIN,
            columns: Id::new(self.grid.0).unwrap(),
            rows: Id::new(self.grid.1 - HEADER_ROWS - u32::from(bottom_line)).unwrap(),
        }
    }
    /// Position and place as one VT write, after the image is stored. Never
    /// anchor a new frame at the last cursor position used to paint chrome.
    fn kitty_put(self, id: Id, cropped: bool) -> String {
        let p = self.placement(cropped);
        let put = if cropped {
            let height = p.rows.get() * (self.px.1 / self.grid.1);
            graphics::crop_put(
                id,
                p,
                0,
                Id::new(self.px.0).unwrap(),
                Id::new(height).unwrap(),
                Replies::Quiet,
            )
        } else {
            graphics::put(id, p, Replies::Quiet)
        };
        self.page_origin() + &put
    }
    fn measure(inp: Port, out: Port, graphics: Graphics) -> io::Result<Self> {
        let _vt = console::input_mode(inp, true)?;
        let r = Reader::start(false)?;
        let mut received = 0;
        retry_geometry(Instant::now() + GEOMETRY_TIMEOUT, |end| {
            Self::sample(&r, out, graphics, end, &mut received)
        })
    }
    fn sample(
        r: &Reader,
        out: Port,
        mode: Graphics,
        end: Instant,
        received: &mut usize,
    ) -> io::Result<Self> {
        let before = out.cells()?;
        let id = (mode == Graphics::Kitty).then(fresh_id);
        if let Some(id) = id {
            out.write(graphics::query(id).as_bytes())?;
        }
        out.write(b"\x1b[14t\x1b[16t\x1b[18t")?;
        let (mut parser, mut sz, mut kitty_ok) = (Parser::default(), Sizes::default(), false);
        while (id.is_some() && !kitty_ok) || !sz.complete() {
            let wait = end.saturating_duration_since(Instant::now());
            let packet = if wait.is_zero() {
                None
            } else {
                r.packet(wait)?
            };
            let Some(packet) = packet else {
                return Err(unsettled(format!(
                    "incomplete {mode:?} viewport replies: Kitty ACK={:?}, Win32={before:?}, CSI grid={:?} cell={:?} area={:?}",
                    id.map(|_| kitty_ok),
                    sz.grid,
                    sz.cell,
                    sz.area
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
                        } if Some(image) == id => {
                            if message != "OK" {
                                return Err(bad("graphics query rejected"));
                            }
                            kitty_ok = true;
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
                "Win32 before={before:?} after={grid:?}, CSI grid={vt_grid:?} cell=({cw}, {ch}) area={area:?}; need matching geometry and at least 10x4 cells"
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
fn click_point<T: Copy + Eq>(pressed: &mut Option<T>, down: bool, hit: Option<T>) -> Option<T> {
    if down {
        *pressed = hit;
        None
    } else {
        pressed.take().filter(|p| Some(*p) == hit)
    }
}
fn edit_text(first: u8, repeat: u16, pending: &mut VecDeque<InputEvent>) -> String {
    let mut cmd = String::from("form-text ");
    const PREFIX_LEN: usize = "form-text ".len();
    cmd.extend(std::iter::repeat_n(char::from(first), usize::from(repeat)));
    // A burst is one edit; don't cross a Backspace, motion, click or other event.
    while let Some(InputEvent::Key(k)) = pending.front().copied() {
        let Some(ch) = keys::text_byte(k) else {
            break;
        };
        let n = usize::from(k.repeat);
        if cmd.len() - PREFIX_LEN + n > keys::TEXT_BURST {
            break;
        }
        pending.pop_front();
        cmd.extend(std::iter::repeat_n(char::from(ch), n));
    }
    cmd
}

struct Update {
    editing: bool,
    painted: bool,
}

#[derive(Default)]
struct TransferStats {
    bytes: usize,
    chunks: usize,
    write_calls: usize,
}

struct Screen {
    out: Port,
    graphics: Graphics,
    id: Id,
    has_image: bool,
    line_row: Option<u32>,
    chrome: Strip,
    chrome_id: Id,
    chrome_key: Option<(Geometry, u32, Option<address::Draft>)>,
    trace_frames: bool,
}
impl Drop for Screen {
    fn drop(&mut self) {
        if self.graphics == Graphics::Kitty {
            let _ = self.out.write(graphics::delete(self.id, None).as_bytes());
            let _ = self
                .out
                .write(graphics::delete(self.chrome_id, None).as_bytes());
        }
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
    fn bottom_reserved(&self) -> bool {
        self.graphics == Graphics::Sixel || self.line_row.is_some()
    }
    fn toolbar(
        &mut self,
        g: Geometry,
        tabs: &Tabs,
        keyboard: &State,
        engine: &mut Engine,
    ) -> io::Result<()> {
        let draft = if let State::Address(d) = keyboard {
            Some(d)
        } else {
            None
        };
        if self.chrome_key.as_ref().is_some_and(|(grid, rev, d)| {
            *grid == g && *rev == engine.chrome_revision && d.as_ref() == draft
        }) {
            return Ok(());
        }
        let strip = tabs.strip(g.grid.0, (g.px.0 / g.grid.0, g.px.1 / g.grid.1));
        let size = g.toolbar_size();
        let f = engine.request(&strip.command(size, draft))?;
        if f.notice || f.patch.is_some() || f.size != Some(size) || f.image.is_empty() {
            return Err(bad(
                "invalid toolbar raster; rebuild the matching WebView2 host",
            ));
        }
        self.out.write(b"\x1b[H")?;
        match self.graphics {
            Graphics::Kitty => {
                graphics::transfer(
                    Pixels::Png(&f.image),
                    self.chrome_id,
                    None,
                    Replies::Quiet,
                    |s| self.out.write(s.as_bytes()),
                )?;
                let place = Placement {
                    id: Id::MIN,
                    columns: Id::new(g.grid.0).unwrap(),
                    rows: Id::new(HEADER_ROWS).unwrap(),
                };
                self.out.write(
                    format!(
                        "\x1b[H{}",
                        graphics::put(self.chrome_id, place, Replies::Quiet)
                    )
                    .as_bytes(),
                )?;
            }
            Graphics::Sixel => {
                // Leave the same small bottom inset unpainted as the alpha
                // strip in the Kitty PNG. Never touch the page image or its diff base.
                let h = size.1 - (size.1 / 10);
                let len = (size.0 * h * 3) as usize;
                self.out
                    .write(sixel::encode(size.0, h, &f.image[..len])?.as_bytes())?;
            }
        }
        self.out.write(g.page_origin().as_bytes())?;
        self.chrome_key = Some((g, engine.chrome_revision, draft.cloned()));
        self.chrome = strip;
        Ok(())
    }
    fn clear_image(&mut self) -> io::Result<()> {
        self.chrome = Strip::default();
        self.chrome_key = None;
        match self.graphics {
            Graphics::Kitty => {
                self.out
                    .write(graphics::delete(self.chrome_id, None).as_bytes())?;
                self.out.write(graphics::delete(self.id, None).as_bytes())
            }
            Graphics::Sixel => self.out.write(b"\x1b[2J"),
        }
    }
    fn resize(&mut self, g: Geometry, engine: &mut Engine) -> io::Result<bool> {
        self.reset_surface()?;
        let (w, h) = g.capture_size(self.graphics);
        self.show(g, engine, &format!("resize {w}x{h}"))
    }
    fn reset_surface(&mut self) -> io::Result<()> {
        self.clear_image()?;
        self.has_image = false;
        self.line_row = None;
        self.out.write(b"\x1b[2J")
    }
    fn line(&mut self, g: Geometry, msg: &str) -> io::Result<()> {
        // Only a prompt or an operation notice temporarily covers the last row.
        // Crop the existing placement; don't reflow the page or retransmit it on each keystroke.
        if !self.bottom_reserved() && self.has_image {
            self.out.write(g.kitty_put(self.id, true).as_bytes())?;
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
            if self.has_image && self.graphics == Graphics::Kitty {
                self.out.write(g.kitty_put(self.id, false).as_bytes())?;
            }
        }
        Ok(())
    }
    // Count only the image payload commands, not cursor moves or independent placement.
    fn draw(&self, g: Geometry, f: &Frame) -> io::Result<TransferStats> {
        let (w, h) = g.capture_size(self.graphics);
        if f.size != Some((w, h)) {
            return Err(bad("WebView2 capture size != measured content viewport"));
        }
        let mut stats = TransferStats::default();
        let mut send = |command: &str| {
            stats.write_calls += self.out.write_counted(command.as_bytes())?;
            stats.chunks += 1;
            stats.bytes += command.len();
            Ok(())
        };
        if let Some(patch) = &f.patch {
            if self.graphics != Graphics::Kitty || !self.has_image {
                return Err(bad("WebView2 patch without a base image"));
            }
            graphics::patch_rgba(
                self.id,
                patch.origin,
                patch.size,
                &f.image,
                Replies::Quiet,
                send,
            )?;
        } else if self.graphics == Graphics::Sixel {
            let data = sixel::encode(w, h, &f.image)?;
            self.out.write(g.page_origin().as_bytes())?;
            send(&data)?;
        } else {
            graphics::transfer(Pixels::Png(&f.image), self.id, None, Replies::Quiet, send)?;
            self.out
                .write(g.kitty_put(self.id, self.line_row.is_some()).as_bytes())?;
        }
        Ok(stats)
    }
    fn draw_measured(
        &self,
        g: Geometry,
        f: &Frame,
        op: &str,
        host: Option<Duration>,
    ) -> io::Result<()> {
        let start = host.map(|_| Instant::now());
        let stats = self.draw(g, f)?;
        if let (Some(start), Some(host)) = (start, host) {
            let send = start.elapsed();
            let kind = match (self.graphics, &f.patch) {
                (Graphics::Kitty, Some(_)) => "patch",
                (Graphics::Kitty, None) => "png",
                (Graphics::Sixel, _) => "sixel",
            };
            eprintln!(
                "browser-frame kind={kind} bytes={} host_ms={:.3} send_ms={:.3} op={op} chunks={} write_calls={}",
                stats.bytes,
                host.as_secs_f64() * 1000.0,
                send.as_secs_f64() * 1000.0,
                stats.chunks,
                stats.write_calls,
            );
        }
        Ok(())
    }
    fn update(&mut self, g: Geometry, engine: &mut Engine, cmd: &str) -> io::Result<Update> {
        let started = self.trace_frames.then(Instant::now);
        let f = engine.request(cmd)?;
        let host = started.map(|t| t.elapsed());
        if let Some(host) = host {
            let op = match cmd.split_once(' ') {
                Some(("defer-nav", action)) if action.starts_with("click") => Some("click"),
                Some(("defer-nav", _)) => Some("navigate"),
                Some(("defer-scroll", _)) => Some("scroll"),
                Some(("form-text" | "form-key", _)) => Some("edit"),
                _ => None,
            };
            if let Some(op) = op {
                eprintln!(
                    "browser-input op={op} host_ms={:.3}",
                    host.as_secs_f64() * 1000.0
                );
            }
        }
        self.update_frame(g, &f, cmd, host)
    }
    fn update_frame(
        &mut self,
        g: Geometry,
        f: &Frame,
        cmd: &str,
        host: Option<Duration>,
    ) -> io::Result<Update> {
        // Edits and deferred scrolls reply before the next refresh. Empty
        // frames on this path are intentional and don't replace the page.
        let painted = !f.image.is_empty();
        if painted {
            let op = match cmd {
                REFRESH => "refresh",
                REFRESH_SCROLL => "scroll",
                _ => "edit",
            };
            self.draw_measured(g, f, op, host)?;
            // A refresh may restore a full image after show() cleared it on a
            // host error. Future patches must use that newly painted base.
            self.has_image = true;
        } else if f.notice && self.line_row.is_none() {
            self.line(g, &f.status)?;
        }
        Ok(Update {
            editing: f.edit_ready,
            painted,
        })
    }
    fn scroll(
        &mut self,
        g: Geometry,
        engine: &mut Engine,
        cmd: &str,
        keyboard: &mut State,
        refresh: &mut RefreshClock,
    ) -> io::Result<()> {
        if self.graphics == Graphics::Kitty && self.has_image {
            keyboard.edit_reply(
                self.update(g, engine, &format!("defer-scroll {cmd}"))?
                    .editing,
            );
            refresh.scrolled(Instant::now());
        } else {
            // Keep Sixel and recovery without a base image on the full redraw path.
            keyboard.edit_reply(self.show(g, engine, cmd)?);
            refresh.redrawn(Instant::now(), *keyboard == State::Editing);
        }
        Ok(())
    }
    fn navigate(
        &mut self,
        g: Geometry,
        engine: &mut Engine,
        cmd: &str,
        refresh: &mut RefreshClock,
    ) -> io::Result<bool> {
        self.dismiss(g)?;
        let reply = self.update(g, engine, &format!("{DEFER_NAV}{cmd}"))?;
        refresh.navigated(Instant::now());
        Ok(reply.editing)
    }
    fn click(
        &mut self,
        g: Geometry,
        engine: &mut Engine,
        (x, y): Pair,
        edit: bool,
        refresh: &mut RefreshClock,
        async_refresh: bool,
    ) -> io::Result<bool> {
        if async_refresh {
            let cmd = if edit { "click-edit" } else { "click" };
            return self.navigate(g, engine, &format!("{cmd} {x} {y}"), refresh);
        }
        let defer = edit && self.graphics == Graphics::Kitty;
        let cmd = if defer {
            "click-focus"
        } else if edit {
            "click-edit"
        } else {
            "click"
        };
        let started = self.trace_frames.then(Instant::now);
        let f = engine.request(&format!("{cmd} {x} {y}"))?;
        let host = started.map(|t| t.elapsed());
        if defer && f.edit_ready && !f.notice && f.image.is_empty() {
            // The host confirmed focus without capturing; leave the page in place.
            self.dismiss(g)?;
            refresh.focused(Instant::now());
            if let Some(host) = host {
                eprintln!(
                    "browser-input op=click-focus host_ms={:.3}",
                    host.as_secs_f64() * 1000.0,
                );
            }
            return Ok(true);
        }
        let editing = self.show_frame(g, &f, "redraw", host)?;
        refresh.redrawn(Instant::now(), editing);
        Ok(editing)
    }
    fn show(&mut self, g: Geometry, engine: &mut Engine, cmd: &str) -> io::Result<bool> {
        let started = self.trace_frames.then(Instant::now);
        let f = engine.request(cmd)?;
        let host = started.map(|t| t.elapsed());
        // Log categories only: commands may contain a private URL.
        let op = if cmd.starts_with("wheel ") || matches!(cmd, "up" | "down") {
            "scroll"
        } else if cmd.starts_with("resize ") {
            "resize"
        } else {
            "redraw"
        };
        self.show_frame(g, &f, op, host)
    }
    fn show_frame(
        &mut self,
        g: Geometry,
        f: &Frame,
        op: &str,
        host: Option<Duration>,
    ) -> io::Result<bool> {
        if f.patch.is_some() {
            return Err(bad("WebView2 sent a patch in place of a full redraw"));
        }
        self.erase_line()?;
        if !f.image.is_empty() {
            self.draw_measured(g, f, op, host)?;
        } else {
            // The engine may already have navigated. Do not leave a stale page
            // on screen under an error status.
            self.clear_image()?;
        }
        self.has_image = !f.image.is_empty();
        if f.notice || !self.has_image {
            self.line(g, &f.status)?;
        }
        Ok(f.edit_ready)
    }
}
struct BrowseOptions {
    url: String,
    vim: bool,
    graphics: Graphics,
    capture: Capture,
    trace_frames: bool,
}

impl BrowseOptions {
    fn parse(mut args: impl Iterator<Item = String>) -> io::Result<Option<Self>> {
        let (mut vim, mut url, mut graphics) = (false, None, None);
        let (mut kitty_capture, mut trace_frames) = (None, false);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--help" | "-h" => return Ok(None),
                "--vim" if !vim => vim = true,
                "--kitty-damage" | "--kitty-fast-capture" => {
                    if kitty_capture.is_some() {
                        return Err(bad("choose just one Kitty capture option"));
                    }
                    kitty_capture = Some(if arg == "--kitty-damage" {
                        Capture::Damage
                    } else {
                        Capture::AsyncPng { fast: true }
                    });
                }
                "--trace-frames" if !trace_frames => trace_frames = true,
                "--graphics" if graphics.is_none() => {
                    graphics = Some(match args.next().as_deref() {
                        Some("kitty") => Graphics::Kitty,
                        Some("sixel") => Graphics::Sixel,
                        _ => return Err(bad("--graphics expects kitty or sixel")),
                    });
                }
                _ if url.is_none() && url_ok(&arg) => url = Some(arg),
                _ => return Err(bad("invalid arguments (browse --help)")),
            }
        }
        let graphics = graphics.unwrap_or_default();
        let capture = match graphics {
            Graphics::Kitty => kitty_capture.unwrap_or(Capture::AsyncPng { fast: false }),
            Graphics::Sixel if kitty_capture.is_none() => Capture::Rgb,
            Graphics::Sixel => return Err(bad("Kitty capture options require Kitty graphics")),
        };
        Ok(Some(Self {
            url: url.unwrap_or_else(|| HOME.into()),
            vim,
            graphics,
            capture,
            trace_frames,
        }))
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
    let mut g = Geometry::measure(inp, out, options.graphics)?;
    let mut engine = Engine::start(g.capture_size(options.graphics), options.capture)?;
    let id = fresh_id();
    let chrome_id = Id::new(id.get().wrapping_add(1)).unwrap_or(Id::MIN);
    let mut screen = Screen {
        out,
        graphics: options.graphics,
        id,
        chrome_id,
        has_image: false,
        line_row: None,
        chrome: Strip::default(),
        chrome_key: None,
        trace_frames: options.trace_frames,
    };
    out.write(b"\x1b[?1049h\x1b[0m\x1b[2J\x1b[?25l\x1b[?1006h\x1b[?1000h")?;
    screen.show(g, &mut engine, &format!("open {}", options.url))?;
    let mut tabs = Tabs::default();
    let mut keyboard = State::Normal;
    let mut pending = VecDeque::new();
    let mut pressed = None;
    let mut refresh = RefreshClock::new(options.graphics, Instant::now());
    let async_refresh = matches!(options.capture, Capture::AsyncPng { .. });
    let mut in_flight = None::<(Instant, &'static str)>;
    let mut poll_at = refresh.next;
    let mut input_turns = 0;
    loop {
        let viewport = out.viewport()?;
        if viewport.size != g.grid {
            g = Geometry::measure(inp, out, options.graphics)?;
            let editing = screen.resize(g, &mut engine)?;
            keyboard.edit_reply(editing);
            refresh.redrawn(Instant::now(), keyboard == State::Editing);
            pressed = None;
            continue; // Re-read the origin too; the resize may have settled on a later grid.
        }
        screen.toolbar(g, &tabs, &keyboard, &mut engine)?;
        let now = Instant::now();
        let due_at = if in_flight.is_some() {
            poll_at
        } else {
            refresh.next
        };
        if now >= due_at {
            // Process ready input before asking the host to send image bytes.
            // After a bounded number of turns, let the image catch up too.
            if async_refresh
                && input_turns < INPUT_PRIORITY_LIMIT
                && (!pending.is_empty() || inp.has_event(0)?)
            {
                input_turns += 1;
            } else {
                input_turns = 0;
                if async_refresh {
                    let (start, cmd, request) = if let Some((start, cmd)) = in_flight {
                        if now.duration_since(start) >= CAPTURE_TIMEOUT {
                            return Err(bad("WebView2 async capture timed out"));
                        }
                        (start, cmd, POLL_REFRESH)
                    } else {
                        let cmd = refresh.poll_command(now);
                        (now, cmd, cmd)
                    };
                    let f = engine.request(request)?;
                    if f.capture_pending {
                        // This reply carries current edit state, not state at capture start.
                        keyboard.edit_reply(f.edit_ready);
                        in_flight = Some((start, cmd));
                        poll_at = Instant::now() + CAPTURE_POLL;
                    } else {
                        in_flight = None;
                        let host = screen.trace_frames.then(|| start.elapsed());
                        let update = screen.update_frame(g, &f, cmd, host)?;
                        keyboard.edit_reply(update.editing);
                        refresh.polled(
                            start,
                            Instant::now(),
                            keyboard == State::Editing,
                            update.painted,
                        );
                    }
                } else {
                    let painted = if screen.has_image {
                        let update = screen.update(g, &mut engine, refresh.poll_command(now))?;
                        keyboard.edit_reply(update.editing);
                        update.painted
                    } else {
                        false
                    };
                    refresh.polled(now, Instant::now(), keyboard == State::Editing, painted);
                }
            }
        }
        if pending.is_empty() {
            let due_at = if in_flight.is_some() {
                poll_at
            } else {
                refresh.next
            };
            let wait = due_at.saturating_duration_since(Instant::now());
            if !inp.has_event(wait.as_millis() as u32 + 1)? {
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
        let effect = match event {
            InputEvent::CancelClick => continue,
            InputEvent::LeftButton { cell, down } => {
                let col = i32::from(cell.0) - i32::from(viewport.origin.0);
                let row = i32::from(cell.1) - i32::from(viewport.origin.1);
                let hit = if (0..HEADER_ROWS as i32).contains(&row) {
                    u32::try_from(col).ok().and_then(|c| screen.chrome.hit(c))
                } else if !matches!(keyboard, State::Address(_)) && screen.has_image {
                    g.page_point(cell, viewport.origin, screen.bottom_reserved())
                        .map(Hit::Page)
                } else {
                    None
                };
                let Some(hit) = click_point(&mut pressed, down, hit) else {
                    continue;
                };
                match hit {
                    Hit::Page(point) => {
                        let edit = !options.vim || keyboard == State::Editing;
                        keyboard.edit_reply(screen.click(
                            g,
                            &mut engine,
                            point,
                            edit,
                            &mut refresh,
                            async_refresh,
                        )?);
                        continue;
                    }
                    Hit::Reload => {
                        keyboard = State::Normal;
                        Effect::Command("reload")
                    }
                    Hit::Address => keyboard.address(&engine.source),
                    Hit::Tab(op) => Effect::Tab(op),
                }
            }
            InputEvent::Key(k) => keyboard.press_at(options.vim, k, &engine.source),
            InputEvent::Wheel { cell, delta } => {
                let dy = wheel_delta(cell, delta, &mut pending);
                if let Some((x, y)) = g.page_point(cell, viewport.origin, screen.bottom_reserved())
                {
                    screen.scroll(
                        g,
                        &mut engine,
                        &format!("wheel {x} {y} {dy}"),
                        &mut keyboard,
                        &mut refresh,
                    )?;
                }
                continue;
            }
        };
        let cmd = match effect {
            Effect::Tab(op) => {
                if op == TabAction::Close && tabs.len() == 1 {
                    break;
                }
                let Some((id, verb)) = tabs.target(op) else {
                    if op == TabAction::New {
                        screen.line(g, "Tab limit reached")?;
                    }
                    continue;
                };
                // Commit only after the host confirms which controller owns the reply.
                let (w, h) = g.capture_size(options.graphics);
                let f = engine.request(&format!("tabs {verb} {id} {w}x{h}"))?;
                if engine.tab != id {
                    if !f.notice {
                        return Err(bad("WebView2 did not acknowledge tab change"));
                    }
                    screen.line(g, &f.status)?;
                    continue;
                }
                tabs.commit(id, verb);
                pressed = None;
                in_flight = None;
                input_turns = 0;
                screen.reset_surface()?;
                keyboard = State::Normal;
                keyboard.edit_reply(screen.show_frame(g, &f, "tab", None)?);
                if op == TabAction::New {
                    keyboard.address(&engine.source);
                }
                refresh = RefreshClock::new(options.graphics, Instant::now());
                continue;
            }
            Effect::Ignore => continue,
            Effect::Quit => break,
            Effect::Dismiss => {
                screen.dismiss(g)?;
                continue;
            }
            Effect::ShowAddress { blur } => {
                if blur {
                    // Leave form editing without undoing input. Dismissing the
                    // address prompt must not let a refresh restore that focus.
                    screen.show(g, &mut engine, "end-text")?;
                    refresh.redrawn(Instant::now(), false);
                }
                screen.dismiss(g)?;
                continue;
            }
            Effect::BeginText => "begin-text".into(),
            Effect::EndText => "end-text".into(),
            Effect::Text(ch, repeat) => {
                let cmd = edit_text(ch, repeat, &mut pending);
                keyboard.edit_reply(screen.update(g, &mut engine, &cmd)?.editing);
                refresh.edited(Instant::now());
                continue;
            }
            Effect::EditKey {
                code,
                repeat,
                shift,
            } => {
                let cmd = format!("form-key {code} {repeat} {}", u8::from(shift));
                keyboard.edit_reply(screen.update(g, &mut engine, &cmd)?.editing);
                if async_refresh && code == 13 {
                    refresh.navigated(Instant::now());
                } else {
                    refresh.edited(Instant::now());
                }
                continue;
            }
            Effect::Focus(shift) => match (options.vim, shift) {
                (false, false) => "tab-edit",
                (false, true) => "shift-tab-edit",
                (true, false) => "tab",
                (true, true) => "shift-tab",
            }
            .into(),
            Effect::Open(s) => {
                if !url_ok(&s) {
                    screen.line(g, "Invalid URL (use http(s):// or file:///C:/...)")?;
                    continue;
                }
                format!("open {s}")
            }
            Effect::Command(cmd @ ("up" | "down")) => {
                screen.scroll(g, &mut engine, cmd, &mut keyboard, &mut refresh)?;
                continue;
            }
            Effect::Command(cmd) => cmd.into(),
            Effect::Redraw => {
                let next = Geometry::measure(inp, out, options.graphics)?;
                if next != g {
                    g = next;
                    keyboard.edit_reply(screen.resize(g, &mut engine)?);
                    refresh.redrawn(Instant::now(), keyboard == State::Editing);
                    continue;
                }
                "paint".into()
            }
        };
        if async_refresh && is_navigation(&cmd) {
            keyboard.edit_reply(screen.navigate(g, &mut engine, &cmd, &mut refresh)?);
        } else {
            keyboard.edit_reply(screen.show(g, &mut engine, &cmd)?);
            refresh.redrawn(Instant::now(), keyboard == State::Editing);
        }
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
            assert_eq!(options.vim, enabled);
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
        for url in [
            "https://example.org/path?q=x",
            "file:///C:/dev/target/doc/index.html",
            "FILE:///d:/space%20here/%E6%97%A5.html?mode=doc#section",
        ] {
            assert!(url_ok(url), "{url}");
            assert_eq!(
                BrowseOptions::parse([url.to_owned()].into_iter())
                    .unwrap()
                    .unwrap()
                    .url,
                url
            );
        }
        for s in [
            "https:///path",
            "https://a@b/",
            "https://x/\nq",
            "https://x\\bad",
            "file://server/share/index.html",
            "file:////server/share/index.html",
            "file://localhost/C:/doc/index.html",
            "file:///tmp/a",
            "file:///C:/",
            "file:///C:/doc/#fragment",
            "file:///C:/space here/index.html",
            "file:///C:/日.html",
            "file:///C:\\doc\\index.html",
            "file:///C:/doc/\nindex.html",
            "C:/doc/index.html",
            "javascript:alert(1)",
        ] {
            assert!(!url_ok(s), "{s}");
        }
        assert_eq!(safe_text("a\x1b[H漢", 5), "a?[H?");
    }
    #[test]
    fn graphics_backend_is_explicit() {
        let parse = |args: &[&str]| BrowseOptions::parse(args.iter().map(|s| s.to_string()));
        for (args, graphics, capture) in [
            (&[][..], Graphics::Kitty, Capture::AsyncPng { fast: false }),
            (
                &["--graphics", "kitty"],
                Graphics::Kitty,
                Capture::AsyncPng { fast: false },
            ),
            (
                &["--graphics", "sixel", "--vim", HOME],
                Graphics::Sixel,
                Capture::Rgb,
            ),
            (&["--kitty-damage"], Graphics::Kitty, Capture::Damage),
            (
                &["--kitty-fast-capture"],
                Graphics::Kitty,
                Capture::AsyncPng { fast: true },
            ),
        ] {
            let options = parse(args).unwrap().unwrap();
            assert_eq!(options.graphics, graphics);
            assert_eq!(options.capture, capture);
            assert!(!options.trace_frames);
        }
        assert!(parse(&["--trace-frames"]).unwrap().unwrap().trace_frames);
        for args in [
            &["--graphics"][..],
            &["--graphics", "auto"],
            &["--graphics", "sixel", "--graphics", "kitty"],
            &["--kitty-damage", "--graphics", "sixel"],
            &["--kitty-damage", "--kitty-damage"],
            &["--kitty-fast-capture", "--graphics", "sixel"],
            &["--kitty-fast-capture", "--kitty-damage"],
            &["--kitty-fast-capture", "--kitty-fast-capture"],
            &["--kitty-sync-refresh"],
        ] {
            assert!(parse(args).is_err());
        }
    }
    #[test]
    fn pointer_targets_only_content_relative_to_buffer_window() {
        let g = Geometry {
            grid: (80, 24),
            px: (800, 480),
        };
        let origin = (4, 7);
        assert_eq!(g.page_point(origin, origin, false), None);
        assert_eq!(g.page_point((4, 8), origin, false), None);
        assert_eq!(g.page_point((4, 9), origin, false), Some((5, 10)));
        assert_eq!(g.page_point((83, 30), origin, false), Some((795, 430)));
        assert_eq!(g.page_point((83, 30), origin, true), None);
        assert_eq!(g.page_point((83, 29), origin, true), Some((795, 410)));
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
    fn printable_bursts_stop_at_edit_keys() {
        let key = |unit, repeat| {
            InputEvent::Key(console::KeyPress {
                unit,
                repeat,
                ..console::KeyPress::default()
            })
        };
        let backspace = key(8, 3);
        let mut q = [key(113, 2), key(32, 1), backspace, key(97, 1)].into();
        assert_eq!(edit_text(b'j', 1, &mut q), "form-text jqq ");
        assert_eq!(q.front(), Some(&backspace));
        let mut q = [key(120, 3)].into();
        assert_eq!(
            edit_text(b'q', 1023, &mut q).len(),
            "form-text ".len() + 1023
        );
        assert_eq!(q.front(), Some(&key(120, 3)));
    }

    #[test]
    fn wheel_bursts_preserve_direction_cell_and_key_order() {
        let cell = (1, 4);
        let wheel = |cell, delta| InputEvent::Wheel { cell, delta };
        for fence in [
            InputEvent::Key(console::KeyPress {
                unit: 113,
                repeat: 1,
                ..console::KeyPress::default()
            }),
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
        assert_eq!(g.page_point((63, 60), (0, 0), false), Some((698, 1287)));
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
        assert!(err.to_string().contains("CSI grid=(80, 24)"));
    }
    #[test]
    fn normal_viewport_and_placement_fill_pane() {
        let s = Sizes {
            grid: Some((80, 24)),
            cell: Some((10, 20)),
            area: Some((800, 480)),
        };
        let g = Geometry::from_sizes((80, 24), (80, 24), s).unwrap();
        assert_eq!(g.toolbar_size(), (800, 40));
        assert_eq!(g.capture_size(Graphics::Kitty), (800, 440));
        assert_eq!(g.capture_size(Graphics::Sixel), (800, 420));
        assert_eq!(g.page_point((79, 22), (0, 0), true), Some((795, 410)));
        assert_eq!(g.page_point((79, 23), (0, 0), true), None);
        assert_eq!(g.placement(false).rows.get(), 22);
        assert_eq!(g.placement(true).rows.get(), 21);
        for cropped in [false, true] {
            assert!(
                g.kitty_put(Id::MIN, cropped)
                    .starts_with("\x1b[3;1H\x1b_Ga=p,")
            );
        }
        let tiny = Geometry {
            grid: (10, 4),
            px: (100, 80),
        };
        assert_eq!(tiny.capture_size(Graphics::Sixel), (100, 20));
        assert_eq!(tiny.page_point((0, 2), (0, 0), true), Some((5, 10)));
    }
}
