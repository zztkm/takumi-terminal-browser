//! Single outstanding request over two anonymous pipes to our own STA helper.
use super::bad;
use std::{
    env, fs,
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};

const HOST_EXE: &str = "ttb-webview2-host.exe";
const HOST_PATHS: &str = "ttb-webview2.paths";
const CORE_DLL: &str = "Microsoft.Web.WebView2.Core.dll";
const LOADER_DLL: &str = "WebView2Loader.dll";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const LIMIT: usize = 40 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Capture {
    AsyncPng { fast: bool },
    Rgb,
    Damage,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Patch {
    pub origin: (u32, u32),
    pub size: (u32, u32),
}
pub(super) struct Frame {
    chrome_revision: u32,
    pub edit_ready: bool,
    pub capture_pending: bool,
    pub status: String,
    pub notice: bool,
    pub image: Vec<u8>,
    pub size: Option<(u32, u32)>,
    pub patch: Option<Patch>,
}
fn read_frame(r: &mut impl Read, capture: Capture) -> io::Result<Frame> {
    let mut header = [0; 16];
    r.read_exact(&mut header)?;
    let text = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
    let n = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
    let flags = u32::from_le_bytes(header[12..16].try_into().unwrap());
    let magic = match capture {
        Capture::AsyncPng { .. } => b"RBA1",
        Capture::Rgb => b"RBW8",
        Capture::Damage => b"RBW9",
    };
    if &header[..4] != magic {
        return Err(bad(
            "WebView2 host protocol mismatch; re-extract the release ZIP or rebuild with scripts/Build-Browser.ps1",
        ));
    }
    let delta = flags & 4 != 0;
    let capture_pending = flags & 8 != 0;
    let valid_flags = match capture {
        Capture::AsyncPng { .. } if capture_pending => flags & !9 == 0 && text == 0 && n == 0,
        Capture::Damage => flags & !7 == 0,
        _ => flags & !3 == 0,
    };
    if !valid_flags || text > 4096 || n > LIMIT {
        return Err(bad("invalid WebView2 frame header"));
    }
    let mut msg = vec![0; text];
    r.read_exact(&mut msg)?;
    let mut patch = None;
    let (n, raw_size) = if delta {
        if n <= 24 {
            return Err(bad("missing WebView2 patch metadata or pixels"));
        }
        let mut metadata = [0; 24];
        r.read_exact(&mut metadata)?;
        let words = metadata.as_chunks::<4>().0;
        let [w, h, x, y, pw, ph] = std::array::from_fn(|i| u32::from_le_bytes(words[i]));
        if takumi_terminal_browser::sixel::rgb_len(w, h).is_none()
            || x.checked_add(pw).is_none_or(|right| right > w)
            || y.checked_add(ph).is_none_or(|bottom| bottom > h)
            || takumi_terminal_browser::sixel::rgb_len(pw, ph).map(|n| n / 3 * 4) != Some(n - 24)
        {
            return Err(bad("invalid WebView2 patch dimensions or length"));
        }
        patch = Some(Patch {
            origin: (x, y),
            size: (pw, ph),
        });
        (n - 24, Some((w, h)))
    } else if matches!(capture, Capture::Rgb) && n != 0 {
        if n < 8 {
            return Err(bad("missing WebView2 RGB dimensions"));
        }
        let mut dimensions = [0; 8];
        r.read_exact(&mut dimensions)?;
        let w = u32::from_le_bytes(dimensions[..4].try_into().unwrap());
        let h = u32::from_le_bytes(dimensions[4..].try_into().unwrap());
        if takumi_terminal_browser::sixel::rgb_len(w, h) != Some(n - 8) {
            return Err(bad("invalid WebView2 RGB dimensions or length"));
        }
        (n - 8, Some((w, h)))
    } else {
        (n, None)
    };
    let mut image = vec![0; n];
    r.read_exact(&mut image)?;
    let size = raw_size.or_else(|| png_size(&image));
    Ok(Frame {
        chrome_revision: 0,
        edit_ready: flags & 1 != 0,
        capture_pending,
        notice: flags & 2 != 0,
        status: String::from_utf8_lossy(&msg).into_owned(),
        image,
        size,
        patch,
    })
}
fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.get(..16)? != b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" {
        return None;
    }
    Some((
        u32::from_be_bytes(b.get(16..20)?.try_into().ok()?),
        u32::from_be_bytes(b.get(20..24)?.try_into().ok()?),
    ))
}
// Version the session envelope independently of the PNG/RGB/damage payloads.
fn read_reply(r: &mut impl Read, capture: Capture) -> io::Result<(u32, String, Frame)> {
    let mut h = [0; 16];
    r.read_exact(&mut h)?;
    if &h[..4] != b"TTB2" {
        return Err(bad(
            "WebView2 host protocol mismatch; rebuild or re-extract the complete ZIP",
        ));
    }
    let tab = u32::from_le_bytes(h[4..8].try_into().unwrap());
    let len = u32::from_le_bytes(h[8..12].try_into().unwrap()) as usize;
    if tab == 0 || len > super::keys::ADDRESS_LIMIT {
        return Err(bad("invalid tab or URL length"));
    }
    let mut url = vec![0; len];
    r.read_exact(&mut url)?;
    let url = String::from_utf8(url).map_err(|_| bad("invalid WebView2 source URL"))?;
    let mut frame = read_frame(r, capture)?;
    frame.chrome_revision = u32::from_le_bytes(h[12..].try_into().unwrap());
    Ok((tab, url, frame))
}
struct Workspace(PathBuf);
impl Workspace {
    fn new() -> io::Result<Self> {
        let path = env::temp_dir().join(format!(
            "rex-browser-{}-{}",
            std::process::id(),
            crate::fresh_id()
        ));
        fs::create_dir(&path)?; // Never adopt or erase an existing profile.
        let dir = Self(path);
        let home = dir.0.join("home");
        fs::create_dir(&home)?;
        fs::write(
            home.join("index.html"),
            include_bytes!("../../browser/home/index.html"),
        )?;
        fs::write(
            home.join("reader.html"),
            include_bytes!("../../browser/home/reader.html"),
        )?;
        fs::write(
            home.join("live.html"),
            include_bytes!("../../browser/home/live.html"),
        )?;
        fs::write(
            home.join("fps.html"),
            include_bytes!("../../browser/home/fps.html"),
        )?;
        fs::write(
            home.join("input-latency.html"),
            include_bytes!("../../browser/home/input-latency.html"),
        )?;
        Ok(dir)
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        for _ in 0..20 {
            if fs::remove_dir_all(&self.0).is_ok() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        eprintln!("Temporary browser profile still in use: {:?}", self.0);
    }
}
pub(super) struct Engine {
    child: Child,
    rx: Receiver<io::Result<(u32, String, Frame)>>,
    pub tab: u32,
    pub chrome_revision: u32,
    pub source: String,
    _dir: Workspace,
    _host_guard: fs::File,
}
impl Engine {
    pub fn start(size: (u32, u32), capture: Capture) -> io::Result<Self> {
        Self::start_at(&env::current_exe()?.with_file_name(HOST_EXE), size, capture)
    }
    fn start_at(exe: &Path, (w, h): (u32, u32), capture: Capture) -> io::Result<Self> {
        let has_local_sdk =
            exe.with_file_name(CORE_DLL).is_file() && exe.with_file_name(LOADER_DLL).is_file();
        if !exe.is_file() || !(has_local_sdk || exe.with_file_name(HOST_PATHS).is_file()) {
            return Err(bad(
                "Browser host or SDK DLLs missing. Extract the full release ZIP or run scripts/Build-Browser.ps1.",
            ));
        }
        let host_guard = crate::update::open_browser_host(exe)?;
        let dir = Workspace::new()?;
        let mut cmd = Command::new(exe);
        // The browser must not use a developer's debugging port or normal profile.
        for (k, _) in env::vars_os() {
            if k.to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("WEBVIEW2_")
            {
                cmd.env_remove(k);
            }
        }
        // This host speaks over pipes; it never needs a terminal of its own.
        cmd.creation_flags(CREATE_NO_WINDOW)
            .arg(&dir.0)
            .arg(w.to_string())
            .arg(h.to_string());
        match capture {
            Capture::AsyncPng { fast } => {
                cmd.arg(if fast { "async-fast-png" } else { "async-png" });
            }
            Capture::Rgb => {
                cmd.arg("rgb");
            }
            Capture::Damage => {
                cmd.arg("damage");
            }
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let mut pipe = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::sync_channel(1);
        let engine = Self {
            child,
            rx,
            tab: 1,
            chrome_revision: 0,
            source: String::new(),
            _dir: dir,
            _host_guard: host_guard,
        };
        thread::Builder::new()
            .name("WebView2 frame pipe".into())
            .spawn(move || {
                loop {
                    let result = read_reply(&mut pipe, capture);
                    let stop = result.is_err();
                    if tx.send(result).is_err() || stop {
                        break;
                    }
                }
            })?;
        Ok(engine)
    }
    pub fn request(&mut self, cmd: &str) -> io::Result<Frame> {
        let limit = if cmd.starts_with("toolbar ") {
            5000
        } else {
            4200
        };
        if cmd.len() > limit || cmd.contains(['\r', '\n']) {
            return Err(bad("invalid host command"));
        }
        let input = self
            .child
            .stdin
            .as_mut()
            .ok_or_else(|| bad("closed WebView2 host"))?;
        writeln!(input, "{cmd}")?;
        input.flush()?;
        let (tab, source, frame) = self
            .rx
            .recv_timeout(Duration::from_secs(25))
            .map_err(|_| bad("WebView2 response timeout or disconnection"))??;
        if tab != self.tab && !cmd.starts_with("tabs ") {
            return Err(bad("unexpected WebView2 tab"));
        }
        self.tab = tab;
        self.source = source;
        self.chrome_revision = frame.chrome_revision;
        if frame.capture_pending
            && !matches!(
                cmd,
                super::REFRESH | super::REFRESH_SCROLL | super::POLL_REFRESH
            )
        {
            return Err(bad("unexpected pending WebView2 capture"));
        }
        Ok(frame)
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        drop(self.child.stdin.take()); // EOF lets the host close its controller on the STA.
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(25));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const PNG: Capture = Capture::AsyncPng { fast: false };

    fn host_exe() -> PathBuf {
        env::var_os("REX_BROWSER_TEST_HOST")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("target/release")
                    .join(HOST_EXE)
            })
    }
    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_idle_canvas_refresh() -> io::Result<()> {
        canvas_refresh(false)
    }

    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_fast_png_refresh() -> io::Result<()> {
        canvas_refresh(true)
    }

    #[test]
    fn async_refresh_header_has_a_distinct_empty_pending_reply() {
        let mut header = *b"RBA1\0\0\0\0\0\0\0\0\x09\0\0\0";
        let pending = read_frame(&mut header.as_slice(), PNG).unwrap();
        assert!(pending.capture_pending && pending.edit_ready);
        let mut legacy = header;
        legacy[..4].copy_from_slice(b"RBW7");
        legacy[12] = 0;
        assert!(read_frame(&mut legacy.as_slice(), PNG).is_err());
        for (index, value) in [(4, 1), (8, 1), (12, 10), (12, 12), (12, 16)] {
            let mut invalid = header;
            invalid[index] = value;
            assert!(read_frame(&mut invalid.as_slice(), PNG).is_err());
        }
        header[12] = 0;
        assert!(
            !read_frame(&mut header.as_slice(), PNG)
                .unwrap()
                .capture_pending
        );
    }

    fn poll_until_ready(e: &mut Engine) -> io::Result<Frame> {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let frame = e.request(super::super::POLL_REFRESH)?;
            if !frame.capture_pending {
                return Ok(frame);
            }
            assert!(Instant::now() < end, "asynchronous refresh did not finish");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn refresh_frame(e: &mut Engine, cmd: &str) -> io::Result<Frame> {
        let reply = e.request(cmd)?;
        if reply.capture_pending {
            poll_until_ready(e)
        } else {
            Ok(reply)
        }
    }

    fn refresh_until(e: &mut Engine, url: &str) -> io::Result<Frame> {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let f = refresh_frame(e, super::super::REFRESH)?;
            assert!(!f.notice, "{}", f.status);
            if f.status == url && !f.image.is_empty() {
                return Ok(f);
            }
            assert!(Instant::now() < end, "no new pixels at {url}");
            thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_async_png_input_and_invalidation() -> io::Result<()> {
        for fast in [false, true] {
            let mut e = Engine::start_at(&host_exe(), (800, 500), Capture::AsyncPng { fast })?;
            let url = "https://rex-browser.invalid/async-input.html";
            fs::write(
                e._dir.0.join("home/async-input.html"),
                r#"<!doctype html><style>
                html {height:400vh;background:linear-gradient(white,#125)}
                form {position:fixed;inset:0 0 auto} input {caret-color:transparent;width:50%}
                </style><form action="reader.html"><input name="note"><button>Submit</button></form>"#,
            )?;
            let initial = e.request(&format!("open {url}"))?;
            assert_eq!(initial.size, Some((800, 500)));
            let focus = e.request("defer-nav click-edit 120 10")?;
            assert!(focus.edit_ready && !focus.notice && focus.image.is_empty());
            assert!(e.request("refresh-scroll")?.capture_pending);
            // Submit inputs without pulling the pending image. Only a poll may
            // return that image, regardless of when WebView2 finished it.
            for cmd in [
                "form-text alpha",
                "defer-scroll wheel 600 250 120",
                "form-text bravo",
            ] {
                let f = e.request(cmd)?;
                assert!(f.edit_ready && !f.notice && !f.capture_pending && f.image.is_empty());
            }
            let mut snapshot = poll_until_ready(&mut e)?;
            let end = Instant::now() + Duration::from_secs(5);
            loop {
                assert!(!snapshot.notice && snapshot.edit_ready && snapshot.patch.is_none());
                if let Some(size) = snapshot.size {
                    assert_eq!(size, (800, 500));
                    break;
                }
                assert!(
                    Instant::now() < end,
                    "input did not produce a follow-up image"
                );
                assert!(e.request("refresh-scroll")?.capture_pending);
                snapshot = poll_until_ready(&mut e)?;
            }
            assert!(e.request("refresh-scroll")?.capture_pending);
            let submit = e.request("form-key 13 1 0")?;
            assert!(!submit.notice && submit.image.is_empty());
            let discarded = poll_until_ready(&mut e)?;
            assert!(!discarded.notice && discarded.image.is_empty());
            let page = refresh_until(
                &mut e,
                "https://rex-browser.invalid/reader.html?note=alphabravo",
            )?;
            assert!(!page.edit_ready);
            assert_eq!(page.size, Some((800, 500)));
            assert!(e.request("refresh-scroll")?.capture_pending);
            let resized = e.request("resize 640x384")?;
            assert_eq!(resized.size, Some((640, 384)));
            assert!(poll_until_ready(&mut e)?.image.is_empty());
        }
        Ok(())
    }

    fn canvas_refresh(fast: bool) -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (320, 200), Capture::AsyncPng { fast })?;
        let home = e._dir.0.join("home");
        // Gate the one canvas paint until *after* we have the first PNG. No DOM
        // mutation, navigation, input command or manual "paint" makes it visible.
        fs::write(home.join("signal.txt"), "wait")?;
        fs::write(
            home.join("canvas.html"),
            r#"<!doctype html><canvas></canvas><script>
            async function check() {
                if (await (await fetch('signal.txt',{cache:'no-store'})).text() === 'go') {
                    const c=document.querySelector('canvas').getContext('2d');
                    c.fillStyle='red'; c.fillRect(0,0,200,100);
                } else setTimeout(check,100);
            } check();</script>"#,
        )?;
        let initial = e.request("open https://rex-browser.invalid/canvas.html")?;
        assert_eq!(initial.size, Some((320, 200)));
        let base = if fast {
            // An explicit redraw and a fast refresh can encode the same pixels
            // to different PNG bytes. Establish the auto-refresh baseline
            // before releasing the canvas so a codec switch can't pass this test.
            let f = refresh_frame(&mut e, super::super::REFRESH_SCROLL)?;
            assert!(!f.notice && f.patch.is_none());
            let idle = refresh_frame(&mut e, super::super::REFRESH_SCROLL)?;
            assert!(!idle.notice && idle.image.is_empty());
            if f.image.is_empty() {
                initial.image
            } else {
                assert_eq!(f.size, Some((320, 200)));
                f.image
            }
        } else {
            let idle = refresh_frame(&mut e, "refresh")?;
            assert!(!idle.notice && idle.image.is_empty());
            initial.image
        };
        fs::write(home.join("signal.txt"), "go")?;
        let end = Instant::now() + Duration::from_secs(8);
        loop {
            thread::sleep(Duration::from_millis(200));
            let f = refresh_frame(&mut e, "refresh")?;
            assert!(!f.notice, "{}", f.status);
            if !f.image.is_empty() {
                assert_eq!(f.size, Some((320, 200)));
                assert!(f.patch.is_none(), "full PNG mode cannot send a patch");
                assert_ne!(base, f.image);
                break;
            }
            assert!(Instant::now() < end, "no autonomous canvas update");
        }
        // Once the change was sent, subsequent checks don't retransmit the page.
        thread::sleep(Duration::from_millis(300));
        let settled = refresh_frame(&mut e, "refresh")?;
        assert!(!settled.notice && settled.image.is_empty());
        Ok(())
    }
    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_click_hit_test() -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (800, 500), PNG)?;
        let url = "https://rex-browser.invalid/click.html";
        fs::write(
            e._dir.0.join("home/click.html"),
            r#"<!doctype html>
        <style>*{margin:0}a{display:block;width:50vw;height:50vh}span{display:block;height:100%}</style>
        <a href="reader.html?wrong"><span>First</span></a>
        <a href="reader.html" onclick="this.search=event.isTrusted?'hit':'untrusted'"><span>Second</span></a>"#,
        )?;
        e.request(&format!("open {url}"))?;
        assert_eq!(e.request("click 720 375")?.status, url); // blank, not a link
        let hit = e.request("click 200 375")?;
        assert_eq!(hit.status, "https://rex-browser.invalid/reader.html?hit");
        assert_eq!(hit.size, Some((800, 500)));
        assert_eq!(e.request("back")?.status, url);
        assert!(e.request("click 800 0")?.notice);
        Ok(())
    }
    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_click_edit() -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (800, 500), PNG)?;
        fs::write(
            e._dir.0.join("home/click-edit.html"),
            r#"<!doctype html>
        <style>*{box-sizing:border-box} form>*{position:absolute;left:10%;width:60%;height:12%}</style>
        <form action="reader.html">
          <input name="note" style="top:5%">
          <input style="top:24%" readonly value="Read only">
          <input style="top:43%" type="password">
          <button style="top:62%">Send</button>
        </form>
        <button type="button" style="position:absolute;left:75%;top:30%;width:20%;height:12%" onmousedown="event.preventDefault()">Keep focus</button>
        <a href="focused.html" style="position:absolute;top:83%;left:10%;width:60%;height:10%">Other page</a>"#,
        )?;
        fs::write(
            e._dir.0.join("home/focused.html"),
            r#"<!doctype html><input autofocus>"#,
        )?;
        let url = "https://rex-browser.invalid/click-edit.html";
        let initial = e.request(&format!("open {url}"))?;
        for cmd in [
            "click-focus 720 375", // blank
            "click-focus 200 145", // readonly
            "click-focus 200 240", // password
            "click 200 50",        // Vim click focuses only
        ] {
            let f = e.request(cmd)?;
            assert_eq!(f.status, url, "{cmd}");
            assert!(!f.edit_ready && !f.notice, "{cmd}");
            assert_eq!(f.size, Some((800, 500)), "{cmd} needs a regular redraw");
        }
        let focused = e.request("click-focus 200 50")?;
        assert!(focused.edit_ready && !focused.notice);
        assert!(
            focused.image.is_empty(),
            "focus should not wait for a snapshot"
        );
        for cmd in [
            "form-text KGP qX",
            "form-key 8 1 0", // Backspace removes X
            "form-text 78",
            "form-key 37 1 0", // Left moves the caret before 8
            "form-key 46 1 0", // Delete removes 8
        ] {
            let f = e.request(cmd)?;
            assert!(f.edit_ready && !f.notice, "{cmd}");
            assert!(f.image.is_empty(), "edits don't capture on every key");
        }
        let updated = refresh_frame(&mut e, "refresh")?;
        assert!(updated.edit_ready && !updated.notice);
        assert_eq!(updated.size, Some((800, 500)));
        assert_ne!(updated.image, initial.image);
        let kept = e.request("click-focus 650 170")?;
        assert!(kept.edit_ready && !kept.notice);
        assert_eq!(
            kept.size,
            Some((800, 500)),
            "a button keeping the field focused is not a fast focus click"
        );
        let f = e.request("form-key 13 1 0")?; // Native Enter submits the single-line form.
        assert!(!f.notice && f.image.is_empty());
        assert!(
            !refresh_until(
                &mut e,
                "https://rex-browser.invalid/reader.html?note=KGP+q7"
            )?
            .edit_ready
        );

        assert_eq!(e.request("back")?.status, url);
        let f = e.request("click-focus 200 435")?;
        assert_eq!(f.status, "https://rex-browser.invalid/focused.html");
        assert!(!f.edit_ready && !f.notice);
        assert_eq!(f.size, Some((800, 500)));
        // The destination's field is editable, but only on explicit request here.
        assert!(e.request("begin-text")?.edit_ready);

        assert_eq!(e.request(&format!("open {url}"))?.status, url);
        assert!(e.request("tab-edit")?.edit_ready);
        assert!(!e.request("form-key 9 1 0")?.edit_ready); // Moves to the read-only field.
        assert!(e.request("shift-tab-edit")?.edit_ready);
        assert!(e.request("form-text kept")?.edit_ready);
        assert!(!e.request("end-text")?.edit_ready); // Escape blurs without undoing edits.
        assert!(e.request("begin-text")?.notice); // The field really lost focus.
        assert!(e.request("form-text ignored")?.notice);
        assert_eq!(
            e.request("click-edit 200 330")?.status,
            "https://rex-browser.invalid/reader.html?note=kept"
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_deferred_focus_expires_on_late_navigation() -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (800, 500), PNG)?;
        let home = e._dir.0.join("home");
        let signal = home.join("focus-signal.txt");
        fs::write(&signal, "wait")?;
        fs::write(
            home.join("focus-late.html"),
            r#"<!doctype html><input style="position:absolute;top:5%;left:10%;width:60%;background:white" onclick="check()">
        <style>input:focus{outline:10px solid red}</style>
        <script>async function check(){
            if(await (await fetch('focus-signal.txt',{cache:'no-store'})).text()==='go')location.href='focus-next.html';
            else setTimeout(check,25);
        }</script>"#,
        )?;
        fs::write(
            home.join("focus-next.html"),
            r#"<!doctype html><body style="background:#4488bb"><form action="reader.html">
            <input autofocus name="note" value="kept"><button style="position:absolute;top:50%;left:10%;width:60%">Send</button></form>"#,
        )?;
        let initial = e.request("open https://rex-browser.invalid/focus-late.html")?;
        let f = e.request("defer-nav click-edit 200 30")?;
        assert!(f.edit_ready && !f.notice && f.image.is_empty());
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let snapshot = refresh_frame(&mut e, "refresh")?;
            assert!(snapshot.edit_ready && !snapshot.notice);
            if !snapshot.image.is_empty() && snapshot.image != initial.image {
                assert_eq!(snapshot.size, Some((800, 500)));
                break; // A click alone schedules an image, even with no typed character.
            }
            assert!(Instant::now() < deadline, "focused page wasn't captured");
            thread::sleep(Duration::from_millis(25));
        }

        // Release the navigation only after the host has already confirmed focus.
        fs::write(signal, "go")?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let f = refresh_frame(&mut e, "refresh")?;
            assert!(!f.notice, "{}", f.status);
            if f.status == "https://rex-browser.invalid/focus-next.html" && !f.image.is_empty() {
                assert!(
                    !f.edit_ready,
                    "destination autofocus must not inherit edit mode"
                );
                break;
            }
            assert!(Instant::now() < deadline, "late navigation didn't redraw");
            thread::sleep(Duration::from_millis(25));
        }
        let stale = e.request("form-text not forwarded")?;
        assert!(stale.notice && !stale.edit_ready && stale.image.is_empty());
        let submitted = e.request("defer-nav click-edit 200 260")?;
        assert!(!submitted.notice && submitted.image.is_empty());
        assert!(
            !refresh_until(&mut e, "https://rex-browser.invalid/reader.html?note=kept")?.edit_ready
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_deferred_same_document_navigation() -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (800, 500), PNG)?;
        let home = e._dir.0.join("home");
        let url = "https://rex-browser.invalid/soft.html";
        fs::write(home.join("ready.txt"), "wait")?;
        fs::write(
            home.join("soft.html"),
            r###"<!doctype html><style>
        body{height:300vh;background:linear-gradient(#a20,#42c)}
        a{position:fixed;top:0;width:45%;height:60px}a+a{left:50%}
        #anchor{margin-top:150vh;color:white}
        </style><a href="#anchor">Anchor</a><a href="soft-next.html" onclick="event.preventDefault();check()">Soft</a>
        <div style="height:1px"></div><h1 id="anchor">Anchor</h1><script>
        const render=()=>document.body.style.background=location.pathname.endsWith('soft-next.html')?'green':'';
        window.onpopstate=render;
        async function check(){
          if(await (await fetch('ready.txt',{cache:'no-store'})).text()==='go'){
            history.pushState(null,'','soft-next.html');render();
          }else setTimeout(check,25);
        }</script>"###,
        )?;
        let initial = e.request(&format!("open {url}"))?;
        assert!(e.request("defer-nav back")?.notice);
        let anchor = format!("{url}#anchor");
        assert!(e.request("refresh-scroll")?.capture_pending);
        let click = e.request("defer-nav click-edit 120 30")?;
        assert!(!click.notice && !click.edit_ready && click.image.is_empty());
        assert!(poll_until_ready(&mut e)?.image.is_empty());
        let jumped = refresh_until(&mut e, &anchor)?;
        assert_ne!(jumped.image, initial.image);
        let click = e.request("defer-nav click 600 30")?;
        assert!(!click.notice && click.image.is_empty());
        // The target doesn't exist as a separate file. Only the delayed script can display it.
        fs::write(home.join("ready.txt"), "go")?;
        let soft = "https://rex-browser.invalid/soft-next.html";
        let updated = refresh_until(&mut e, soft)?;
        assert_ne!(updated.image, jumped.image);
        for (cmd, url) in [
            ("defer-nav back", anchor.as_str()),
            ("defer-nav forward", soft),
        ] {
            let reply = e.request(cmd)?;
            assert!(!reply.notice && reply.image.is_empty());
            assert_eq!(refresh_until(&mut e, url)?.size, Some((800, 500)));
        }

        let path = home.join("address.html");
        let address = "https://rex-browser.invalid/address.html";
        fs::write(&path, "<!doctype html><body style='background:gold'>")?;
        let opened = e.request(&format!("defer-nav open {address}"))?;
        assert!(!opened.notice && opened.image.is_empty());
        let gold = refresh_until(&mut e, address)?;
        fs::write(
            &path,
            r##"<!doctype html><body style="background:purple;height:300vh"><a href="#section">Jump</a><h1 id="section" style="margin-top:150vh">Destination</h1>"##,
        )?;
        let reloaded = e.request("defer-nav reload")?;
        assert!(!reloaded.notice && reloaded.image.is_empty());
        assert_ne!(refresh_until(&mut e, address)?.image, gold.image);
        e.request("next")?;
        let follow = e.request("defer-nav follow")?;
        assert!(!follow.notice && follow.image.is_empty());
        assert_eq!(
            refresh_until(&mut e, &format!("{address}#section"))?.size,
            Some((800, 500))
        );
        Ok(())
    }

    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_deferred_navigation_paints_before_load_completes() -> io::Result<()> {
        use std::{io::BufRead, net::TcpListener};

        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let url = format!("http://{}/", listener.local_addr()?);
        let mut e = Engine::start_at(&host_exe(), (800, 500), PNG)?;
        fs::write(
            e._dir.0.join("home/slow-link.html"),
            format!("<!doctype html><a style='display:block;height:60px' href='{url}'>Open</a>"),
        )?;
        let initial = e.request("open https://rex-browser.invalid/slow-link.html")?;
        let server = thread::spawn(move || -> io::Result<_> {
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                assert!(Instant::now() < deadline, "no request for the slow image");
                let (mut socket, _) = match listener.accept() {
                    Ok(conn) => conn,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                socket.set_nonblocking(false)?;
                socket.set_read_timeout(Some(Duration::from_secs(2)))?;
                socket.set_write_timeout(Some(Duration::from_secs(2)))?;
                let mut reader = io::BufReader::new(&socket);
                let mut req = String::new();
                if !matches!(reader.read_line(&mut req), Ok(n) if n != 0) {
                    continue; // Chromium may open and abandon a speculative connection.
                }
                let mut header = String::new();
                loop {
                    header.clear();
                    if reader.read_line(&mut header)? == 0 || header == "\r\n" {
                        break;
                    }
                }
                if req.starts_with("GET /slow.svg ") {
                    return Ok(socket);
                }
                let body = "<!doctype html><link rel=icon href='data:,'><body style='background:green'><h1>Destination</h1><img src='/slow.svg'>";
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )?;
            }
        });
        let click = e.request("defer-nav click 120 30")?;
        assert!(!click.notice && click.image.is_empty());
        let mut slow_image = server.join().expect("test HTTP server")?;
        let frame = refresh_until(&mut e, &url)?;
        assert_ne!(frame.image, initial.image);
        // The load is still waiting on the open response at this point.
        slow_image.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")?;
        Ok(())
    }

    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_wheel_hit_test() -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (800, 500), PNG)?;
        fs::write(
            e._dir.0.join("home/wheel.html"),
            r#"<!doctype html>
        <style>body{height:300vh;background:linear-gradient(#fff,#009)}section{position:fixed;inset:0 auto auto 0;width:50vw;height:70vh;overflow:auto}article{height:240vh;background:linear-gradient(#fff,#900)}a{position:fixed;right:0;top:0}</style>
        <section><article></article></section><a href="reader.html">Check</a><script>
        const box=document.querySelector('section'),link=document.querySelector('a');
        const report=()=>{link.href='reader.html?inner='+Number(box.scrollTop>0)+'&outer='+Number(scrollY>0)};
        box.onscroll=window.onscroll=report;report()</script>"#,
        )?;
        for deferred in [false, true] {
            for (commands, expected) in [
                (&["wheel 40 40 120"][..], "inner=1&outer=0"),
                (&["wheel 700 100 120"], "inner=0&outer=1"),
                (&["wheel 40 40 120", "wheel 40 40 -384"], "inner=0&outer=0"),
                (&["down"], "inner=0&outer=1"),
            ] {
                let initial = e.request("open https://rex-browser.invalid/wheel.html")?;
                for cmd in commands {
                    if deferred {
                        let reply = e.request(&format!("defer-scroll {cmd}"))?;
                        assert!(reply.image.is_empty() && !reply.notice);
                    } else {
                        assert_eq!(e.request(cmd)?.size, Some((800, 500)));
                    }
                }
                if deferred {
                    let moved = expected != "inner=0&outer=0";
                    let deadline = Instant::now() + Duration::from_secs(3);
                    loop {
                        let f = refresh_frame(&mut e, super::super::REFRESH_SCROLL)?;
                        assert!(!f.notice, "{}", f.status);
                        if !moved {
                            break; // The page may already have returned to its initial pixels.
                        }
                        if !f.image.is_empty() && f.image != initial.image {
                            assert_eq!(f.size, Some((800, 500)));
                            break;
                        }
                        assert!(
                            Instant::now() < deadline,
                            "deferred scroll did not produce new pixels"
                        );
                        thread::sleep(Duration::from_millis(25));
                    }
                }
                e.request("next")?;
                assert_eq!(
                    e.request("follow")?.status,
                    format!("https://rex-browser.invalid/reader.html?{expected}")
                );
            }
        }
        Ok(())
    }
    fn file_url(path: &Path) -> String {
        let mut url = String::from("file:///");
        for (i, b) in path.to_str().unwrap().bytes().enumerate() {
            match b {
                b'\\' => url.push('/'),
                b':' if i == 1 => url.push(':'),
                b if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) => url.push(b as char),
                b => url.push_str(&format!("%{b:02X}")),
            }
        }
        url
    }

    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_local_file_navigation() -> io::Result<()> {
        const WEB: &str = "https://rex-browser.invalid/file-links.html";
        for capture in [PNG, Capture::Rgb] {
            let mut e = Engine::start_at(&host_exe(), (800, 500), capture)?;
            let doc = e._dir.0.join("local docs/api");
            fs::create_dir_all(&doc)?;
            let index = doc.join("資料 #1.html");
            let local = format!("{}?view=api", file_url(&index));
            let other = file_url(&doc.join("other.html"));
            fs::write(
                index,
                r#"<!doctype html><link rel="stylesheet" href="../theme.css"><body>
                <a href="other.html">API</a><script src="../theme.js"></script>"#,
            )?;
            fs::write(
                doc.join("other.html"),
                "<!doctype html><body style='background:gold'><h1>API</h1>",
            )?;
            fs::write(
                doc.join("../theme.css"),
                "body.ready{background:rgb(10,80,180);margin:0}a{display:block;width:200px;height:80px}",
            )?;
            fs::write(doc.join("../theme.js"), "document.body.className='ready'")?;
            fs::write(
                e._dir.0.join("home/file-links.html"),
                format!(
                    "<!doctype html><style>a,button{{display:block;width:200px;height:80px}}</style>\
                    <a href='{local}'>File</a><button onclick='history.back()'>Back</button>\
                    <iframe src='{other}'></iframe>"
                ),
            )?;

            let first = e.request(&format!("open {local}"))?;
            assert!(!first.notice && first.status == local, "{}", first.status);
            assert_eq!(first.size, Some((800, 500)));
            if capture == Capture::Rgb {
                assert_eq!(&first.image[..3], &[10, 80, 180]); // Both parent CSS and JS loaded.
            }
            e.request("next")?;
            assert_eq!(e.request("follow")?.status, other);
            assert_eq!(e.request("back")?.status, local);
            assert_eq!(e.request("click 100 30")?.status, other);
            let web = e.request(&format!("open {WEB}"))?;
            assert_eq!(web.status, WEB);
            if capture == Capture::Rgb {
                // The local page has a gold background, which must not render in the iframe.
                let offset = (800 * 200 + 50) * 3;
                assert_ne!(&web.image[offset..offset + 3], &[255, 215, 0]);
            }
            assert_eq!(e.request("next")?.status, "No selectable links");
            e.request("tab")?;
            let refused = e.request("follow")?;
            assert!(refused.notice && refused.status.contains("blocked"));
            e.request("click 100 30")?;
            assert_eq!(e.request("paint")?.status, WEB);
            e.request("click 100 120")?; // A web document cannot traverse back to a file itself.
            assert_eq!(e.request("paint")?.status, WEB);

            if capture == PNG {
                let reply = e.request("defer-nav back")?;
                assert!(!reply.notice && reply.image.is_empty(), "{}", reply.status);
                refresh_until(&mut e, &other)?;
                e.request("defer-nav forward")?;
                refresh_until(&mut e, WEB)?;
                let reply = e.request(&format!("defer-nav open {local}"))?;
                assert!(!reply.notice && reply.image.is_empty(), "{}", reply.status);
                refresh_until(&mut e, &local)?;
            } else {
                assert_eq!(e.request("back")?.status, other);
                assert_eq!(e.request("forward")?.status, WEB);
                assert_eq!(e.request(&format!("open {local}"))?.status, local);
            }
            assert_eq!(e.request("reload")?.status, local);
            assert_eq!(e.request("back")?.status, WEB);
            assert_eq!(e.request("forward")?.status, local);

            let missing = e.request(&format!("open {}", file_url(&doc.join("missing.html"))))?;
            assert!(missing.notice && missing.status.contains("not found"));
            for invalid in [
                "file://server.invalid/share/doc.html",
                "file:////server.invalid/share/doc.html",
                "file:///C:/doc%2findex.html",
                "file:///C:/doc%5cindex.html",
                "file:///C:/doc%3aindex.html",
                "file:///C:/doc%00index.html",
                "file:///C:/doc%ZZindex.html",
            ] {
                let denied = e.request(&format!("open {invalid}"))?;
                assert!(denied.notice && denied.image.is_empty(), "{invalid}");
            }
            assert_eq!(e.request("paint")?.status, local);
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_blocks_web_redirect_to_file() -> io::Result<()> {
        use std::net::{Ipv4Addr, TcpListener};

        let mut e = Engine::start_at(&host_exe(), (320, 240), PNG)?;
        let index = e._dir.0.join("index.html");
        fs::write(&index, "<!doctype html><h1>Local file</h1>")?;
        let local = file_url(&index);
        let destination = format!("{local}#redirected");
        assert_eq!(e.request(&format!("open {local}"))?.status, local);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let server = thread::spawn(move || -> io::Result<()> {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "no HTTP navigation request");
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(err) => return Err(err),
                }
            };
            socket.set_nonblocking(false)?;
            socket.set_write_timeout(Some(Duration::from_secs(2)))?;
            write!(
                socket,
                "HTTP/1.1 302 Found\r\nLocation: {destination}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )
        });
        let result = e.request(&format!("open http://{address}/"));
        server.join().expect("test HTTP server")?;
        assert!(result?.notice);
        assert_ne!(e.request("paint")?.status, format!("{local}#redirected"));
        Ok(())
    }

    #[test]
    fn session_envelope_is_bounded_and_keeps_source_separate_from_notices() {
        let source = "https://example.org/long";
        let envelope = |id: u32, len: u32| {
            [
                b"TTB2".as_slice(),
                &id.to_le_bytes(),
                &len.to_le_bytes(),
                &42u32.to_le_bytes(),
            ]
            .concat()
        };
        for header in [envelope(0, 4), envelope(1, 4097), vec![0; 16]] {
            assert!(read_reply(&mut header.as_slice(), PNG).is_err());
        }
        let mut bytes = envelope(7, source.len() as u32);
        bytes.extend(source.bytes());
        bytes.extend(packet(b"RBA1", 2, b"No history", b""));
        let (tab, url, f) = read_reply(&mut bytes.as_slice(), PNG).unwrap();
        assert_eq!(
            (tab, url.as_str(), f.status.as_str()),
            (7, source, "No history")
        );
        assert!(f.image.is_empty() && f.notice);
        assert_eq!(f.chrome_revision, 42);
    }

    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_tab_lifecycle() -> io::Result<()> {
        for capture in [PNG, Capture::Damage, Capture::Rgb] {
            let size = (800, 500);
            let mut e = Engine::start_at(&host_exe(), size, capture)?;
            let path = e._dir.0.clone();
            let home = super::super::HOME;
            let reader = "https://rex-browser.invalid/reader.html";
            e.request(&format!("open {reader}"))?;
            e.request(&format!("open {home}"))?;
            e.request("next")?;
            assert!(e.request("tab-edit")?.edit_ready);
            assert!(e.request("form-text retained")?.edit_ready);
            e.request("end-text")?;
            let scrolled = e.request("down")?;
            let idle = e.request("toolbar 800x40 80 r:3,a:77,n:80 -1 0 ")?;
            assert_eq!(idle.size, Some((800, 40)));
            let edit = e.request("toolbar 800x40 80 r:3,a:77,n:80 0 1 https://example.org/")?;
            assert_eq!(edit.size, idle.size);
            assert_ne!(edit.image, idle.image);
            if capture == Capture::Rgb {
                let background = &idle.image[..3];
                assert_eq!(background, &[250; 3]);
                // No fill/border around the resting URL; padding above and below
                // the icon/text stays on the same flat background.
                for y in [1, 34] {
                    assert!(
                        idle.image[y * 2400..(y + 1) * 2400]
                            .as_chunks::<3>()
                            .0
                            .iter()
                            .all(|p| p == background)
                    );
                }
                for (x0, x1) in [(0, 30), (200, 600), (770, 800)] {
                    assert!((8..28).any(|y| {
                        (x0..x1).any(|x| &idle.image[y * 2400 + x * 3..][..3] != background)
                    }));
                }
            }
            if capture == PNG {
                assert!(e.request("refresh-scroll")?.capture_pending);
            }
            let b = e.request("tabs new 2 800x480")?;
            assert!(!b.notice && b.patch.is_none());
            assert_eq!(b.size, Some((800, 480)));
            assert_eq!((e.tab, e.source.as_str()), (2, home));
            assert!(e.request("back")?.notice); // B does not inherit A's history
            let long = format!("{reader}?{}", "a".repeat(1300));
            e.request(&format!("open {long}"))?;
            e.request("reload")?;
            assert_eq!(e.source, long); // Not the 1024-char legacy status field.
            let failed = e.request("tabs new 1 800x480")?;
            assert!(failed.notice && failed.image.is_empty() && e.tab == 2 && e.source == long);
            if capture == PNG {
                assert!(e.request("refresh-scroll")?.capture_pending);
            }
            let a = e.request("tabs switch 1 800x500")?;
            assert_eq!((e.tab, e.source.as_str()), (1, home));
            assert!(!a.edit_ready && a.patch.is_none());
            assert_eq!(a.size, Some(size));
            assert!(
                a.image == scrolled.image,
                "scroll position or document changed in background"
            );
            if capture == PNG {
                assert!(e.request("poll-refresh")?.image.is_empty());
            }
            // Submit A's original unsaved form value after switching away and back.
            e.request("next")?;
            assert!(e.request("tab-edit")?.edit_ready);
            e.request("form-key 9 1 0")?;
            e.request("follow")?;
            assert_eq!(e.source, format!("{reader}?note=retained"));
            e.request("back")?;
            e.request("back")?;
            assert_eq!(e.source, reader);
            if capture == PNG {
                assert!(e.request("refresh-scroll")?.capture_pending);
            }
            let b = e.request("tabs close 2 640x400")?;
            assert!(b.patch.is_none() && !b.notice);
            assert_eq!((e.tab, b.size), (2, Some((640, 400))));
            assert_eq!(e.source, long);
            assert!(e.request("tabs switch 1 640x400")?.notice); // Closed ID is gone.
            drop(e);
            assert!(!path.exists(), "tab controllers must release the profile");
        }
        Ok(())
    }

    // Build-Browser.ps1 creates the optional helper; cargo test alone need not have an SDK.
    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_navigation() -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (800, 500), PNG)?;
        let path = e._dir.0.clone();
        let home = e.request(&format!("open {}", super::super::HOME))?;
        assert_eq!(home.size, Some((800, 500)));
        assert_eq!(home.status, super::super::HOME);
        assert!(!home.notice); // Current URL is metadata, not a displayable status line.
        let scroll = e.request("down")?;
        assert_eq!(scroll.size, Some((800, 500)));
        assert_ne!(scroll.image, home.image);
        e.request("next")?;
        let reader = e.request("follow")?;
        assert_eq!(reader.status, "https://rex-browser.invalid/reader.html");
        assert_ne!(reader.image, home.image);
        assert_eq!(e.request("back")?.status, home.status);
        assert_eq!(e.request("forward")?.status, reader.status);
        let reloaded = e.request("reload")?;
        assert_eq!(reloaded.status, reader.status);
        assert_eq!(reloaded.size, Some((800, 500)));
        assert!(!reloaded.notice);
        assert_eq!(e.request("resize 640x360")?.size, Some((640, 360)));
        assert!(e.request("open file:///C:/")?.image.is_empty());
        assert_eq!(e.request("paint")?.status, reader.status);
        e.request(&format!("open {}", super::super::HOME))?;
        let denied = e.request("begin-text")?;
        assert!(!denied.edit_ready && denied.notice);
        e.request("next")?;
        e.request("tab")?;
        assert!(e.request("begin-text")?.edit_ready);
        assert_eq!(e.request("form-text jq Rex!")?.status, home.status);
        assert!(!e.request("form-key 9 1 0")?.edit_ready);
        assert_eq!(
            e.request("follow")?.status,
            "https://rex-browser.invalid/reader.html?note=jq+Rex%21"
        );
        assert!(e.request("form-text x")?.notice);
        drop(e);
        assert!(!path.exists());
        Ok(())
    }
    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_damage_refresh() -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (320, 200), Capture::Damage)?;
        let home = e._dir.0.join("home");
        let signal = home.join("damage-signal.txt");
        fs::write(&signal, "0")?;
        fs::write(
            home.join("damage.html"),
            r#"<!doctype html><style>body{margin:0}canvas{display:block}</style>
            <canvas width=320 height=200></canvas><script>
            const c=document.querySelector('canvas').getContext('2d');
            async function check(){
                const n=await (await fetch('damage-signal.txt',{cache:'no-store'})).text();
                c.fillStyle=n==='1'?'#123456':n==='2'?'#045680':n==='3'?'#ab3401':'#ffffff';
                if(n==='2')c.fillRect(0,0,320,200);
                else c.fillRect(10,20,6,5);
                setTimeout(check,80);
            }check()</script>"#,
        )?;
        let opened = e.request("open https://rex-browser.invalid/damage.html")?;
        assert_eq!(opened.size, Some((320, 200)));
        assert!(opened.patch.is_none());
        let change = |e: &mut Engine, step| -> io::Result<Frame> {
            fs::write(&signal, step)?;
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                thread::sleep(Duration::from_millis(200));
                let frame = e.request("refresh")?;
                assert!(!frame.notice, "{}", frame.status);
                if !frame.image.is_empty() {
                    return Ok(frame);
                }
                assert!(Instant::now() < deadline, "no canvas update");
            }
        };
        for (step, rgba) in [
            ("1", [0x12, 0x34, 0x56, 0xff]),
            ("3", [0xab, 0x34, 0x01, 0xff]),
        ] {
            if step == "3" {
                let full = change(&mut e, "2")?;
                assert_eq!(full.size, Some((320, 200)));
                assert_eq!(png_size(&full.image), full.size);
                assert!(full.patch.is_none());
            }
            let f = change(&mut e, step)?;
            assert_eq!(f.size, Some((320, 200)));
            assert_eq!(
                f.patch,
                Some(Patch {
                    origin: (10, 20),
                    size: (6, 5)
                })
            );
            assert_eq!(f.image, rgba.repeat(30));
        }
        assert!(e.request("refresh")?.image.is_empty());
        let resized = e.request("resize 319x201")?;
        assert_eq!(resized.size, Some((319, 201)));
        assert!(resized.patch.is_none());
        let f = change(&mut e, "1")?;
        assert_eq!(f.size, resized.size);
        assert_eq!(
            f.patch,
            Some(Patch {
                origin: (10, 20),
                size: (6, 5)
            })
        );
        assert_eq!(f.image, [0x12, 0x34, 0x56, 0xff].repeat(30));
        Ok(())
    }

    #[test]
    fn bounded_patch_frames() {
        let make = |metadata: [u32; 6], bytes: &[u8]| {
            let mut b = b"RBW9".to_vec();
            b.extend(0_u32.to_le_bytes());
            b.extend(((24 + bytes.len()) as u32).to_le_bytes());
            b.extend(4_u32.to_le_bytes());
            b.extend(metadata.into_iter().flat_map(u32::to_le_bytes));
            b.extend(bytes);
            b
        };
        let payload = [0x12, 0x34, 0x56, 0xff];
        let packet = make([800, 500, 799, 499, 1, 1], &payload);
        let f = read_frame(&mut packet.as_slice(), Capture::Damage).unwrap();
        assert_eq!(f.size, Some((800, 500)));
        assert_eq!(
            f.patch,
            Some(Patch {
                origin: (799, 499),
                size: (1, 1)
            })
        );
        assert_eq!(f.image, payload);
        assert!(read_frame(&mut packet.as_slice(), PNG).is_err());
        let mut all_flags = packet;
        all_flags[12] = 7;
        let f = read_frame(&mut all_flags.as_slice(), Capture::Damage).unwrap();
        assert!(f.edit_ready && f.notice && f.patch.is_some());
        for bad in [
            make([800, 500, 799, 499, 0, 1], &payload),
            make([800, 500, 800, 499, 1, 1], &payload),
            make([800, 500, u32::MAX, 0, 1, 1], &payload),
            make([800, 500, 799, 499, 1, 1], &payload[..3]),
            make([4096, 4096, 0, 0, 1, 1], &payload),
        ] {
            assert!(read_frame(&mut bad.as_slice(), Capture::Damage).is_err());
        }
    }

    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_rgb_snapshot() -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (319, 200), Capture::Rgb)?;
        fs::write(
            e._dir.0.join("home/rgb.html"),
            "<!doctype html><style>body{background:#ff0000}div{height:100px;background:#0000ff}</style><div></div>",
        )?;
        let f = e.request("open https://rex-browser.invalid/rgb.html")?;
        assert_eq!(f.size, Some((319, 200)));
        // An odd width requires stripping bitmap stride padding; check both channels & rows.
        let pixel = |x: usize, y: usize| &f.image[(319 * y + x) * 3..][..3];
        assert_eq!(pixel(100, 50), &[0, 0, 255]);
        assert_eq!(pixel(100, 150), &[255, 0, 0]);
        assert_eq!(e.request("resize 320x180")?.size, Some((320, 180)));
        assert!(e.request("open file:///C:/")?.image.is_empty());
        Ok(())
    }

    fn packet(magic: &[u8; 4], flags: u32, status: &[u8], data: &[u8]) -> Vec<u8> {
        let mut out = magic.to_vec();
        out.extend((status.len() as u32).to_le_bytes());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(flags.to_le_bytes());
        out.extend(status);
        out.extend(data);
        out
    }

    #[test]
    fn incomplete_host_installations_are_rejected() -> io::Result<()> {
        let dir = Workspace::new()?;
        let exe = dir.0.join(HOST_EXE);
        let incomplete: &[&[&str]] = &[
            &[HOST_EXE],
            &[HOST_PATHS],
            &[HOST_EXE, CORE_DLL],
            &[HOST_EXE, LOADER_DLL],
            &[CORE_DLL, LOADER_DLL],
        ];
        for &files in incomplete {
            for file in files {
                fs::write(dir.0.join(file), b"test placeholder")?;
            }
            match Engine::start_at(&exe, (1, 1), PNG) {
                Err(e) => assert!(e.to_string().contains("Browser host or SDK DLLs missing")),
                Ok(_) => panic!("accepted an incomplete host installation: {files:?}"),
            }
            for file in files {
                fs::remove_file(dir.0.join(file))?;
            }
        }
        let path = dir.0.clone();
        drop(dir);
        if path.exists() {
            fs::remove_dir_all(path)?; // Clean up even when testing a no-op Drop.
            panic!("temporary profile was not removed");
        }
        Ok(())
    }

    #[test]
    fn browser_waits_for_installation_update() -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        let dir = Workspace::new()?;
        let exe = dir.0.join(HOST_EXE);
        fs::write(&exe, b"test placeholder")?;
        let lock = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(dir.0.join(crate::update::LOCK_FILE))?;
        match crate::update::open_browser_host(&exe) {
            Err(e) => assert!(e.to_string().contains("TTB is updating")),
            Ok(_) => panic!("opened the host during an update"),
        }
        drop(lock);
        crate::update::open_browser_host(&exe)?;
        Ok(())
    }

    #[test]
    fn header_rejections_do_not_read_a_body() {
        for (text_len, data_len, flags) in [
            (4097u32, 1u32, 0u32),
            (1, 40 * 1024 * 1024 + 1, 0),
            (1, 0, 8),
            (1, 25, 4),
        ] {
            let mut bytes = b"RBW8".to_vec();
            for word in [text_len, data_len, flags] {
                bytes.extend(word.to_le_bytes());
            }
            bytes.extend(b"unread");
            let mut cursor = io::Cursor::new(bytes);
            assert!(read_frame(&mut cursor, Capture::Rgb).is_err());
            assert_eq!(cursor.position(), 16);
        }

        // Read the status before any allocation for the body. A header at
        // the exact limit is legal, but this packet ends before its status.
        let mut header = b"RBA1".to_vec();
        for word in [4096u32, 41_943_040, 3] {
            header.extend(word.to_le_bytes());
        }
        assert_eq!(
            read_frame(&mut header.as_slice(), PNG)
                .err()
                .unwrap()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn rgb_and_patch_metadata_are_not_optional() {
        for (mode, data, capture, delta) in [
            (b"RBW8", 1..8, Capture::Rgb, 0),
            (b"RBW9", 0..25, Capture::Damage, 4),
        ] {
            for n in data {
                let bytes = packet(mode, delta, b"", &vec![0; n]);
                assert!(
                    read_frame(&mut bytes.as_slice(), capture).is_err(),
                    "{mode:?} {n}"
                );
            }
        }
        // A length shorter than the metadata must be rejected *before* a
        // read_exact(8) could enter the next packet.
        let mut undersized = packet(b"RBW8", 0, b"", &[0; 7]);
        undersized.extend(packet(b"RBW8", 0, b"next", b""));
        let mut cursor = io::Cursor::new(undersized);
        assert!(read_frame(&mut cursor, Capture::Rgb).is_err());
        assert_eq!(cursor.position(), 16);

        // Bottom-edge checks are independent of the right edge and include overflow.
        for y in [500, u32::MAX] {
            let mut data: Vec<_> = [800u32, 500, 799, y, 1, 1]
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect();
            data.extend([1, 2, 3, 4]);
            let bytes = packet(b"RBW9", 4, b"", &data);
            assert!(read_frame(&mut bytes.as_slice(), Capture::Damage).is_err());
        }
    }

    proptest::proptest! {
        #[test]
        fn rgb_frames_preserve_boundaries_under_fragmentation(
            w in 1..=12u32, h in 1..=11u32, rgb in proptest::array::uniform3(proptest::prelude::any::<u8>()),
            status in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..128),
            flags in 0..4u32, granularity in 1..24usize, cut_seed in proptest::prelude::any::<usize>(),
        ) {
            use proptest::{prop_assert, prop_assert_eq};
            struct Fragments<'a>(&'a [u8], usize);
            impl Read for Fragments<'_> {
                fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                    let n = buf.len().min(self.1);
                    self.0.read(&mut buf[..n])
                }
            }

            let pixels = rgb.repeat((w * h) as usize);
            let mut data = w.to_le_bytes().to_vec();
            data.extend(h.to_le_bytes());
            data.extend_from_slice(&pixels);
            let mut encoded = packet(b"RBW8", flags, &status, &data);
            let cut = cut_seed % encoded.len();
            prop_assert!(read_frame(&mut Fragments(&encoded[..cut], granularity), Capture::Rgb).is_err());

            encoded.extend(packet(b"RBW8", 2, b"second", b""));
            let mut fragmented = Fragments(&encoded, granularity);
            let frame = read_frame(&mut fragmented, Capture::Rgb)?;
            prop_assert_eq!(frame.size, Some((w,h)));
            prop_assert_eq!(frame.image, pixels);
            prop_assert_eq!(frame.status, String::from_utf8_lossy(&status).into_owned());
            prop_assert_eq!(frame.edit_ready, flags & 1 != 0);
            prop_assert_eq!(frame.notice, flags & 2 != 0);
            prop_assert!(frame.patch.is_none());
            let next = read_frame(&mut fragmented, Capture::Rgb)?;
            prop_assert_eq!(next.status, "second");
            prop_assert!(next.image.is_empty() && next.size.is_none() && fragmented.0.is_empty());
        }
    }

    #[test]
    fn bounded_frames() {
        let mut b = b"RBA1\x03\0\0\0\x02\0\0\0\0\0\0\0urlxy".as_slice();
        let f = read_frame(&mut b, PNG).unwrap();
        assert_eq!(f.status, "url");
        assert_eq!(f.image, b"xy");
        for b in [
            b"RBA1\0\0\0\0\xff\xff\xff\xff\0\0\0\0",
            b"RBW5\0\0\0\0\0\0\0\0\0\0\0\0",
        ] {
            assert!(read_frame(&mut b.as_slice(), PNG).is_err());
        }
        let rgb = b"RBW8\0\0\0\0\x0b\0\0\0\0\0\0\0\x01\0\0\0\x01\0\0\0\x12\x34\x56";
        let f = read_frame(&mut rgb.as_slice(), Capture::Rgb).unwrap();
        assert_eq!(f.size, Some((1, 1)));
        assert_eq!(f.image, [0x12, 0x34, 0x56]);
        let mut corrupt = *rgb;
        corrupt[16] = 2; // byte count doesn't match dimensions
        assert!(read_frame(&mut corrupt.as_slice(), Capture::Rgb).is_err());
        assert!(read_frame(&mut rgb.as_slice(), PNG).is_err());
        assert_eq!(
            png_size(include_bytes!("../../fixtures/tiles.png")),
            Some((8, 8))
        );
    }
}
