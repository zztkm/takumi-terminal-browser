//! Windows SDK consoleapi.h, wincontypes.h, processenv.h, fileapi.h.
use std::ffi::c_void;
pub type Handle = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Coord {
    pub x: i16,
    pub y: i16,
}
#[repr(C)]
#[derive(Default)]
pub struct Rect {
    pub left: i16,
    pub top: i16,
    pub right: i16,
    pub bottom: i16,
}
#[repr(C)]
#[derive(Default)]
pub struct ScreenInfo {
    pub size: Coord,
    pub cursor: Coord,
    pub attributes: u16,
    pub window: Rect,
    pub maximum: Coord,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct KeyEvent {
    pub down: i32,
    pub repeat: u16,
    pub virtual_key: u16,
    pub scan: u16,
    pub unit: u16,
    pub modifiers: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MouseEvent {
    pub position: Coord,
    pub buttons: u32,
    pub modifiers: u32,
    pub flags: u32,
}
#[repr(C)]
pub union Event {
    pub key: KeyEvent,
    pub mouse: MouseEvent,
    storage: [u32; 4],
}
impl Default for Event {
    fn default() -> Self {
        Self { storage: [0; 4] }
    }
}
#[repr(C)]
#[derive(Default)]
pub struct Record {
    pub kind: u16,
    pub event: Event,
}
const _: () = {
    assert!(size_of::<ScreenInfo>() == 22);
    assert!(size_of::<Record>() == 20);
    assert!(size_of::<MouseEvent>() == 16);
    assert!(std::mem::offset_of!(Record, event) == 4);
    assert!(std::mem::offset_of!(KeyEvent, unit) == 10);
};

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    pub fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    pub fn WaitForSingleObject(h: Handle, millis: u32) -> u32;
    pub fn GetStdHandle(which: u32) -> Handle;
    pub fn GetFileType(h: Handle) -> u32;
    pub fn GetConsoleMode(h: Handle, mode: *mut u32) -> i32;
    pub fn SetConsoleMode(h: Handle, mode: u32) -> i32;
    pub fn GetConsoleScreenBufferInfo(h: Handle, info: *mut ScreenInfo) -> i32;
    pub fn WriteFile(
        h: Handle,
        data: *const u8,
        size: u32,
        written: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    pub fn ReadFile(
        h: Handle,
        data: *mut u8,
        size: u32,
        read: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    pub fn ReadConsoleInputW(h: Handle, records: *mut Record, count: u32, read: *mut u32) -> i32;
}
