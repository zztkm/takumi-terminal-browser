use crate::ffi::*;
use std::{
    io::{self, Write},
    ptr,
};

const PROCESSED_OUTPUT: u32 = 1;
const VT_OUTPUT: u32 = 4;
const VT_INPUT: u32 = 0x200;
const EXTENDED_FLAGS: u32 = 0x80;
const QUICK_EDIT: u32 = 0x40;
const LINE_ECHO_PROCESSED: u32 = 7;

fn checked(ok: i32, api: &str) -> io::Result<()> {
    if ok != 0 {
        return Ok(());
    }
    let err = io::Error::last_os_error();
    Err(io::Error::new(err.kind(), format!("{api}: {err}")))
}

pub struct Viewport {
    pub size: (u32, u32),
    pub origin: (i16, i16),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyPress {
    pub unit: u16,
    pub repeat: u16,
    pub virtual_key: u16,
    pub modifiers: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEvent {
    Key(KeyPress),
    Wheel { cell: (i16, i16), delta: i16 },
    LeftButton { cell: (i16, i16), down: bool },
    CancelClick,
}
fn decode(r: &Record) -> Option<InputEvent> {
    match r.kind {
        1 => {
            // SAFETY: KEY_EVENT_RECORD was selected by EventType.
            let k = unsafe { r.event.key };
            // Navigation/edit keys and browser shortcuts may have UnicodeChar=0.
            let visible = k.unit != 0
                || matches!(k.virtual_key, 8 | 9 | 13 | 27 | 35..=40 | 46 | 0x74..=0x75)
                || (k.modifiers & 0x0c != 0 && matches!(k.virtual_key, 0x41 | 0x4c | 0x52 | 0x54 | 0x57)) // Ctrl+A/L/R/T/W
                || (k.modifiers & 0x03 != 0 && k.virtual_key == 0x44); // Alt+D
            (k.down != 0 && visible).then_some(InputEvent::Key(KeyPress {
                unit: k.unit,
                repeat: k.repeat,
                virtual_key: k.virtual_key,
                modifiers: k.modifiers,
            }))
        }
        2 => {
            // SAFETY: MOUSE_EVENT_RECORD was selected by EventType.
            let m = unsafe { r.event.mouse };
            let delta = (m.buttons >> 16) as i16;
            let cell = (m.position.x, m.position.y);
            // Low modifier bits are Ctrl/Alt/Shift, not Caps/Num/Scroll Lock.
            Some(match (m.flags, m.modifiers & 0x1f, m.buttons) {
                (4, 0, _) if delta != 0 => InputEvent::Wheel { cell, delta },
                (0, 0, buttons @ (0 | 1)) => InputEvent::LeftButton {
                    cell,
                    down: buttons == 1,
                },
                _ => InputEvent::CancelClick, // motion, other buttons, chords, etc.
            })
        }
        _ => None,
    }
}

/// Non-owning standard handle (never closed or replaced by this program).
#[derive(Clone, Copy)]
pub struct Port(Handle);

impl Port {
    pub fn stdin() -> io::Result<Self> {
        Self::get(-10)
    }
    pub fn stdout() -> io::Result<Self> {
        Self::get(-11)
    }
    fn get(which: i32) -> io::Result<Self> {
        // SAFETY: no pointer arguments. NULL = no associated handle.
        let h = unsafe { GetStdHandle(which as u32) };
        if h.is_null() {
            return Err(io::Error::other("no standard handle"));
        }
        if h as isize == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(h))
    }
    pub fn kind(self) -> &'static str {
        // SAFETY: borrowed standard handle.
        match unsafe { GetFileType(self.0) } {
            1 => "disk",
            2 => "char",
            3 => "pipe",
            _ => "unknown",
        }
    }
    pub fn mode(self) -> io::Result<u32> {
        let mut m = 0;
        // SAFETY: m is writable for a DWORD.
        checked(unsafe { GetConsoleMode(self.0, &mut m) }, "GetConsoleMode")?;
        Ok(m)
    }
    pub fn cells(self) -> io::Result<(u32, u32)> {
        Ok(self.viewport()?.size)
    }
    pub fn viewport(self) -> io::Result<Viewport> {
        let mut s = ScreenInfo::default();
        // SAFETY: s has SDK layout and is writable.
        checked(
            unsafe { GetConsoleScreenBufferInfo(self.0, &mut s) },
            "GetConsoleScreenBufferInfo",
        )?;
        let w = i32::from(s.window.right) - i32::from(s.window.left) + 1;
        let h = i32::from(s.window.bottom) - i32::from(s.window.top) + 1;
        if w <= 0 || h <= 0 {
            return Err(io::Error::other("invalid console viewport"));
        }
        Ok(Viewport {
            size: (w as u32, h as u32),
            origin: (s.window.left, s.window.top),
        })
    }
    pub fn write(self, data: &[u8]) -> io::Result<()> {
        self.write_counted(data).map(|_| ())
    }
    /// Count actual WriteFile calls, including retries after a partial write.
    pub fn write_counted(self, mut data: &[u8]) -> io::Result<usize> {
        let mut calls = 0;
        while !data.is_empty() {
            let mut n = 0;
            let len = data.len().min(u32::MAX as usize) as u32;
            // SAFETY: synchronous call; slice and DWORD remain valid throughout.
            checked(
                unsafe { WriteFile(self.0, data.as_ptr(), len, &mut n, ptr::null_mut()) },
                "WriteFile",
            )?;
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            calls += 1;
            data = &data[n as usize..];
        }
        Ok(calls)
    }
    fn set(self, m: u32) -> io::Result<()> {
        // SAFETY: mode bits only, borrowed handle.
        checked(unsafe { SetConsoleMode(self.0, m) }, "SetConsoleMode")
    }
    /// High-level reads are done only in the disposable reader subprocess.
    pub fn read(self, buf: &mut [u8; 256]) -> io::Result<usize> {
        let mut n = 0;
        // SAFETY: synchronous read into the entire live array.
        checked(
            unsafe { ReadFile(self.0, buf.as_mut_ptr(), 256, &mut n, ptr::null_mut()) },
            "ReadFile",
        )?;
        Ok(n as usize)
    }
    /// Wait for a console *record*, then use ReadConsoleInputW (not a character
    /// stream read). Used only with one foreground reader.
    pub fn has_event(self, millis: u32) -> io::Result<bool> {
        // SAFETY: borrowed console input handle and a finite timeout.
        match unsafe { WaitForSingleObject(self.0, millis) } {
            0 => Ok(true),
            258 => Ok(false),
            _ => Err(io::Error::last_os_error()),
        }
    }
    fn records(self, records: &mut [Record]) -> io::Result<usize> {
        let mut n = 0;
        // SAFETY: initialized SDK-sized INPUT_RECORDs live throughout the synchronous read.
        checked(
            unsafe {
                ReadConsoleInputW(self.0, records.as_mut_ptr(), records.len() as u32, &mut n)
            },
            "ReadConsoleInputW",
        )?;
        Ok(n as usize)
    }
    pub fn event(self) -> io::Result<Option<(u16, u16)>> {
        let mut one = [Record::default()];
        Ok(match self.records(&mut one)? {
            1 => match decode(&one[0]) {
                Some(InputEvent::Key(k)) if k.unit != 0 => Some((k.unit, k.repeat)),
                _ => None,
            },
            _ => None,
        })
    }
    pub fn browser_events(self) -> io::Result<std::collections::VecDeque<InputEvent>> {
        let mut buf: [Record; 32] = std::array::from_fn(|_| Record::default());
        let n = self.records(&mut buf)?;
        Ok(buf[..n].iter().filter_map(decode).collect())
    }
}

/// Only used inside the disposable helper. It owns this synchronization handle,
/// unlike the borrowed standard handles. No process modification rights.
pub fn watch_parent(pid: u32) -> io::Result<()> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    // SAFETY: SYNCHRONIZE access only, no pointer arguments.
    let h = unsafe { OpenProcess(0x0010_0000, 0, pid) };
    if h.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: OpenProcess returned a new handle owned by this process.
    let parent = unsafe { OwnedHandle::from_raw_handle(h) };
    std::thread::Builder::new()
        .name("reader lifetime".into())
        .spawn(move || {
            // SAFETY: owned throughout the wait. Parent exit, wait failure or the
            // hard ceiling all stop this reader, which owns no console mode guard.
            unsafe { WaitForSingleObject(parent.as_raw_handle(), 150_000) };
            std::process::exit(2);
        })?;
    Ok(())
}

fn restore_mode(set: impl Fn(u32) -> io::Result<()>, old: u32, new: u32) -> io::Result<impl Drop> {
    struct Guard<F: Fn(u32) -> io::Result<()>>(F, u32);
    impl<F: Fn(u32) -> io::Result<()>> Drop for Guard<F> {
        fn drop(&mut self) {
            if let Err(e) = (self.0)(self.1) {
                let _ = writeln!(io::stderr().lock(), "restoring console mode: {e}");
            }
        }
    }
    let guard = Guard(set, old);
    (guard.0)(new)?;
    Ok(guard)
}

pub fn output_mode(p: Port) -> io::Result<impl Drop> {
    let m = p.mode()?;
    restore_mode(move |v| p.set(v), m, m | PROCESSED_OUTPUT | VT_OUTPUT)
}
pub fn input_mode(p: Port, vt: bool) -> io::Result<impl Drop> {
    let m = p.mode()?;
    raw_mode(p, m, if vt { VT_INPUT } else { 0 })
}
pub fn browser_input_mode(p: Port) -> io::Result<impl Drop> {
    raw_mode(p, p.mode()?, 0x10) // ENABLE_MOUSE_INPUT; VT input OFF for native records
}
fn raw_mode(p: Port, m: u32, enable: u32) -> io::Result<impl Drop> {
    let mut raw = m & !(LINE_ECHO_PROCESSED | VT_INPUT);
    // Do not opt into extended/private flags when the old mode did not expose
    // them: hidden insert/Quick Edit settings could not be restored reliably.
    if m & QUICK_EDIT != 0 {
        raw = (raw | EXTENDED_FLAGS) & !QUICK_EDIT;
    }
    restore_mode(move |v| p.set(v), m, raw | enable)
}

#[test]
#[ignore = "requires dedicated interactive Windows console (no redirection)"]
fn live_restore_after_error() -> io::Result<()> {
    let (i, o) = (Port::stdin()?, Port::stdout()?);
    let old = (i.mode()?, o.mode()?);
    let result = (|| -> io::Result<()> {
        let _out = output_mode(o)?;
        let _in = input_mode(i, true)?;
        assert_ne!(i.mode()? & VT_INPUT, 0);
        Err(io::Error::other("injected after both SetConsoleMode calls"))
    })();
    assert_eq!(
        result.unwrap_err().to_string(),
        "injected after both SetConsoleMode calls"
    );
    assert_eq!((i.mode()?, o.mode()?), old);
    Ok(())
}

#[test]
fn browser_decodes_virtual_edit_keys_without_unicode() {
    let decode_key = |virtual_key, down| {
        decode(&Record {
            kind: 1,
            event: Event {
                key: KeyEvent {
                    virtual_key,
                    down,
                    repeat: 3,
                    modifiers: 16,
                    ..KeyEvent::default()
                },
            },
        })
    };
    assert_eq!(
        decode_key(46, 1),
        Some(InputEvent::Key(KeyPress {
            unit: 0,
            repeat: 3,
            virtual_key: 46,
            modifiers: 16,
        }))
    );
    assert_eq!(decode_key(46, 0), None);
    assert_eq!(decode_key(17, 1), None);
}

#[test]
fn browser_decodes_native_shortcuts_without_unicode() {
    for (virtual_key, modifiers) in [
        (0x4c, 0x08),
        (0x52, 0x04),
        (0x54, 0x08),
        (0x57, 0x08),
        (0x41, 0x08),
        (9, 0x18),
        (0x44, 0x02),
        (0x25, 0x02),
        (0x27, 0x02),
        (0x74, 0),
        (0x75, 0),
    ] {
        let decode_key = |down| {
            decode(&Record {
                kind: 1,
                event: Event {
                    key: KeyEvent {
                        virtual_key,
                        down,
                        repeat: 1,
                        modifiers,
                        ..KeyEvent::default()
                    },
                },
            })
        };
        assert_eq!(
            decode_key(1),
            Some(InputEvent::Key(KeyPress {
                unit: 0,
                repeat: 1,
                virtual_key,
                modifiers,
            }))
        );
        assert_eq!(decode_key(0), None);
    }
}

#[test]
fn decodes_only_vertical_unmodified_wheel() {
    let sample = |flags, modifiers, delta: i16| {
        decode(&Record {
            kind: 2,
            event: Event {
                mouse: MouseEvent {
                    position: Coord { x: 8, y: 12 },
                    buttons: (u32::from(delta as u16) << 16) | 1,
                    modifiers,
                    flags,
                },
            },
        })
    };
    for delta in [-120, 40, 120] {
        assert_eq!(
            sample(4, 0x20, delta),
            Some(InputEvent::Wheel {
                cell: (8, 12),
                delta
            })
        );
    }
    for args in [(8, 0, 120), (4, 0x10, 120), (1, 0, 120), (4, 0, 0)] {
        assert_eq!(
            sample(args.0, args.1, args.2),
            Some(InputEvent::CancelClick)
        );
    }
}
#[test]
fn decodes_plain_left_press_and_release_only() {
    for (buttons, modifiers, flags, down) in [
        (1, 0x20, 0, Some(true)),
        (0, 0, 0, Some(false)),
        (2, 0, 0, None),
        (3, 0, 0, None),
        (1, 0x10, 0, None),
        (1, 0, 2, None),
    ] {
        let cell = (4, 9);
        let record = Record {
            kind: 2,
            event: Event {
                mouse: MouseEvent {
                    position: Coord { x: 4, y: 9 },
                    buttons,
                    modifiers,
                    flags,
                },
            },
        };
        assert_eq!(
            decode(&record),
            Some(
                down.map_or(InputEvent::CancelClick, |down| InputEvent::LeftButton {
                    cell,
                    down
                })
            )
        );
    }
}
#[test]
fn rolls_back_failed_setup() {
    let mode = std::cell::Cell::new(7);
    let result = restore_mode(
        |v| {
            mode.set(v);
            if v == 0 {
                Err(io::Error::other("failed setting mode"))
            } else {
                Ok(())
            }
        },
        7,
        0,
    );
    assert!(result.is_err());
    assert_eq!(mode.get(), 7);
}

#[test]
fn restores_on_early_error() {
    use std::cell::Cell;
    let m = Cell::new(7);
    let result = (|| -> io::Result<()> {
        let _g = restore_mode(
            |v| {
                m.set(v);
                Ok(())
            },
            m.get(),
            0x280,
        )?;
        assert_eq!(m.get(), 0x280);
        Err(io::Error::other("injected"))
    })();
    assert!(result.is_err());
    assert_eq!(m.get(), 7);
}
