//! Kebitx platform layer.
//!
//! Talks to the operating system directly through hand-written FFI declarations.
//! No `windows`/`winapi` crates, no SDL, no GLFW: only the system DLLs.

#[cfg(not(any(windows, target_os = "linux")))]
compile_error!("kbx_platform implements Windows (Win32) and Linux (X11).");

mod code;
mod library;
pub mod sandbox;
#[cfg(windows)]
mod win32;
#[cfg(target_os = "linux")]
mod x11;
// Pure X11 encoding / decoding: also built for tests on every system.
#[cfg(any(target_os = "linux", test))]
mod xproto;

pub use code::Code;
pub use library::Library;
#[cfg(windows)]
pub use win32::{Window, process_memory};
#[cfg(target_os = "linux")]
pub use x11::{Window, process_memory};

/// Memory used by this process, in bytes.
#[derive(Clone, Copy, Debug, Default)]
pub struct MemoryInfo {
    /// Physical RAM currently mapped (working set).
    pub working_set: usize,
    pub peak_working_set: usize,
    /// Private committed memory (what the process allocated itself).
    pub private: usize,
}

/// Virtual-key codes used by the game.
pub mod keys {
    pub const LBUTTON: i32 = 0x01;
    pub const RBUTTON: i32 = 0x02;
    pub const MBUTTON: i32 = 0x04;
    pub const SHIFT: i32 = 0x10;
    pub const CONTROL: i32 = 0x11;
    pub const ENTER: i32 = 0x0D;
    pub const ESCAPE: i32 = 0x1B;
    pub const SPACE: i32 = 0x20;
    pub const LEFT: i32 = 0x25;
    pub const UP: i32 = 0x26;
    pub const RIGHT: i32 = 0x27;
    pub const DOWN: i32 = 0x28;
    pub const F3: i32 = 0x72;
    pub const F5: i32 = 0x74;

    /// Letter or digit key: `key(b'W')`, `key(b'1')`.
    #[inline]
    pub const fn key(c: u8) -> i32 {
        c as i32
    }
}
