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

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const LIMIT: usize = 40 * 1024 * 1024;
pub(super) struct Frame {
    pub edit_ready: bool,
    pub status: String,
    pub notice: bool,
    pub png: Vec<u8>,
}
fn read_frame(r: &mut impl Read) -> io::Result<Frame> {
    let mut header = [0; 16];
    r.read_exact(&mut header)?;
    let text = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
    let n = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
    let flags = u32::from_le_bytes(header[12..16].try_into().unwrap());
    if &header[..4] != b"RBW3" {
        return Err(bad(
            "WebView2 host protocol mismatch; rebuild with scripts/Build-Browser.ps1",
        ));
    }
    if flags > 3 || text > 4096 || n > LIMIT {
        return Err(bad("invalid WebView2 frame header"));
    }
    let mut msg = vec![0; text];
    r.read_exact(&mut msg)?;
    let mut png = vec![0; n];
    r.read_exact(&mut png)?;
    Ok(Frame {
        edit_ready: flags & 1 != 0,
        notice: flags & 2 != 0,
        status: String::from_utf8_lossy(&msg).into_owned(),
        png,
    })
}
pub(super) fn png_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.get(..16)? != b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" {
        return None;
    }
    Some((
        u32::from_be_bytes(b.get(16..20)?.try_into().ok()?),
        u32::from_be_bytes(b.get(20..24)?.try_into().ok()?),
    ))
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
    rx: Receiver<io::Result<Frame>>,
    _dir: Workspace,
}
impl Engine {
    pub fn start(size: (u32, u32)) -> io::Result<Self> {
        Self::start_at(
            &env::current_exe()?.with_file_name("terminal-browser-host.exe"),
            size,
        )
    }
    fn start_at(exe: &Path, (w, h): (u32, u32)) -> io::Result<Self> {
        if !exe.is_file() || !exe.with_file_name("webview2.paths").is_file() {
            return Err(bad(
                "Browser host missing. Run scripts/Build-Browser.ps1 first.",
            ));
        }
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
        let mut child = cmd
            .creation_flags(CREATE_NO_WINDOW)
            .arg(&dir.0)
            .arg(w.to_string())
            .arg(h.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut pipe = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::sync_channel(1);
        let engine = Self {
            child,
            rx,
            _dir: dir,
        };
        thread::Builder::new()
            .name("WebView2 frame pipe".into())
            .spawn(move || {
                loop {
                    let result = read_frame(&mut pipe);
                    let stop = result.is_err();
                    if tx.send(result).is_err() || stop {
                        break;
                    }
                }
            })?;
        Ok(engine)
    }
    pub fn request(&mut self, cmd: &str) -> io::Result<Frame> {
        debug_assert!(cmd.len() < 4200 && !cmd.contains(['\r', '\n']));
        let input = self
            .child
            .stdin
            .as_mut()
            .ok_or_else(|| bad("closed WebView2 host"))?;
        writeln!(input, "{cmd}")?;
        input.flush()?;
        self.rx
            .recv_timeout(Duration::from_secs(25))
            .map_err(|_| bad("WebView2 response timeout or disconnection"))?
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
    fn host_exe() -> PathBuf {
        env::var_os("REX_BROWSER_TEST_HOST")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("target/release/terminal-browser-host.exe")
            })
    }
    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_idle_canvas_refresh() -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (320, 200))?;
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
        assert_eq!(png_size(&initial.png), Some((320, 200)));
        let idle = e.request("refresh")?;
        assert!(!idle.notice && idle.png.is_empty());
        fs::write(home.join("signal.txt"), "go")?;
        let end = Instant::now() + Duration::from_secs(8);
        loop {
            thread::sleep(Duration::from_millis(200));
            let f = e.request("refresh")?;
            assert!(!f.notice, "{}", f.status);
            if !f.png.is_empty() {
                assert_eq!(png_size(&f.png), Some((320, 200)));
                assert_ne!(initial.png, f.png);
                break;
            }
            assert!(Instant::now() < end, "no autonomous canvas update");
        }
        // Once the change was sent, subsequent checks don't retransmit the page.
        thread::sleep(Duration::from_millis(300));
        let settled = e.request("refresh")?;
        assert!(!settled.notice && settled.png.is_empty());
        Ok(())
    }
    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_click_hit_test() -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (800, 500))?;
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
        assert_eq!(png_size(&hit.png), Some((800, 500)));
        assert_eq!(e.request("back")?.status, url);
        assert!(e.request("click 800 0")?.notice);
        Ok(())
    }
    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_wheel_hit_test() -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (800, 500))?;
        fs::write(
            e._dir.0.join("home/wheel.html"),
            r#"<!doctype html>
        <style>body{height:300vh}section{position:fixed;inset:0 auto auto 0;width:50vw;height:70vh;overflow:auto}article{height:240vh}a{position:fixed;right:0;top:0}</style>
        <section><article></article></section><a href="reader.html">Check</a><script>
        const box=document.querySelector('section'),link=document.querySelector('a');
        const report=()=>{link.href='reader.html?inner='+Number(box.scrollTop>0)+'&outer='+Number(scrollY>0)};
        box.onscroll=window.onscroll=report;report()</script>"#,
        )?;
        for (commands, expected) in [
            (&["wheel 40 40 120"][..], "inner=1&outer=0"),
            (&["wheel 700 100 120"], "inner=0&outer=1"),
            (&["wheel 40 40 120", "wheel 40 40 -384"], "inner=0&outer=0"),
        ] {
            e.request("open https://rex-browser.invalid/wheel.html")?;
            for cmd in commands {
                assert_eq!(png_size(&e.request(cmd)?.png), Some((800, 500)));
            }
            e.request("next")?;
            assert_eq!(
                e.request("follow")?.status,
                format!("https://rex-browser.invalid/reader.html?{expected}")
            );
        }
        Ok(())
    }
    // Build-Browser.ps1 creates the optional helper; cargo test alone need not have an SDK.
    #[test]
    #[ignore = "requires built WebView2 host + desktop runtime"]
    fn webview2_navigation() -> io::Result<()> {
        let mut e = Engine::start_at(&host_exe(), (800, 500))?;
        let path = e._dir.0.clone();
        let home = e.request(&format!("open {}", super::super::HOME))?;
        assert_eq!(png_size(&home.png), Some((800, 500)));
        assert_eq!(home.status, super::super::HOME);
        assert!(!home.notice); // Current URL is metadata, not a displayable status line.
        let scroll = e.request("down")?;
        assert_eq!(png_size(&scroll.png), Some((800, 500)));
        assert_ne!(scroll.png, home.png);
        e.request("next")?;
        let reader = e.request("follow")?;
        assert_eq!(reader.status, "https://rex-browser.invalid/reader.html");
        assert_ne!(reader.png, home.png);
        assert_eq!(e.request("back")?.status, home.status);
        assert_eq!(e.request("forward")?.status, reader.status);
        assert_eq!(
            png_size(&e.request("resize 640x360")?.png),
            Some((640, 360))
        );
        assert!(e.request("open file:///C:/")?.png.is_empty());
        assert_eq!(e.request("paint")?.status, reader.status);
        e.request(&format!("open {}", super::super::HOME))?;
        let denied = e.request("begin-text")?;
        assert!(!denied.edit_ready && denied.notice);
        e.request("next")?;
        e.request("tab")?;
        assert!(e.request("begin-text")?.edit_ready);
        assert_eq!(e.request("insert jq Rex!")?.status, home.status);
        e.request("tab")?;
        assert_eq!(
            e.request("follow")?.status,
            "https://rex-browser.invalid/reader.html?note=jq+Rex%21"
        );
        assert_ne!(e.request("insert x")?.status, reader.status);
        drop(e);
        assert!(!path.exists());
        Ok(())
    }
    #[test]
    fn bounded_frames() {
        let mut b = b"RBW3\x03\0\0\0\x02\0\0\0\0\0\0\0urlxy".as_slice();
        let f = read_frame(&mut b).unwrap();
        assert_eq!(f.status, "url");
        assert_eq!(f.png, b"xy");
        assert!(read_frame(&mut b"RBW3\0\0\0\0\xff\xff\xff\xff\0\0\0\0".as_slice()).is_err());
        assert!(read_frame(&mut b"RBW2\0\0\0\0\0\0\0\0\0\0\0\0".as_slice()).is_err());
        assert_eq!(
            png_size(include_bytes!("../../fixtures/tiles.png")),
            Some((8, 8))
        );
    }
}
