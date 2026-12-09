//! Kebitx platform layer.
//!
//! Talks to the operating system directly through hand-written FFI declarations.
//! No `windows`/`winapi` crates, no SDL, no GLFW: only the system DLLs.

#[cfg(not(windows))]
compile_error!("kbx_platform currently implements only Win32. Linux (X11/Wayland) is on the roadmap.");

mod win32;

pub use win32::{MemoryInfo, Window, process_memory};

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

    /// Letter or digit key: `key(b'W')`, `key(b'1')`.
    #[inline]
    pub const fn key(c: u8) -> i32 {
        c as i32
    }
}
