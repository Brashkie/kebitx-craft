//! The part of the X11 core protocol Kebitx needs, as pure functions over
//! bytes: no socket here, so it is unit-tested on every system. Everything
//! is little-endian (we ask the server for it when connecting).

use kbx_native::blit::{Pack, pack_row};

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

/// `:0`, `unix:1.0`, `server:10`, `[::1]:0` -> host ("" = this machine,
/// through its Unix socket) and display number.
pub fn parse_display(s: &str) -> Option<(&str, u32)> {
    let (host, rest) = s.rsplit_once(':')?;
    let num: u32 = rest.split('.').next()?.parse().ok()?;
    let host = host.strip_prefix("tcp/").unwrap_or(host);
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    // Remote display N listens on TCP port 6000 + N.
    (num <= 59_535).then_some((if host == "unix" { "" } else { host }, num))
}

/// Address families of `.Xauthority` records.
pub const LOCAL: u16 = 256;
pub const INET: u16 = 0;
pub const INET6: u16 = 6;

/// The MIT-MAGIC-COOKIE-1 for a display in an `.Xauthority` file
/// (big-endian records: family, address, display number, name, data).
/// `at` is the address: a host name if the family is `LOCAL`, else raw bytes.
pub fn find_cookie(file: &[u8], display: u32, at: (u16, &[u8])) -> Option<Vec<u8>> {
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
        let here = family == WILD || (family, addr) == at;
        if here && (num.is_empty() || num == want.as_bytes()) && name == b"MIT-MAGIC-COOKIE-1" {
            return Some(data.to_vec());
        }
    }
}

/// First message to the server: byte order, protocol 11.0, authorisation.
pub fn connect_request(cookie: Option<&[u8]>) -> Vec<u8> {
    let name: &[u8] = if cookie.is_some() {
        b"MIT-MAGIC-COOKIE-1"
    } else {
        b""
    };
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
    pub visual: u32,
    /// The screen shows colours through a palette we must fill (`palette`).
    pub indexed: bool,
    pub pixels: Pixels,
}

/// How the screen stores a pixel.
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Pixels {
    /// 1 to 4.
    pub bytes: usize,
    /// Rows are padded to a multiple of this many bytes.
    pub pad: usize,
    pub big_endian: bool,
    /// Bits of red, green and blue.
    pub masks: [u32; 3],
}

impl Pixels {
    /// What the renderer produces: nothing to convert.
    pub fn is_native(&self) -> bool {
        self.bytes == 4 && !self.big_endian && self.masks == [0xFF_0000, 0xFF00, 0xFF]
    }

    /// Bytes of a row of `w` pixels.
    pub fn stride(&self, w: usize) -> usize {
        (w * self.bytes).next_multiple_of(self.pad)
    }

    /// Appends row `y` of an image (0x00RRGGBB) in the screen's format. With
    /// fewer than 8 bits a channel is dithered: a fixed 4x4 pattern stands in
    /// for the colours in between, and skies show no bands.
    pub fn pack(&self, y: usize, row: &[u32], out: &mut Vec<u8>) {
        const BAYER: [[u32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
        let mut p = Pack {
            right: [0; 3],
            left: [0; 3],
            mask: self.masks,
            dither: [0; 8],
            bytes: self.bytes as u32,
        };
        for (c, &m) in self.masks.iter().enumerate() {
            // The top bit of the channel: from `from` to `to`.
            let (n, from, to) = (m.count_ones(), 24 - 8 * c as u32, 32 - m.leading_zeros());
            (p.right[c], p.left[c]) = (from.saturating_sub(to), to.saturating_sub(from));
            // With more than 8 bits, below them come the neighbour's.
            p.mask[c] &= u32::MAX << to.saturating_sub(8);
            for (x, d) in p.dither.iter_mut().enumerate() {
                *d |= (BAYER[y % 4][x % 4] << (8 - n.min(8)) >> 4) << (from - 8);
            }
        }
        let at = out.len();
        out.resize(at + self.stride(row.len()), 0);
        let used = &mut out[at..][..row.len() * self.bytes];
        pack_row(used, row, &p);
        if self.big_endian {
            used.chunks_exact_mut(self.bytes).for_each(<[u8]>::reverse);
        }
    }
}

/// Parses the body of a successful connection reply (after its 8-byte
/// header). The screen may use any RGB layout, or a palette of 256 colours.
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
    let fmt = 32 + pad4(vendor);
    let scr = fmt + 8 * formats;
    let screen = b.get(scr..scr + 40).ok_or_else(short)?;
    let root = u32_at(screen, 0).ok_or_else(short)?;
    let visual = u32_at(screen, 32).ok_or_else(short)?;
    let (depth, ndepths) = (screen[38], screen[39]);
    let format = b[fmt..scr]
        .chunks_exact(8)
        .find(|f| f[0] == depth)
        .ok_or("the X11 screen has no pixel format")?;
    let (bpp, pad) = (format[1], format[2] as usize / 8);
    if !matches!(bpp, 8 | 16 | 24 | 32) || !matches!(pad, 1 | 2 | 4) {
        return Err(format!("X11 screen with {bpp} bits per pixel"));
    }
    let mut i = scr + 40;
    let mut found = None;
    for _ in 0..ndepths {
        let n = u16_at(b, i + 2).ok_or_else(short)? as usize;
        i += 8;
        for v in b.get(i..i + 24 * n).ok_or_else(short)?.chunks_exact(24) {
            if u32_at(v, 0) == Some(visual) {
                let mask = |at| u32_at(v, at).unwrap_or(0);
                found = Some((v[4], [mask(8), mask(12), mask(16)]));
            }
        }
        i += 24 * n;
    }
    // Visual classes: 2 grey scale and 3 pseudo colour have a palette that
    // can be written; 4 true colour and 5 direct colour have channels.
    let (indexed, masks) = match found {
        Some((2 | 3, _)) if bpp == 8 && depth == 8 => (true, RGB332),
        Some((4 | 5, m))
            if m.iter().all(|&m| {
                m != 0 && (m >> m.trailing_zeros()).wrapping_add(1).is_power_of_two()
            }) =>
        {
            (false, m)
        }
        _ => {
            return Err(
                "the X11 screen has neither RGB pixels nor a palette of 256 colours".into(),
            );
        }
    };
    Ok(Setup {
        id_base: u32_at(b, 4).ok_or_else(short)?,
        max_request: u16_at(b, 18).ok_or_else(short)? as usize * 4,
        min_keycode: b[26],
        max_keycode: b[27],
        root,
        depth,
        visual,
        indexed,
        pixels: Pixels {
            bytes: bpp as usize / 8,
            pad,
            big_endian: b[22] != 0,
            masks,
        },
    })
}

/// The layout of our palette on 256-colour screens: RRRGGGBB.
const RGB332: [u32; 3] = [0xE0, 0x1C, 0x03];

/// The body of StoreColors for that palette: pixel, 16-bit R, G, B, flags.
pub fn palette() -> Vec<u8> {
    let mut out = Vec::with_capacity(256 * 12);
    for i in 0..256u32 {
        out.extend_from_slice(&i.to_le_bytes());
        for (v, max) in [(i >> 5, 7), (i >> 2 & 7, 7), (i & 3, 3)] {
            out.extend_from_slice(&((v * 65535 / max) as u16).to_le_bytes());
        }
        out.extend_from_slice(&[7, 0]);
    }
    out
}

/// Modifiers of a key event.
#[derive(Debug, PartialEq, Clone, Copy, Default)]
pub struct Mods {
    pub shift: bool,
    pub caps: bool,
    pub altgr: bool,
    /// Second keyboard layout active.
    pub second: bool,
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Key {
        code: u8,
        down: bool,
        mods: Mods,
    },
    Button {
        button: u8,
        down: bool,
        x: i32,
        y: i32,
    },
    Motion {
        x: i32,
        y: i32,
    },
    Focus(bool),
    Resize(i32, i32),
    /// ClientMessage: the window manager asks to close (atom to compare).
    Message(u32),
    Destroyed,
    Error {
        code: u8,
        opcode: u8,
    },
    Other,
}

/// Size of the packet at the start of `b` (replies and generic events carry
/// extra data), once its 32-byte head has arrived.
pub fn packet_len(b: &[u8]) -> Option<usize> {
    if b.len() < 32 {
        return None;
    }
    let extra = if matches!(b[0] & 0x7F, 1 | 35) {
        u32_at(b, 4)? as usize * 4
    } else {
        0
    };
    Some(32 + extra)
}

/// Decodes one 32-byte event.
pub fn parse_event(b: &[u8; 32]) -> Event {
    let i16_at = |i: usize| i16::from_le_bytes([b[i], b[i + 1]]) as i32;
    let state = u16::from_le_bytes([b[28], b[29]]);
    let code = b[0] & 0x7F; // the top bit marks events sent by other clients
    match code {
        0 => Event::Error {
            code: b[1],
            opcode: b[10],
        },
        2 | 3 => {
            let mods = Mods {
                shift: state & 1 != 0,
                caps: state & 2 != 0,
                altgr: state & 0x80 != 0,
                second: state & 0x2000 != 0,
            };
            Event::Key {
                code: b[1],
                down: code == 2,
                mods,
            }
        }
        4 | 5 => Event::Button {
            button: b[1],
            down: code == 4,
            x: i16_at(24),
            y: i16_at(26),
        },
        6 => Event::Motion {
            x: i16_at(24),
            y: i16_at(26),
        },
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
        0xFFC2 => keys::F5,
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
        0x20AC => Some('€'),
        0x0100_0000..=0x0110_FFFF => char::from_u32(sym - 0x0100_0000), // Unicode
        _ => None,
    }
}

/// Dead keys (the accents that wait for a letter), from keysym 0xFE50 on:
/// the accent on its own, then (letter, composed) pairs.
const DEAD: [(char, &str); 13] = [
    ('`', "aàeèiìoòuùAÀEÈIÌOÒUÙnǹNǸ"),
    ('´', "aáeéiíoóuúyýAÁEÉIÍOÓUÚYÝcćCĆnńNŃsśSŚzźZŹlĺLĹrŕRŔ"),
    ('^', "aâeêiîoôuûAÂEÊIÎOÔUÛcĉCĈgĝGĜhĥHĤjĵJĴsŝSŜwŵWŴyŷYŶ"),
    ('~', "aãnñoõAÃNÑOÕiĩIĨuũUŨ"),
    ('¯', "aāAĀeēEĒiīIĪoōOŌuūUŪ"),
    ('˘', "aăAĂeĕEĔgğGĞiĭIĬoŏOŎuŭUŬ"),
    ('˙', "cċCĊeėEĖgġGĠIİzżZŻ"),
    ('¨', "aäeëiïoöuüyÿAÄEËIÏOÖUÜYŸ"),
    ('°', "aåAÅuůUŮ"),
    ('˝', "oőOŐuűUŰ"),
    ('ˇ', "cčCČdďDĎeěEĚnňNŇrřRŘsšSŠtťTŤzžZŽ"),
    ('¸', "cçCÇsşSŞtţTŢ"),
    ('˛', "aąAĄeęEĘiįIĮuųUŲ"),
];

/// Joins dead keys with the character typed after them.
#[derive(Default)]
pub struct Composer(Option<usize>);

impl Composer {
    /// The characters a key press adds to the text.
    pub fn press(&mut self, sym: u32) -> Vec<char> {
        if let Some(d) = sym
            .checked_sub(0xFE50)
            .map(|d| d as usize)
            .filter(|&d| d < DEAD.len())
        {
            // Two accents in a row: the first one stays as it is.
            return self.0.replace(d).map(|d| DEAD[d].0).into_iter().collect();
        }
        // Keys that type nothing (Shift...) leave the accent waiting.
        let Some(c) = keysym_to_char(sym) else {
            return Vec::new();
        };
        let Some((accent, pairs)) = self.0.take().map(|d| DEAD[d]) else {
            return vec![c];
        };
        let mut it = pairs.chars();
        while let (Some(letter), Some(composed)) = (it.next(), it.next()) {
            if letter == c {
                return vec![composed];
            }
        }
        match c {
            ' ' => vec![accent],
            c if c.is_control() => vec![c], // Backspace, Escape: the accent is dropped
            c => vec![accent, c],
        }
    }
}

/// Keysym of a key press. The server lists for every key: layout 1 (plain,
/// shifted), layout 2 (the same), and what AltGr gives in layouts 1 and 2.
pub fn pick_keysym(syms: &[u32], m: Mods) -> u32 {
    let pair = |i: usize| {
        (
            syms.get(i).copied().unwrap_or(0),
            syms.get(i + 1).copied().unwrap_or(0),
        )
    };
    let base = if m.second && pair(2) != (0, 0) { 2 } else { 0 };
    let (plain, shifted) = match pair(base + 4) {
        alt if m.altgr && alt.0 != 0 => alt,
        _ => pair(base),
    };
    let (shift, caps) = (m.shift, m.caps);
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
        assert_eq!(
            Req::new(8, 0).u32(0x0102_0304).done(),
            [8, 0, 2, 0, 4, 3, 2, 1]
        );
        // InternAtom "abcde": name padded to 8 bytes.
        let r = Req::new(16, 0).u16(5).u16(0).bytes(b"abcde").done();
        assert_eq!(
            r,
            [
                16, 0, 4, 0, 5, 0, 0, 0, b'a', b'b', b'c', b'd', b'e', 0, 0, 0
            ]
        );
        assert_eq!(
            Req::new(101, 0).u8(8).u8(248).u16(0).done(),
            [101, 0, 2, 0, 8, 248, 0, 0]
        );
    }

    #[test]
    fn displays_and_cookies() {
        assert_eq!(parse_display(":0"), Some(("", 0)));
        assert_eq!(parse_display(":99.0"), Some(("", 99)));
        assert_eq!(parse_display("unix:1"), Some(("", 1)));
        assert_eq!(parse_display("server:10.0"), Some(("server", 10)));
        assert_eq!(parse_display("[::1]:2"), Some(("::1", 2)));
        assert_eq!(parse_display("server:99999"), None);
        assert_eq!(parse_display(""), None);
        let mut f: Vec<u8> = Vec::new();
        for (host, data) in [(&b"other"[..], &b"wrong"[..]), (b"pc", b"right")] {
            f.extend_from_slice(&256u16.to_be_bytes());
            for x in [host, b"0", b"MIT-MAGIC-COOKIE-1", data] {
                f.extend_from_slice(&(x.len() as u16).to_be_bytes());
                f.extend_from_slice(x);
            }
        }
        assert_eq!(
            find_cookie(&f, 0, (LOCAL, b"pc")).as_deref(),
            Some(&b"right"[..])
        );
        assert_eq!(find_cookie(&f, 1, (LOCAL, b"pc")), None);
        assert_eq!(find_cookie(&f, 0, (INET, b"pc")), None);
        assert_eq!(find_cookie(&f, 0, (INET6, b"pc")), None);
        assert_eq!(
            find_cookie(&f[..f.len() - 2], 0, (LOCAL, b"pc")),
            None,
            "truncated"
        );
        assert_eq!(
            connect_request(None),
            [b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(connect_request(Some(&[7; 16])).len(), 12 + 20 + 16);
    }

    /// A screen with the given bits per pixel, visual class and masks.
    fn setup_bytes(depth: u8, bpp: u8, class: u32, masks: [u32; 3]) -> Vec<u8> {
        let mut b = vec![0u8; 32];
        b[4..8].copy_from_slice(&0x0020_0000u32.to_le_bytes());
        b[16] = 5; // vendor length
        b[18..20].copy_from_slice(&0xFFFFu16.to_le_bytes());
        (b[20], b[21], b[26], b[27]) = (1, 2, 8, 255);
        b.extend_from_slice(b"Xorg!\0\0\0");
        b.extend_from_slice(&[1, 1, 32, 0, 0, 0, 0, 0, depth, bpp, 32, 0, 0, 0, 0, 0]);
        let mut s = vec![0u8; 40];
        s[0..4].copy_from_slice(&0x123u32.to_le_bytes());
        s[32..36].copy_from_slice(&0x21u32.to_le_bytes());
        (s[38], s[39]) = (depth, 1);
        b.extend(s);
        b.extend_from_slice(&[depth, 0, 1, 0, 0, 0, 0, 0]);
        for v in [0x21u32, class, masks[0], masks[1], masks[2], 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }

    #[test]
    fn setup_reply() {
        const RGB: [u32; 3] = [0xFF_0000, 0xFF00, 0xFF];
        let full = setup_bytes(24, 32, 4, RGB);
        let pixels = Pixels {
            bytes: 4,
            pad: 4,
            big_endian: false,
            masks: RGB,
        };
        let want = Setup {
            id_base: 0x20_0000,
            max_request: 262_140,
            min_keycode: 8,
            max_keycode: 255,
            root: 0x123,
            depth: 24,
            visual: 0x21,
            indexed: false,
            pixels,
        };
        assert_eq!(parse_setup(&full), Ok(want));
        assert!(pixels.is_native());
        let packed = |depth, bpp, class, masks, row: &[u32]| {
            let s = parse_setup(&setup_bytes(depth, bpp, class, masks)).unwrap();
            let mut out = Vec::new();
            s.pixels.pack(0, row, &mut out);
            assert_eq!(out.len(), s.pixels.stride(row.len()));
            (s.indexed, out)
        };
        // 16 bits: RRRRRGGGGGGBBBBB, rows padded to 4 bytes.
        let p565 = packed(
            16,
            16,
            4,
            [0xF800, 0x7E0, 0x1F],
            &[0xFF_0000, 0x00_FF00, 0x80_80FF],
        )
        .1;
        assert_eq!(p565, [0x00, 0xF8, 0xE0, 0x07, 0x1F, 0x84, 0, 0]);
        // Dithering: a grey between two levels becomes a mix of both.
        let p565 = Pixels {
            bytes: 2,
            masks: [0xF800, 0x7E0, 0x1F],
            ..pixels
        };
        let mut out = Vec::new();
        (0..4).for_each(|y| p565.pack(y, &[0x0000_0004; 4], &mut out));
        assert_eq!(
            out.iter().map(|&b| b as u32).sum::<u32>(),
            8,
            "half of 16 pixels"
        );
        // 10 bits per channel, blue first.
        let deep = packed(30, 32, 4, [0x3FF, 0xF_FC00, 0x3FF0_0000], &[0xFF_0080]).1;
        assert_eq!(deep, (0x3FCu32 | 0x200 << 20).to_le_bytes());
        assert_eq!(
            packed(24, 24, 4, RGB, &[0x11_2233]).1,
            [0x33, 0x22, 0x11, 0]
        );
        assert_eq!(
            packed(8, 8, 3, [0; 3], &[0xFF_FFFF, 0xFF, 0]),
            (true, vec![255, 3, 0, 0])
        );
        let swapped = Pixels {
            big_endian: true,
            ..pixels
        };
        let mut out = Vec::new();
        swapped.pack(0, &[0x11_2233], &mut out);
        assert_eq!(out, [0, 0x11, 0x22, 0x33]);
        assert_eq!(palette().len(), 256 * 12);
        assert_eq!(
            palette()[255 * 12..],
            [255, 0, 0, 0, 255, 255, 255, 255, 255, 255, 7, 0]
        );
        assert!(
            parse_setup(&setup_bytes(4, 4, 3, [0; 3])).is_err(),
            "16 colours"
        );
        assert!(
            parse_setup(&setup_bytes(24, 32, 4, [0; 3])).is_err(),
            "no channels"
        );
        for n in 0..full.len() {
            assert!(parse_setup(&full[..n]).is_err(), "truncated at {n}");
        }
    }

    #[test]
    fn events() {
        let mut b = [0u8; 32];
        (b[0], b[1], b[28]) = (2, 25, 1);
        assert_eq!(
            parse_event(&b),
            Event::Key {
                code: 25,
                down: true,
                mods: Mods {
                    shift: true,
                    ..Mods::default()
                }
            }
        );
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
        let typed = |p, s, shift, caps| {
            keysym_to_char(pick_keysym(
                &[p, s],
                Mods {
                    shift,
                    caps,
                    ..Mods::default()
                },
            ))
        };
        assert_eq!(typed(0x61, 0x41, true, false), Some('A'));
        assert_eq!(typed(0x61, 0x41, true, true), Some('a'));
        assert_eq!(typed(0xF1, 0, true, false), Some('Ñ'));
        assert_eq!(
            typed(0x31, 0x21, false, true),
            Some('1'),
            "caps lock leaves digits alone"
        );
        assert_eq!(typed(0xFF0D, 0, false, false), Some('\r'));
        // The 2 of a Spanish keyboard, with a Russian second layout.
        let two = [0x32, 0x22, 0x0100_0432, 0x0100_0412, 0x40, 0xB2];
        let m = Mods::default();
        assert_eq!(
            pick_keysym(&two, Mods { altgr: true, ..m }),
            0x40,
            "AltGr+2 = @"
        );
        assert_eq!(
            pick_keysym(
                &two,
                Mods {
                    second: true,
                    shift: true,
                    ..m
                }
            ),
            0x0100_0412
        );
        assert_eq!(
            pick_keysym(
                &two[..2],
                Mods {
                    altgr: true,
                    second: true,
                    ..m
                }
            ),
            0x32
        );
    }

    #[test]
    fn dead_keys_compose() {
        let (grave, acute, tilde, diaeresis) = (0xFE50, 0xFE51, 0xFE53, 0xFE57);
        let typed = |syms: &[u32]| {
            let mut c = Composer::default();
            syms.iter().flat_map(|&s| c.press(s)).collect::<String>()
        };
        assert_eq!(
            typed(&[acute, 0x61, diaeresis, 0x75, acute, 0xFFE1, 0x45]),
            "áüÉ"
        );
        assert_eq!(typed(&[tilde, 0x6E, 0x6E, grave, 0x6F]), "ñnò");
        assert_eq!(
            typed(&[acute, 0x20, acute, acute, 0x69, acute, 0x78]),
            "´´í´x"
        );
        assert_eq!(
            typed(&[acute, 0xFF08, 0x61]),
            "\u{8}a",
            "Backspace drops the accent"
        );
        assert!(DEAD.iter().all(|(_, pairs)| pairs.chars().count() % 2 == 0));
    }
}
