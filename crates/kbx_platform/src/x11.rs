//! Linux window, input and presentation: the X11 protocol spoken directly
//! over the server's Unix socket, or over TCP to another machine. No libX11,
//! no libxcb. Also runs on Wayland desktops through XWayland.

use std::cell::{Cell, RefCell};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, TcpStream};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;

use crate::xproto::{self, Event, Req, Setup};
use crate::{MemoryInfo, keys};

const KEY_PRESS: u32 = 1;
const KEY_RELEASE: u32 = 1 << 1;
const BUTTON_PRESS: u32 = 1 << 2;
const BUTTON_RELEASE: u32 = 1 << 3;
const POINTER_MOTION: u32 = 1 << 6;
const STRUCTURE_NOTIFY: u32 = 1 << 17;
const FOCUS_CHANGE: u32 = 1 << 21;
const ATOM_ATOM: u32 = 4;
const ATOM_STRING: u32 = 31;
const ATOM_WM_NAME: u32 = 39;

pub fn process_memory() -> Option<MemoryInfo> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb = |key: &str| -> Option<usize> {
        let line = s.lines().find_map(|l| l.strip_prefix(key))?;
        Some(line.split_whitespace().next()?.parse::<usize>().ok()? * 1024)
    };
    Some(MemoryInfo {
        working_set: kb("VmRSS:")?,
        peak_working_set: kb("VmHWM:")?,
        private: kb("RssAnon:").unwrap_or(0),
    })
}

/// Reusable buffers for `present`.
#[derive(Default)]
struct Scratch {
    scaled: Vec<u32>,
    packet: Vec<u8>,
}

pub struct Window {
    /// To the server; over TCP too, only its descriptor matters.
    sock: UnixStream,
    /// Set when the connection fails: `pump` then reports the window closed.
    broken: Cell<bool>,
    setup: Setup,
    win: u32,
    gc: u32,
    hidden_cursor: u32,
    wm_delete: u32,
    net_wm_name: u32,
    utf8_string: u32,
    /// Bytes received but not yet processed.
    inbox: Vec<u8>,
    /// Keysyms by `keycode - min_keycode` (see `xproto::pick_keysym`).
    keymap: Vec<Vec<u32>>,
    composer: xproto::Composer,
    size: (i32, i32),
    focused: bool,
    /// Pressed keys and mouse buttons, by virtual-key code.
    down: [bool; 256],
    /// Went down during this `pump`, and releases held back to the next one:
    /// a tap shorter than a frame must still be seen as pressed once.
    fresh: [bool; 256],
    late: [bool; 256],
    chars: Vec<char>,
    captured: bool,
    cursor: Option<(i32, i32)>,
    /// A warp to the centre is on its way: its motion event is not movement.
    warping: bool,
    delta: (i32, i32),
    scratch: RefCell<Scratch>,
}

fn connect() -> Result<(UnixStream, Setup), String> {
    let display =
        std::env::var("DISPLAY").map_err(|_| "DISPLAY is not set: no X11 (or XWayland) session")?;
    let (server, num) = xproto::parse_display(&display)
        .ok_or_else(|| format!("cannot understand DISPLAY {display:?}"))?;
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    // The address under which the cookie is filed. Loopback connections
    // (`ssh -X`) use this machine's name, like local ones.
    let mut filed = (xproto::LOCAL, name.trim().as_bytes().to_vec());
    let mut sock = if server.is_empty() {
        let path = format!("/tmp/.X11-unix/X{num}");
        UnixStream::connect(&path).map_err(|e| format!("cannot connect to {path}: {e}"))?
    } else {
        let s = TcpStream::connect((server, 6000 + num as u16))
            .map_err(|e| format!("cannot connect to the display {display}: {e}"))?;
        let _ = s.set_nodelay(true);
        match s.peer_addr().map(|a| a.ip().to_canonical()) {
            Ok(ip) if ip.is_loopback() => {}
            Ok(IpAddr::V4(ip)) => filed = (xproto::INET, ip.octets().to_vec()),
            Ok(IpAddr::V6(ip)) => filed = (xproto::INET6, ip.octets().to_vec()),
            Err(_) => {}
        }
        UnixStream::from(OwnedFd::from(s))
    };
    let auth = std::env::var("XAUTHORITY")
        .ok()
        .or_else(|| std::env::var("HOME").ok().map(|h| h + "/.Xauthority"));
    let cookie = auth
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|f| xproto::find_cookie(&f, num, (filed.0, &filed.1)));

    let io = |e: std::io::Error| format!("X11 connection: {e}");
    sock.write_all(&xproto::connect_request(cookie.as_deref()))
        .map_err(io)?;
    let mut head = [0u8; 8];
    sock.read_exact(&mut head).map_err(io)?;
    let mut body = vec![0u8; u16::from_le_bytes([head[6], head[7]]) as usize * 4];
    sock.read_exact(&mut body).map_err(io)?;
    if head[0] != 1 {
        let reason = &body[..(head[1] as usize).min(body.len())];
        return Err(format!(
            "the X server refused the connection: {}",
            String::from_utf8_lossy(reason).trim()
        ));
    }
    Ok((sock, xproto::parse_setup(&body)?))
}

impl Window {
    pub fn new(title: &str, width: i32, height: i32) -> Result<Window, String> {
        let (sock, setup) = connect()?;
        let id = setup.id_base;
        let mut w = Window {
            sock,
            broken: Cell::new(false),
            win: id,
            gc: id + 1,
            hidden_cursor: id + 2,
            wm_delete: 0,
            net_wm_name: 0,
            utf8_string: 0,
            inbox: Vec::new(),
            keymap: Vec::new(),
            composer: Default::default(),
            size: (width, height),
            focused: false,
            down: [false; 256],
            fresh: [false; 256],
            late: [false; 256],
            chars: Vec::new(),
            captured: false,
            cursor: None,
            warping: false,
            delta: (0, 0),
            scratch: RefCell::default(),
            setup,
        };
        let wm_protocols = w.intern("WM_PROTOCOLS")?;
        w.wm_delete = w.intern("WM_DELETE_WINDOW")?;
        w.net_wm_name = w.intern("_NET_WM_NAME")?;
        w.utf8_string = w.intern("UTF8_STRING")?;
        w.load_keymap()?;

        // CreateWindow: InputOutput, depth and visual of the root window.
        let events = KEY_PRESS
            | KEY_RELEASE
            | BUTTON_PRESS
            | BUTTON_RELEASE
            | POINTER_MOTION
            | STRUCTURE_NOTIFY
            | FOCUS_CHANGE;
        let r = Req::new(1, 0)
            .u32(w.win)
            .u32(w.setup.root)
            .u16(0)
            .u16(0)
            .u16(width as u16)
            .u16(height as u16);
        if w.setup.indexed {
            // CreateColormap with every entry ours, then StoreColors; the
            // window takes it (value mask: events, colormap).
            let map = id + 5;
            w.send(
                &Req::new(78, 1)
                    .u32(map)
                    .u32(w.setup.root)
                    .u32(w.setup.visual)
                    .done(),
            );
            w.send(&Req::new(89, 0).u32(map).bytes(&xproto::palette()).done());
            w.send(
                &r.u16(0)
                    .u16(1)
                    .u32(0)
                    .u32(0x2800)
                    .u32(events)
                    .u32(map)
                    .done(),
            );
        } else {
            w.send(&r.u16(0).u16(1).u32(0).u32(0x800).u32(events).done());
        }
        w.send(&Req::new(55, 0).u32(w.gc).u32(w.win).u32(0).done()); // CreateGC
        w.set_property(wm_protocols, ATOM_ATOM, 32, &w.wm_delete.to_le_bytes());
        w.set_title(title);

        // An invisible cursor: a 1x1 bitmap cleared to 0, used as its own mask.
        let (pix, pgc) = (id + 3, id + 4);
        w.send(&Req::new(53, 1).u32(pix).u32(w.win).u16(1).u16(1).done()); // CreatePixmap
        w.send(&Req::new(55, 0).u32(pgc).u32(pix).u32(0).done()); // its GC: foreground 0
        w.send(
            &Req::new(70, 0)
                .u32(pix)
                .u32(pgc)
                .u16(0)
                .u16(0)
                .u16(1)
                .u16(1)
                .done(),
        ); // PolyFillRectangle
        w.send(
            &Req::new(93, 0)
                .u32(w.hidden_cursor)
                .u32(pix)
                .u32(pix)
                .u32(0)
                .u32(0)
                .u32(0)
                .u32(0)
                .done(),
        ); // CreateCursor

        w.send(&Req::new(8, 0).u32(w.win).done()); // MapWindow
        if w.broken.get() {
            return Err("the X server closed the connection".into());
        }
        Ok(w)
    }

    fn send(&self, bytes: &[u8]) {
        if !self.broken.get() && (&self.sock).write_all(bytes).is_err() {
            self.broken.set(true);
        }
    }

    /// Blocks until the reply to the last request (set-up only); events that
    /// arrive first stay in the inbox.
    fn wait_reply(&mut self) -> Result<Vec<u8>, String> {
        let mut at = 0;
        loop {
            while let Some(n) =
                xproto::packet_len(&self.inbox[at..]).filter(|n| self.inbox.len() >= at + n)
            {
                match self.inbox[at] {
                    0 => return Err(format!("X11 error {} during set-up", self.inbox[at + 1])),
                    1 => return Ok(self.inbox.drain(at..at + n).collect()),
                    _ => at += n,
                }
            }
            let mut buf = [0u8; 4096];
            match self.sock.read(&mut buf) {
                Ok(0) => return Err("the X server closed the connection".into()),
                Ok(n) => self.inbox.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(format!("X11 connection: {e}")),
            }
        }
    }

    fn intern(&mut self, name: &str) -> Result<u32, String> {
        self.send(
            &Req::new(16, 0)
                .u16(name.len() as u16)
                .u16(0)
                .bytes(name.as_bytes())
                .done(),
        );
        let r = self.wait_reply()?;
        xproto::u32_at(&r, 8).ok_or_else(|| "bad InternAtom reply".into())
    }

    fn load_keymap(&mut self) -> Result<(), String> {
        let (lo, hi) = (self.setup.min_keycode, self.setup.max_keycode);
        let count = hi.saturating_sub(lo).saturating_add(1);
        self.send(&Req::new(101, 0).u8(lo).u8(count).u16(0).done()); // GetKeyboardMapping
        let r = self.wait_reply()?;
        let per = r[1] as usize * 4; // bytes of keysyms per keycode
        if per == 0 {
            return Err("the X server has no keyboard map".into());
        }
        let syms = |k: &[u8]| {
            (0..per)
                .step_by(4)
                .filter_map(|i| xproto::u32_at(k, i))
                .collect()
        };
        self.keymap = r[32..].chunks_exact(per).map(syms).collect();
        Ok(())
    }

    /// ChangeProperty (replace) on the window.
    fn set_property(&self, prop: u32, kind: u32, format: u8, data: &[u8]) {
        let items = data.len() / (format as usize / 8);
        let r = Req::new(18, 0)
            .u32(self.win)
            .u32(prop)
            .u32(kind)
            .u8(format)
            .u8(0)
            .u16(0);
        self.send(&r.u32(items as u32).bytes(data).done());
    }

    /// Processes pending events. Returns `false` once the window was closed.
    pub fn pump(&mut self) -> bool {
        if self.sock.set_nonblocking(true).is_err() {
            return false;
        }
        let mut buf = [0u8; 16384];
        loop {
            match self.sock.read(&mut buf) {
                Ok(n) if n > 0 => self.inbox.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                _ => {
                    self.broken.set(true);
                    break;
                }
            }
        }
        // Writes block: a busy server slows the game down, nothing is lost.
        if self.sock.set_nonblocking(false).is_err() {
            return false;
        }

        for vk in 0..256 {
            self.down[vk] &= !self.late[vk];
        }
        self.late = [false; 256];
        self.fresh = [false; 256];
        let inbox = std::mem::take(&mut self.inbox);
        let (mut at, mut alive) = (0, !self.broken.get());
        while let Some(n) = xproto::packet_len(&inbox[at..]).filter(|n| inbox.len() >= at + n) {
            let head: &[u8; 32] = inbox[at..at + 32].try_into().unwrap();
            if head[0] != 1 {
                alive &= self.handle(xproto::parse_event(head));
            }
            at += n;
        }
        self.inbox = inbox[at..].to_vec();
        if self.captured && !self.focused {
            self.set_mouse_captured(false);
        }
        alive
    }

    fn set_key(&mut self, vk: i32, down: bool) {
        let vk = vk as usize;
        if down {
            (self.down[vk], self.fresh[vk], self.late[vk]) = (true, true, false);
        } else if self.fresh[vk] {
            self.late[vk] = true;
        } else {
            self.down[vk] = false;
        }
    }

    fn handle(&mut self, e: Event) -> bool {
        match e {
            Event::Key { code, down, mods } => {
                let k = code.wrapping_sub(self.setup.min_keycode) as usize;
                let Some(syms) = self.keymap.get(k) else {
                    return true;
                };
                // Digits on layouts that need Shift for them (AZERTY) count too.
                let vk = syms.iter().take(2).find_map(|&s| xproto::keysym_to_vk(s));
                if down {
                    self.chars
                        .extend(self.composer.press(xproto::pick_keysym(syms, mods)));
                }
                if let Some(vk) = vk {
                    self.set_key(vk, down);
                }
            }
            Event::Button { button, down, x, y } => {
                if !self.captured {
                    self.cursor = Some((x, y));
                }
                let vk = match button {
                    1 => keys::LBUTTON,
                    2 => keys::MBUTTON,
                    3 => keys::RBUTTON,
                    _ => return true,
                };
                self.set_key(vk, down);
            }
            Event::Motion { x, y } => {
                if self.warping && (x, y) == self.centre() {
                    self.warping = false;
                } else if let (true, Some((px, py))) = (self.captured, self.cursor) {
                    self.delta.0 += x - px;
                    self.delta.1 += y - py;
                }
                self.cursor = Some((x, y));
            }
            Event::Focus(on) => {
                self.focused = on;
                if !on {
                    self.down = [false; 256];
                }
            }
            Event::Resize(w, h) => self.size = (w, h),
            Event::Message(atom) => return atom != self.wm_delete,
            Event::Destroyed => return false,
            Event::Error { code, opcode } => {
                eprintln!("warning: X11 error {code} (request {opcode})")
            }
            Event::Other => {}
        }
        true
    }

    /// Characters typed since the last call, in order (`'\r'` = Enter,
    /// `'\u{8}'` = Backspace, `'\u{1b}'` = Escape). Dead keys compose accents.
    pub fn take_chars(&mut self) -> Vec<char> {
        std::mem::take(&mut self.chars)
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// Current state of a virtual key; always `false` while unfocused.
    pub fn key_down(&self, vk: i32) -> bool {
        self.focused && self.down.get(vk as usize).copied().unwrap_or(false)
    }

    pub fn client_size(&self) -> (i32, i32) {
        self.size
    }

    /// Cursor position in client-area pixels.
    pub fn cursor_pos(&self) -> (i32, i32) {
        self.cursor.unwrap_or((-1, -1))
    }

    fn centre(&self) -> (i32, i32) {
        (self.size.0 / 2, self.size.1 / 2)
    }

    fn warp_to_centre(&mut self) {
        let (x, y) = self.centre();
        self.send(
            &Req::new(41, 0)
                .u32(0)
                .u32(self.win)
                .u32(0)
                .u32(0)
                .u16(x as u16)
                .u16(y as u16)
                .done(),
        );
        self.warping = true;
    }

    pub fn mouse_captured(&self) -> bool {
        self.captured
    }

    /// Captured: the cursor is hidden, confined to the window and kept near
    /// its centre, and `mouse_delta` reports movement.
    pub fn set_mouse_captured(&mut self, captured: bool) {
        if captured == self.captured {
            return;
        }
        self.captured = captured;
        self.delta = (0, 0);
        self.warping = false;
        if captured {
            let mask = (BUTTON_PRESS | BUTTON_RELEASE | POINTER_MOTION) as u16;
            let r = Req::new(26, 0).u32(self.win).u16(mask).u8(1).u8(1); // GrabPointer, asynchronous
            self.send(&r.u32(self.win).u32(self.hidden_cursor).u32(0).done());
            self.cursor = None;
            self.warp_to_centre();
        } else {
            self.send(&Req::new(27, 0).u32(0).done()); // UngrabPointer
        }
    }

    /// Mouse movement since the last call while captured.
    pub fn mouse_delta(&mut self) -> (i32, i32) {
        if !self.captured {
            return (0, 0);
        }
        // Back to the centre before the cursor can reach an edge.
        if let (false, Some((x, y))) = (self.warping, self.cursor) {
            let (cx, cy) = self.centre();
            if (x - cx).abs() > self.size.0 / 4 || (y - cy).abs() > self.size.1 / 4 {
                self.warp_to_centre();
            }
        }
        std::mem::take(&mut self.delta)
    }

    pub fn set_title(&self, title: &str) {
        self.set_property(ATOM_WM_NAME, ATOM_STRING, 8, title.as_bytes());
        self.set_property(self.net_wm_name, self.utf8_string, 8, title.as_bytes());
    }

    /// Shows a frame (0x00RRGGBB rows, top-down) scaled to the window.
    pub fn present(&self, pixels: &[u32], width: usize, height: usize) {
        assert!(pixels.len() >= width * height);
        if self.size.0 <= 0 || self.size.1 <= 0 || width == 0 || height == 0 {
            return;
        }
        let (cw, ch) = (self.size.0 as usize, self.size.1 as usize);
        let mut scratch = self.scratch.borrow_mut();
        let Scratch { scaled, packet } = &mut *scratch;
        let image: &[u32] = if (cw, ch) == (width, height) {
            pixels
        } else {
            scaled.resize(cw * ch, 0);
            let mut last = usize::MAX;
            for y in 0..ch {
                let sy = y * height / ch;
                if sy == last {
                    scaled.copy_within((y - 1) * cw..y * cw, y * cw);
                } else {
                    kbx_native::blit::scale_row(
                        &mut scaled[y * cw..][..cw],
                        &pixels[sy * width..][..width],
                    );
                    last = sy;
                }
            }
            scaled
        };
        // PutImage (ZPixmap) in strips that fit the server's request limit.
        let pixels = self.setup.pixels;
        let stride = pixels.stride(cw);
        let rows = ((self.setup.max_request - 24) / stride).max(1);
        for (i, strip) in image[..cw * ch].chunks(rows * cw).enumerate() {
            let h = strip.len() / cw;
            packet.clear();
            packet.extend_from_slice(&[72, 2]);
            packet.extend_from_slice(&((6 + h * stride.div_ceil(4)) as u16).to_le_bytes());
            packet.extend_from_slice(&self.win.to_le_bytes());
            packet.extend_from_slice(&self.gc.to_le_bytes());
            for v in [cw as u16, h as u16, 0, (i * rows) as u16] {
                packet.extend_from_slice(&v.to_le_bytes());
            }
            packet.extend_from_slice(&[0, self.setup.depth, 0, 0]);
            if pixels.is_native() {
                // SAFETY: any u32 slice is valid as bytes; x86-64 is little-endian.
                packet.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(strip.as_ptr() as *const u8, strip.len() * 4)
                });
            } else {
                for (k, row) in strip.chunks_exact(cw).enumerate() {
                    pixels.pack(i * rows + k, row, packet);
                }
                packet.resize(packet.len().next_multiple_of(4), 0);
            }
            self.send(packet);
        }
    }
}
