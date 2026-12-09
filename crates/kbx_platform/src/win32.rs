//! Minimal Win32 window: creation, message pump, keyboard/mouse polling and
//! presenting a CPU framebuffer with GDI `StretchDIBits`.

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use std::ffi::c_void;
use std::ptr::null_mut;

type HANDLE = *mut c_void;
type HWND = HANDLE;
type HDC = HANDLE;
type HINSTANCE = HANDLE;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;
type WNDPROC = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

#[repr(C)]
struct WNDCLASSEXW {
    cbSize: u32,
    style: u32,
    lpfnWndProc: Option<WNDPROC>,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: HINSTANCE,
    hIcon: HANDLE,
    hCursor: HANDLE,
    hbrBackground: HANDLE,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
    hIconSm: HANDLE,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct POINT {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    wParam: WPARAM,
    lParam: LPARAM,
    time: u32,
    pt: POINT,
    lPrivate: u32,
}

#[repr(C)]
struct BITMAPINFOHEADER {
    biSize: u32,
    biWidth: i32,
    biHeight: i32,
    biPlanes: u16,
    biBitCount: u16,
    biCompression: u32,
    biSizeImage: u32,
    biXPelsPerMeter: i32,
    biYPelsPerMeter: i32,
    biClrUsed: u32,
    biClrImportant: u32,
}

#[repr(C)]
struct BITMAPINFO {
    bmiHeader: BITMAPINFOHEADER,
    bmiColors: [u32; 1],
}

const CS_VREDRAW: u32 = 0x0001;
const CS_HREDRAW: u32 = 0x0002;
const CS_OWNDC: u32 = 0x0020;
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const CW_USEDEFAULT: i32 = 0x8000_0000u32 as i32;
const PM_REMOVE: u32 = 0x0001;
const WM_DESTROY: u32 = 0x0002;
const WM_QUIT: u32 = 0x0012;
const WM_CHAR: u32 = 0x0102;
const IDC_ARROW: usize = 32512;
const DIB_RGB_COLORS: u32 = 0;
const SRCCOPY: u32 = 0x00CC_0020;
const BI_RGB: u32 = 0;
const COLORONCOLOR: i32 = 3;

#[repr(C)]
#[derive(Default)]
struct PROCESS_MEMORY_COUNTERS {
    cb: u32,
    PageFaultCount: u32,
    PeakWorkingSetSize: usize,
    WorkingSetSize: usize,
    QuotaPeakPagedPoolUsage: usize,
    QuotaPagedPoolUsage: usize,
    QuotaPeakNonPagedPoolUsage: usize,
    QuotaNonPagedPoolUsage: usize,
    PagefileUsage: usize,
    PeakPagefileUsage: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    fn GetCurrentProcess() -> HANDLE;
    fn K32GetProcessMemoryInfo(process: HANDLE, counters: *mut PROCESS_MEMORY_COUNTERS, cb: u32) -> i32;
}

/// Memory used by this process, in bytes.
#[derive(Clone, Copy, Debug, Default)]
pub struct MemoryInfo {
    /// Physical RAM currently mapped (working set).
    pub working_set: usize,
    pub peak_working_set: usize,
    /// Private committed memory (what the process allocated itself).
    pub private: usize,
}

pub fn process_memory() -> Option<MemoryInfo> {
    let mut c = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (ok != 0).then_some(MemoryInfo {
        working_set: c.WorkingSetSize,
        peak_working_set: c.PeakWorkingSetSize,
        private: c.PagefileUsage,
    })
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: HWND,
        menu: HANDLE,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    fn DefWindowProcW(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    fn PeekMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const MSG) -> i32;
    fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    fn PostQuitMessage(code: i32);
    fn GetDC(hwnd: HWND) -> HDC;
    fn LoadCursorW(instance: HINSTANCE, name: *const u16) -> HANDLE;
    fn ShowCursor(show: i32) -> i32;
    fn SetCursorPos(x: i32, y: i32) -> i32;
    fn GetCursorPos(p: *mut POINT) -> i32;
    fn ClientToScreen(hwnd: HWND, p: *mut POINT) -> i32;
    fn ScreenToClient(hwnd: HWND, p: *mut POINT) -> i32;
    fn GetClientRect(hwnd: HWND, r: *mut RECT) -> i32;
    fn GetForegroundWindow() -> HWND;
    fn GetAsyncKeyState(vk: i32) -> i16;
    fn SetWindowTextW(hwnd: HWND, text: *const u16) -> i32;
    fn AdjustWindowRect(r: *mut RECT, style: u32, menu: i32) -> i32;
    fn ClipCursor(r: *const RECT) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn StretchDIBits(
        hdc: HDC,
        x_dst: i32,
        y_dst: i32,
        w_dst: i32,
        h_dst: i32,
        x_src: i32,
        y_src: i32,
        w_src: i32,
        h_src: i32,
        bits: *const c_void,
        bmi: *const BITMAPINFO,
        usage: u32,
        rop: u32,
    ) -> i32;
    fn SetStretchBltMode(hdc: HDC, mode: i32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

pub struct Window {
    hwnd: HWND,
    hdc: HDC,
    mouse_captured: bool,
    /// Text typed since the last `take_chars` (from WM_CHAR, so keyboard
    /// layout, shift and dead keys are already applied by Windows).
    chars: Vec<char>,
}

impl Window {
    pub fn new(title: &str, width: i32, height: i32) -> Result<Window, String> {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class_name = wide("KebitxWindow");
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: CS_OWNDC | CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: null_mut(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW as *const u16),
                hbrBackground: null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: null_mut(),
            };
            if RegisterClassExW(&wc) == 0 {
                return Err("RegisterClassExW failed".into());
            }

            let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
            let mut r = RECT { left: 0, top: 0, right: width, bottom: height };
            AdjustWindowRect(&mut r, style, 0);

            let title_w = wide(title);
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                title_w.as_ptr(),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                r.right - r.left,
                r.bottom - r.top,
                null_mut(),
                null_mut(),
                instance,
                null_mut(),
            );
            if hwnd.is_null() {
                return Err("CreateWindowExW failed".into());
            }
            // CS_OWNDC: the DC stays valid for the lifetime of the window.
            let hdc = GetDC(hwnd);
            SetStretchBltMode(hdc, COLORONCOLOR);
            Ok(Window { hwnd, hdc, mouse_captured: false, chars: Vec::new() })
        }
    }

    /// Processes pending OS messages. Returns `false` once the window was closed.
    pub fn pump(&mut self) -> bool {
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    return false;
                }
                if msg.message == WM_CHAR {
                    // UTF-16 code unit; surrogate halves (emoji) are dropped.
                    if let Some(c) = char::from_u32(msg.wParam as u32) {
                        self.chars.push(c);
                    }
                    continue;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if self.mouse_captured && !self.is_focused() {
            self.set_mouse_captured(false);
        }
        true
    }

    /// Characters typed since the last call, in order (`'\r'` = Enter,
    /// `'\u{8}'` = Backspace, `'\u{1b}'` = Escape).
    pub fn take_chars(&mut self) -> Vec<char> {
        std::mem::take(&mut self.chars)
    }

    pub fn is_focused(&self) -> bool {
        unsafe { GetForegroundWindow() == self.hwnd }
    }

    /// Current state of a virtual key; always `false` while unfocused.
    pub fn key_down(&self, vk: i32) -> bool {
        self.is_focused() && unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 }
    }

    pub fn client_size(&self) -> (i32, i32) {
        let mut r = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut r) };
        (r.right - r.left, r.bottom - r.top)
    }

    /// Cursor position in client-area pixels (may lie outside the window).
    pub fn cursor_pos(&self) -> (i32, i32) {
        let mut p = POINT { x: 0, y: 0 };
        unsafe {
            GetCursorPos(&mut p);
            ScreenToClient(self.hwnd, &mut p);
        }
        (p.x, p.y)
    }

    fn client_center_screen(&self) -> POINT {
        let (w, h) = self.client_size();
        let mut p = POINT { x: w / 2, y: h / 2 };
        unsafe { ClientToScreen(self.hwnd, &mut p) };
        p
    }

    fn client_rect_screen(&self) -> RECT {
        let (w, h) = self.client_size();
        let mut tl = POINT { x: 0, y: 0 };
        let mut br = POINT { x: w, y: h };
        unsafe {
            ClientToScreen(self.hwnd, &mut tl);
            ClientToScreen(self.hwnd, &mut br);
        }
        RECT { left: tl.x, top: tl.y, right: br.x, bottom: br.y }
    }

    pub fn mouse_captured(&self) -> bool {
        self.mouse_captured
    }

    /// Hides the cursor and locks it to the window (FPS-style mouse look).
    pub fn set_mouse_captured(&mut self, captured: bool) {
        if captured == self.mouse_captured {
            return;
        }
        self.mouse_captured = captured;
        unsafe {
            if captured {
                ShowCursor(0);
                let r = self.client_rect_screen();
                ClipCursor(&r);
                let c = self.client_center_screen();
                SetCursorPos(c.x, c.y);
            } else {
                ShowCursor(1);
                ClipCursor(std::ptr::null());
            }
        }
    }

    /// Mouse movement since the last call, in pixels. Zero when not captured.
    pub fn mouse_delta(&mut self) -> (i32, i32) {
        if !self.mouse_captured {
            return (0, 0);
        }
        let c = self.client_center_screen();
        let mut p = POINT::default();
        unsafe {
            GetCursorPos(&mut p);
            SetCursorPos(c.x, c.y);
        }
        (p.x - c.x, p.y - c.y)
    }

    pub fn set_title(&self, title: &str) {
        let t = wide(title);
        unsafe { SetWindowTextW(self.hwnd, t.as_ptr()) };
    }

    /// Blits a 0x00RRGGBB framebuffer (top-down rows) scaled to the client area.
    pub fn present(&self, pixels: &[u32], width: usize, height: usize) {
        assert!(pixels.len() >= width * height);
        let (cw, ch) = self.client_size();
        if cw <= 0 || ch <= 0 {
            return;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // negative = top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [0],
        };
        unsafe {
            StretchDIBits(
                self.hdc,
                0,
                0,
                cw,
                ch,
                0,
                0,
                width as i32,
                height as i32,
                pixels.as_ptr() as *const c_void,
                &bmi,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.set_mouse_captured(false);
    }
}
