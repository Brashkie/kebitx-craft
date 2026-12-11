//! The part of the X11 core protocol Kebitx needs, as pure functions over
//! bytes: no socket here, so it is unit-tested on every system. Everything
//! is little-endian (we ask the server for it when connecting).

use crate::keys;

pub fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?))
}

pub fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

fn pad4(n: usize) -> usize {
    (n + 3) & !3
}

/// Builds one request; the length field (in 4-byte units) is patched at the end.
pub struct Req(Vec<u8>);

impl Req {
    pub fn new(opcode: u8, data: u8) -> Req {
        Req(vec![opcode, data, 0, 0])
    }
    pub fn u8(mut self, v: u8) -> Req {
        self.0.push(v);
        self
    }
    pub fn u16(mut self, v: u16) -> Req {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u32(mut self, v: u32) -> Req {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn bytes(mut self, b: &[u8]) -> Req {
        self.0.extend_from_slice(b);
        self.0.resize(pad4(self.0.len()), 0);
        self
    }
    pub fn done(mut self) -> Vec<u8> {
        debug_assert!(self.0.len() % 4 == 0 && self.0.len() / 4 <= 0xFFFF);
        let n = (self.0.len() / 4) as u16;
        self.0[2..4].copy_from_slice(&n.to_le_bytes());
        self.0
    }
}

/// `:0`, `:1.0`, `unix:0` -> display number. Remote displays are not supported.
pub fn parse_display(s: &str) -> Option<u32> {
    let (host, rest) = s.rsplit_once(':')?;
    if !(host.is_empty() || host == "unix") {
        return None;
    }
    rest.split('.').next()?.parse().ok()
}

/// The MIT-MAGIC-COOKIE-1 for a local display in an `.Xauthority` file
/// (big-endian records: family, address, display number, name, data).
pub fn find_cookie(file: &[u8], display: u32, host: &[u8]) -> Option<Vec<u8>> {
    const LOCAL: u16 = 256;
    const WILD: u16 = 65535;
    fn be16(b: &[u8], i: usize) -> Option<u16> {
        Some(u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?))
    }
    let want = display.to_string();
    let mut i = 0;
    loop {
        let family = be16(file, i)?;
        i += 2;
        let mut fields: [&[u8]; 4] = [&[]; 4];
        for f in &mut fields {
            let n = be16(file, i)? as usize;
            *f = file.get(i + 2..i + 2 + n)?;
            i += 2 + n;
        }
        let [addr, num, name, data] = fields;
        let here = family == WILD || (family == LOCAL && addr == host);
        if here && (num.is_empty() || num == want.as_bytes()) && name == b"MIT-MAGIC-COOKIE-1" {
            return Some(data.to_vec());
        }
    }
}

/// First message to the server: byte order, protocol 11.0, authorisation.
pub fn connect_request(cookie: Option<&[u8]>) -> Vec<u8> {
    let name: &[u8] = if cookie.is_some() { b"MIT-MAGIC-COOKIE-1" } else { b"" };
    let data = cookie.unwrap_or(b"");
    let mut r = vec![b'l', 0];
    for v in [11u16, 0, name.len() as u16, data.len() as u16, 0] {
        r.extend_from_slice(&v.to_le_bytes());
    }
    for f in [name, data] {
        r.extend_from_slice(f);
        r.resize(pad4(r.len()), 0);
    }
    r
}

#[derive(Debug, PartialEq)]
pub struct Setup {
    pub id_base: u32,
    /// Longest request, in bytes.
    pub max_request: usize,
    pub min_keycode: u8,
    pub max_keycode: u8,
    pub root: u32,
    pub depth: u8,
}

/// Parses the body of a successful connection reply (after its 8-byte
/// header). Requires what the renderer produces: 32-bit 0x00RRGGBB pixels.
pub fn parse_setup(b: &[u8]) -> Result<Setup, String> {
    let short = || "truncated X11 setup".to_string();
    if b.len() < 32 {
        return Err(short());
    }
    let vendor = u16_at(b, 16).ok_or_else(short)? as usize;
    let formats = b[21] as usize;
    if b[20] == 0 {
        return Err("the X server has no screens".into());
    }
    if b[22] != 0 {
        return Err("big-endian X11 images are not supported".into());
    }
    let fmt = 32 + pad4(vendor);
    let scr = fmt + 8 * formats;
    let screen = b.get(scr..scr + 40).ok_or_else(short)?;
    let root = u32_at(screen, 0).ok_or_else(short)?;
    let visual = u32_at(screen, 32).ok_or_else(short)?;
    let (depth, ndepths) = (screen[38], screen[39]);
    let bpp = b[fmt..scr].chunks_exact(8).find(|f| f[0] == depth).map(|f| f[1]);
    if bpp != Some(32) {
        return Err(format!("X11 screen depth {depth} is not stored as 32-bit pixels"));
    }
    // The root visual must be red in bits 16-23, green 8-15, blue 0-7.
    let mut i = scr + 40;
    let mut masks = None;
    for _ in 0..ndepths {
        let n = u16_at(b, i + 2).ok_or_else(short)? as usize;
        i += 8;
        for v in b.get(i..i + 24 * n).ok_or_else(short)?.chunks_exact(24) {
            if u32_at(v, 0) == Some(visual) {
                masks = Some([u32_at(v, 8), u32_at(v, 12), u32_at(v, 16)]);
            }
        }
        i += 24 * n;
    }
    if masks != Some([Some(0xFF_0000), Some(0xFF00), Some(0xFF)]) {
        return Err("the X11 screen does not use RGB 8-8-8 pixels".into());
    }
    Ok(Setup {
        id_base: u32_at(b, 4).ok_or_else(short)?,
        max_request: u16_at(b, 18).ok_or_else(short)? as usize * 4,
        min_keycode: b[26],
        max_keycode: b[27],
        root,
        depth,
    })
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Key { code: u8, down: bool, shift: bool, caps: bool },
    Button { button: u8, down: bool, x: i32, y: i32 },
    Motion { x: i32, y: i32 },
    Focus(bool),
    Resize(i32, i32),
    /// ClientMessage: the window manager asks to close (atom to compare).
    Message(u32),
    Destroyed,
    Error { code: u8, opcode: u8 },
    Other,
}

/// Size of the packet at the start of `b` (replies and generic events carry
/// extra data), once its 32-byte head has arrived.
pub fn packet_len(b: &[u8]) -> Option<usize> {
    if b.len() < 32 {
        return None;
    }
    let extra = if matches!(b[0] & 0x7F, 1 | 35) { u32_at(b, 4)? as usize * 4 } else { 0 };
    Some(32 + extra)
}

/// Decodes one 32-byte event.
pub fn parse_event(b: &[u8; 32]) -> Event {
    let i16_at = |i: usize| i16::from_le_bytes([b[i], b[i + 1]]) as i32;
    let state = u16::from_le_bytes([b[28], b[29]]);
    let code = b[0] & 0x7F; // the top bit marks events sent by other clients
    match code {
        0 => Event::Error { code: b[1], opcode: b[10] },
        2 | 3 => Event::Key { code: b[1], down: code == 2, shift: state & 1 != 0, caps: state & 2 != 0 },
        4 | 5 => Event::Button { button: b[1], down: code == 4, x: i16_at(24), y: i16_at(26) },
        6 => Event::Motion { x: i16_at(24), y: i16_at(26) },
        // Focus changes caused by grabs (modes 1 and 2) are temporary, and
        // detail 5 only says the pointer is over the window.
        9 | 10 if !matches!(b[8], 1 | 2) && b[1] != 5 => Event::Focus(code == 9),
        17 => Event::Destroyed,
        22 => Event::Resize(i16_at(20), i16_at(22)),
        33 => Event::Message(u32::from_le_bytes([b[12], b[13], b[14], b[15]])),
        _ => Event::Other,
    }
}

/// X keysym -> the virtual-key code the game uses (Windows numbering).
pub fn keysym_to_vk(sym: u32) -> Option<i32> {
    Some(match sym {
        0x61..=0x7A => sym as i32 - 32, // a..z
        0x41..=0x5A | 0x30..=0x39 => sym as i32,
        0x20 => keys::SPACE,
        0xFF0D | 0xFF8D => keys::ENTER, // Return, keypad Enter
        0xFF1B => keys::ESCAPE,
        0xFFE1 | 0xFFE2 => keys::SHIFT,
        0xFFE3 | 0xFFE4 => keys::CONTROL,
        0xFF51 => keys::LEFT,
        0xFF52 => keys::UP,
        0xFF53 => keys::RIGHT,
        0xFF54 => keys::DOWN,
        0xFFC0 => keys::F3,
        _ => return None,
    })
}

/// The character a keysym types, with the codes `take_chars` promises.
pub fn keysym_to_char(sym: u32) -> Option<char> {
    match sym {
        0xFF0D | 0xFF8D => Some('\r'),
        0xFF08 => Some('\u{8}'),
        0xFF1B => Some('\u{1b}'),
        0x20..=0x7E | 0xA0..=0xFF => char::from_u32(sym), // Latin-1
        0x0100_0000..=0x0110_FFFF => char::from_u32(sym - 0x0100_0000), // Unicode
        _ => None,
    }
}

/// Keysym of a key press, from the key's (plain, shifted) pair.
pub fn pick_keysym(plain: u32, shifted: u32, shift: bool, caps: bool) -> u32 {
    let letter = keysym_to_char(plain).filter(|c| c.is_alphabetic());
    if shift != (caps && letter.is_some()) {
        if shifted != 0 {
            return shifted;
        }
        // A single keysym stands for both cases of a letter.
        if let Some(u) = letter.and_then(|c| c.to_uppercase().next()) {
            return u as u32;
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_padded_and_measured() {
        // MapWindow: opcode 8, length 2, window.
        assert_eq!(Req::new(8, 0).u32(0x0102_0304).done(), [8, 0, 2, 0, 4, 3, 2, 1]);
        // InternAtom "abcde": name padded to 8 bytes.
        let r = Req::new(16, 0).u16(5).u16(0).bytes(b"abcde").done();
        assert_eq!(r, [16, 0, 4, 0, 5, 0, 0, 0, b'a', b'b', b'c', b'd', b'e', 0, 0, 0]);
        assert_eq!(Req::new(101, 0).u8(8).u8(248).u16(0).done(), [101, 0, 2, 0, 8, 248, 0, 0]);
    }

    #[test]
    fn displays_and_cookies() {
        assert_eq!(parse_display(":0"), Some(0));
        assert_eq!(parse_display(":99.0"), Some(99));
        assert_eq!(parse_display("unix:1"), Some(1));
        assert_eq!(parse_display("server:0"), None);
        assert_eq!(parse_display(""), None);
        let mut f: Vec<u8> = Vec::new();
        for (host, data) in [(&b"other"[..], &b"wrong"[..]), (b"pc", b"right")] {
            f.extend_from_slice(&256u16.to_be_bytes());
            for x in [host, b"0", b"MIT-MAGIC-COOKIE-1", data] {
                f.extend_from_slice(&(x.len() as u16).to_be_bytes());
                f.extend_from_slice(x);
            }
        }
        assert_eq!(find_cookie(&f, 0, b"pc").as_deref(), Some(&b"right"[..]));
        assert_eq!(find_cookie(&f, 1, b"pc"), None);
        assert_eq!(find_cookie(&f[..f.len() - 2], 0, b"pc"), None, "truncated");
        assert_eq!(connect_request(None), [b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(connect_request(Some(&[7; 16])).len(), 12 + 20 + 16);
    }

    fn setup_bytes(bpp: u8, red: u32) -> Vec<u8> {
        let mut b = vec![0u8; 32];
        b[4..8].copy_from_slice(&0x0020_0000u32.to_le_bytes());
        b[16] = 5; // vendor length
        b[18..20].copy_from_slice(&0xFFFFu16.to_le_bytes());
        (b[20], b[21], b[26], b[27]) = (1, 2, 8, 255);
        b.extend_from_slice(b"Xorg!\0\0\0");
        b.extend_from_slice(&[1, 1, 32, 0, 0, 0, 0, 0, 24, bpp, 32, 0, 0, 0, 0, 0]);
        let mut s = vec![0u8; 40];
        s[0..4].copy_from_slice(&0x123u32.to_le_bytes());
        s[32..36].copy_from_slice(&0x21u32.to_le_bytes());
        (s[38], s[39]) = (24, 1);
        b.extend(s);
        b.extend_from_slice(&[24, 0, 1, 0, 0, 0, 0, 0]);
        for v in [0x21u32, 4, red, 0xFF00, 0xFF, 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }

    #[test]
    fn setup_reply() {
        let full = setup_bytes(32, 0xFF_0000);
        let want = Setup { id_base: 0x20_0000, max_request: 262_140, min_keycode: 8, max_keycode: 255, root: 0x123, depth: 24 };
        assert_eq!(parse_setup(&full), Ok(want));
        assert!(parse_setup(&setup_bytes(16, 0xFF_0000)).is_err());
        assert!(parse_setup(&setup_bytes(32, 0xFF)).is_err(), "BGR");
        for n in 0..full.len() {
            assert!(parse_setup(&full[..n]).is_err(), "truncated at {n}");
        }
    }

    #[test]
    fn events() {
        let mut b = [0u8; 32];
        (b[0], b[1], b[28]) = (2, 25, 1);
        assert_eq!(parse_event(&b), Event::Key { code: 25, down: true, shift: true, caps: false });
        b[0] = 6;
        b[24..28].copy_from_slice(&[0x2C, 1, 0xFF, 0xFF]);
        assert_eq!(parse_event(&b), Event::Motion { x: 300, y: -1 });
        b[0] = 22;
        b[20..24].copy_from_slice(&[0, 5, 0xD0, 2]);
        assert_eq!(parse_event(&b), Event::Resize(1280, 720));
        b[0] = 9 | 0x80;
        b[1] = 0;
        assert_eq!(parse_event(&b), Event::Focus(true));
        b[8] = 1;
        assert_eq!(parse_event(&b), Event::Other, "focus change from a grab");
        assert_eq!(packet_len(&b[..31]), None);
        assert_eq!(packet_len(&b), Some(32));
        (b[0], b[4]) = (1, 3);
        assert_eq!(packet_len(&b), Some(44));
    }

    #[test]
    fn keyboard() {
        assert_eq!(keysym_to_vk(0x77), Some(keys::key(b'W')));
        assert_eq!(keysym_to_vk(0xFF53), Some(keys::RIGHT));
        let typed = |p, s, shift, caps| keysym_to_char(pick_keysym(p, s, shift, caps));
        assert_eq!(typed(0x61, 0x41, true, false), Some('A'));
        assert_eq!(typed(0x61, 0x41, true, true), Some('a'));
        assert_eq!(typed(0xF1, 0, true, false), Some('Ñ'));
        assert_eq!(typed(0x31, 0x21, false, true), Some('1'), "caps lock leaves digits alone");
        assert_eq!(typed(0xFF0D, 0, false, false), Some('\r'));
    }
}
