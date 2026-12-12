//! Pause menu and player settings (saved to `kebitx-craft.cfg` as plain
//! `key = value` lines; unknown or broken lines are ignored).
//!
//! Three tabs (game, video, player) above the settings, the two buttons
//! below them, and a line that says what the chosen setting does. The player
//! tab shows the avatar as it will look.

use crate::entity::Look;
use crate::hud::{Canvas, text_width};
use kbx_render::Textures;
use kbx_render::texture::{Avatar, look};

pub const SETTINGS_FILE: &str = "kebitx-craft.cfg";

/// Where the camera is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum View {
    /// Through the eyes.
    #[default]
    First,
    /// Behind the player, who can be seen.
    Behind,
    /// In front, looking back at them.
    Front,
}

impl View {
    const ALL: [View; 3] = [View::First, View::Behind, View::Front];

    pub fn next(self) -> View {
        View::ALL[(self as usize + 1) % 3]
    }

    fn name(self) -> &'static str {
        ["FIRST PERSON", "BEHIND", "IN FRONT"][self as usize]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// View distance in chunks.
    pub distance: i32,
    pub clouds: bool,
    pub grading: bool,
    /// Modern lighting (see `kbx_render::vivid`).
    pub vivid: bool,
    /// 0..=10
    pub volume: u8,
    /// 1..=10
    pub sensitivity: u8,
    /// Vertical field of view, degrees.
    pub fov: u8,
    pub view: View,
    pub show_fps: bool,
    /// Moving the mouse up looks down.
    pub invert: bool,
    pub look: Look,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            distance: 8,
            clouds: true,
            grading: true,
            vivid: false,
            volume: 8,
            sensitivity: 5,
            fov: 70,
            view: View::First,
            show_fps: false,
            invert: false,
            look: Look::default(),
        }
    }
}

pub const DISTANCES: [i32; 8] = [4, 6, 8, 10, 12, 16, 20, 24];
pub const FOV: std::ops::RangeInclusive<u8> = 50..=100;

impl Settings {
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            let flag = |v: &str| matches!(v, "true" | "on" | "1");
            match k {
                "distance" => s.distance = v.parse().map_or(s.distance, |d: i32| d.clamp(2, 32)),
                "clouds" => s.clouds = flag(v),
                "grading" => s.grading = flag(v),
                "vivid" => s.vivid = flag(v),
                "volume" => s.volume = v.parse().map_or(s.volume, |x: u8| x.min(10)),
                "sensitivity" => {
                    s.sensitivity = v.parse().map_or(s.sensitivity, |x: u8| x.clamp(1, 10))
                }
                "fov" => {
                    s.fov = v
                        .parse()
                        .map_or(s.fov, |x: u8| x.clamp(*FOV.start(), *FOV.end()))
                }
                "camera" => {
                    s.view = View::ALL
                        .into_iter()
                        .find(|w| w.name().to_lowercase().replace(' ', "_") == v)
                        .unwrap_or_default()
                }
                "fps" => s.show_fps = flag(v),
                "invert" => s.invert = flag(v),
                "look" => {
                    let n: Vec<u8> = v
                        .split_whitespace()
                        .filter_map(|x| x.parse().ok())
                        .collect();
                    if let [a, b, c, d, e] = n[..] {
                        s.look = Look::from_bytes([a, b, c, d, e]);
                    }
                }
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        let l = self.look.to_bytes();
        format!(
            "# Kebitx Craft settings\ndistance = {}\nclouds = {}\ngrading = {}\nvivid = {}\nvolume = {}\nsensitivity = {}\nfov = {}\ncamera = {}\nfps = {}\ninvert = {}\nlook = {} {} {} {} {}\n",
            self.distance,
            self.clouds,
            self.grading,
            self.vivid,
            self.volume,
            self.sensitivity,
            self.fov,
            self.view.name().to_lowercase().replace(' ', "_"),
            self.show_fps,
            self.invert,
            l[0],
            l[1],
            l[2],
            l[3],
            l[4]
        )
    }

    /// The saved settings; the first time, with a look of its own.
    pub fn load() -> Settings {
        std::fs::read_to_string(SETTINGS_FILE)
            .map(|t| Settings::parse(&t))
            .unwrap_or_else(|_| {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.subsec_nanos() ^ d.as_secs() as u32);
                Settings {
                    look: Look::from_seed(now),
                    ..Settings::default()
                }
            })
    }

    pub fn save(&self) {
        if let Err(e) = std::fs::write(SETTINGS_FILE, self.to_text()) {
            eprintln!("warning: cannot save {SETTINGS_FILE}: {e}");
        }
    }

    /// Mouse look radians per pixel.
    pub fn mouse_scale(&self) -> f32 {
        0.0005 * self.sensitivity as f32
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Game,
    Video,
    Player,
}

const TABS: [(Tab, &str); 3] = [
    (Tab::Game, "GAME"),
    (Tab::Video, "VIDEO"),
    (Tab::Player, "PLAYER"),
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Item {
    Distance,
    View,
    Sensitivity,
    Invert,
    Volume,
    Fps,
    Vivid,
    Fov,
    Clouds,
    Grading,
    /// A part of the look: skin, hair, jacket, scarf, trousers.
    Part(usize),
    Random,
}

fn items(tab: Tab) -> &'static [Item] {
    match tab {
        Tab::Game => &[
            Item::Distance,
            Item::View,
            Item::Sensitivity,
            Item::Invert,
            Item::Volume,
            Item::Fps,
        ],
        Tab::Video => &[Item::Vivid, Item::Fov, Item::Clouds, Item::Grading],
        Tab::Player => &[
            Item::Part(0),
            Item::Part(1),
            Item::Part(2),
            Item::Part(3),
            Item::Part(4),
            Item::Random,
        ],
    }
}

const PARTS: [&str; 5] = ["SKIN", "HAIR", "JACKET", "SCARF", "TROUSERS"];

/// What a setting looks like: a switch, a bar, or a choice between names.
enum Value {
    Switch(bool),
    /// Position 0..=1, and what it says.
    Bar(f32, String),
    Choice(String),
    Swatch(u32, String),
    Action,
}

impl Item {
    fn label(self) -> &'static str {
        match self {
            Item::Distance => "VIEW DISTANCE",
            Item::View => "CAMERA",
            Item::Sensitivity => "MOUSE SENSITIVITY",
            Item::Invert => "INVERT MOUSE",
            Item::Volume => "VOLUME",
            Item::Fps => "SHOW FPS",
            Item::Vivid => "VIVID VISUALS",
            Item::Fov => "FIELD OF VIEW",
            Item::Clouds => "CLOUDS",
            Item::Grading => "COLOR GRADING",
            Item::Part(k) => PARTS[k],
            Item::Random => "SURPRISE ME",
        }
    }

    fn help(self) -> &'static str {
        match self {
            Item::Distance => "HOW FAR THE WORLD IS DRAWN. FARTHER COSTS FRAMES",
            Item::View => "SEE THROUGH YOUR EYES, OR YOURSELF FROM BEHIND OR IN FRONT  (F5)",
            Item::Sensitivity => "HOW FAST THE VIEW TURNS WITH THE MOUSE",
            Item::Invert => "MOVING THE MOUSE UP LOOKS DOWN",
            Item::Volume => "ALL THE SOUNDS OF THE GAME",
            Item::Fps => "FRAMES PER SECOND IN A CORNER",
            Item::Vivid => "SHADOWS, MOVING LIGHTS AND REFLECTIONS. NEEDS AVX2  (L)",
            Item::Fov => "HOW WIDE YOU SEE, IN DEGREES FROM TOP TO BOTTOM",
            Item::Clouds => "THE LAYER OF CLOUDS THAT MOVES WITH THE WIND",
            Item::Grading => "WARM LIGHTS, COOL SHADOWS: LIKE A FILM  (G)",
            Item::Part(_) => "OTHER PLAYERS SEE YOU LIKE THIS ONLINE",
            Item::Random => "A WHOLE NEW LOOK",
        }
    }

    fn value(self, st: &Settings) -> Value {
        let l = st.look.to_bytes();
        match self {
            Item::Distance => Value::Choice(format!("{} CHUNKS", st.distance)),
            Item::View => Value::Choice(st.view.name().into()),
            Item::Sensitivity => Value::Bar(
                (st.sensitivity - 1) as f32 / 9.0,
                st.sensitivity.to_string(),
            ),
            Item::Invert => Value::Switch(st.invert),
            Item::Volume => Value::Bar(
                st.volume as f32 / 10.0,
                format!("{}%", st.volume as u32 * 10),
            ),
            Item::Fps => Value::Switch(st.show_fps),
            Item::Vivid => Value::Switch(st.vivid),
            Item::Fov => Value::Bar(
                (st.fov - FOV.start()) as f32 / (FOV.end() - FOV.start()) as f32,
                format!("{}", st.fov),
            ),
            Item::Clouds => Value::Switch(st.clouds),
            Item::Grading => Value::Switch(st.grading),
            Item::Part(k) => {
                let c = [
                    &look::SKINS[..],
                    &look::HAIRS,
                    &look::JACKETS,
                    &look::SCARVES,
                    &look::TROUSERS,
                ][k][l[k] as usize];
                Value::Swatch(
                    ((c.0 as u32) << 16) | ((c.1 as u32) << 8) | c.2 as u32,
                    format!("{} / {}", l[k] + 1, look::COUNTS[k]),
                )
            }
            Item::Random => Value::Action,
        }
    }

    /// Moves the setting `step` places (any sign); a bar can also be set to
    /// a point `at` 0..=1.
    fn change(self, st: &mut Settings, step: i32, at: Option<f32>) {
        let wrap = |v: i32, n: i32| v.rem_euclid(n);
        let bar = |lo: i32, hi: i32, v: i32| match at {
            Some(t) => lo + ((hi - lo) as f32 * t).round() as i32,
            None => (v + step).clamp(lo, hi),
        };
        match self {
            Item::Distance => {
                let i = DISTANCES
                    .iter()
                    .position(|&d| d >= st.distance)
                    .unwrap_or(DISTANCES.len() - 1) as i32;
                st.distance = DISTANCES[wrap(i + step, DISTANCES.len() as i32) as usize];
            }
            Item::View => st.view = View::ALL[wrap(st.view as i32 + step, 3) as usize],
            Item::Sensitivity => st.sensitivity = bar(1, 10, st.sensitivity as i32) as u8,
            Item::Invert => st.invert = !st.invert,
            Item::Volume => st.volume = bar(0, 10, st.volume as i32) as u8,
            Item::Fps => st.show_fps = !st.show_fps,
            Item::Vivid => st.vivid = !st.vivid,
            Item::Fov => {
                let (lo, hi) = (*FOV.start() as i32 / 5, *FOV.end() as i32 / 5);
                st.fov = (bar(lo, hi, st.fov as i32 / 5) * 5) as u8;
            }
            Item::Clouds => st.clouds = !st.clouds,
            Item::Grading => st.grading = !st.grading,
            Item::Part(k) => {
                let mut l = st.look.to_bytes();
                l[k] = wrap(l[k] as i32 + step, look::COUNTS[k] as i32) as u8;
                st.look = Look::from_bytes(l);
            }
            Item::Random => {
                let seed = st.look.to_bytes().iter().fold(step as u32 ^ 0x51, |h, &b| {
                    h.wrapping_mul(31).wrapping_add(b as u32 + 1)
                });
                let mut next = Look::from_seed(seed);
                // Always another one.
                if next == st.look {
                    next = Look::from_seed(seed ^ 0xBEEF);
                }
                st.look = next;
            }
        }
    }
}

/// One frame of menu input.
#[derive(Default)]
pub struct MenuInput {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub enter: bool,
    /// Cursor in framebuffer pixels, and clicks this frame.
    pub cursor: Option<(i32, i32)>,
    pub click: bool,
    pub right_click: bool,
}

#[derive(Debug, PartialEq)]
pub enum MenuAction {
    None,
    Changed,
    Resume,
    Quit,
}

/// Rows: the tabs, the settings of the open tab, the buttons.
#[derive(Default)]
pub struct Menu {
    pub open: bool,
    tab: usize,
    row: usize,
    /// On the buttons row: 0 resume, 1 save and quit.
    button: usize,
}

struct Layout {
    s: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    row: i32,
    /// Top of the first setting, of the buttons.
    rows_y: i32,
    buttons_y: i32,
    /// Where the settings end on the right (the avatar is beyond).
    list_w: i32,
}

const MAX_ROWS: i32 = 6;

fn layout(w: i32, h: i32) -> Layout {
    let s = if h >= 500 { 2 } else { 1 };
    let row = 15 * s;
    let pw = (w * 3 / 4).min(w - 16).max(200);
    // Title, tabs, the rows, the help line, the buttons.
    let ph = 30 * s + row + 6 * s + MAX_ROWS * row + 8 * s + row + 8 * s;
    let (x, y) = ((w - pw) / 2, ((h - ph) / 2).max(4));
    let rows_y = y + 30 * s + row + 6 * s;
    Layout {
        s,
        x,
        y,
        w: pw,
        h: ph,
        row,
        rows_y,
        buttons_y: rows_y + MAX_ROWS * row + 8 * s,
        list_w: pw,
    }
}

const GOLD: u32 = 0xF0C850;

impl Menu {
    /// Opens on the player tab (for the menu demo).
    pub fn show_player(&mut self) {
        self.tab = 2;
    }

    fn tab(&self) -> Tab {
        TABS[self.tab].0
    }

    /// Number of rows: tabs, settings, buttons.
    fn rows(&self) -> usize {
        items(self.tab()).len() + 2
    }

    fn list_w(&self, l: &Layout) -> i32 {
        if self.tab() == Tab::Player {
            l.w * 3 / 5
        } else {
            l.list_w
        }
    }

    pub fn handle(&mut self, inp: &MenuInput, st: &mut Settings, fb: (i32, i32)) -> MenuAction {
        let l = layout(fb.0, fb.1);
        let mut step = (inp.right as i32) - (inp.left as i32);
        let mut activate = inp.enter;
        let mut at = None;
        // The mouse picks the row under it, and the tab or button.
        if let Some((cx, cy)) = inp.cursor {
            let inside = cx >= l.x && cx < l.x + l.w;
            let tab_w = l.w / TABS.len() as i32;
            if inside && cy >= l.y + 30 * l.s && cy < l.y + 30 * l.s + l.row {
                let t = (((cx - l.x) / tab_w) as usize).min(TABS.len() - 1);
                self.row = 0;
                if inp.click && t != self.tab {
                    self.tab = t;
                    return MenuAction::Changed;
                }
            } else if inside
                && cy >= l.rows_y
                && cy < l.rows_y + items(self.tab()).len() as i32 * l.row
                && cx < l.x + self.list_w(&l)
            {
                self.row = 1 + ((cy - l.rows_y) / l.row) as usize;
                let (bx, bw) = self.bar_span(&l);
                if inp.click || inp.right_click {
                    step = if inp.right_click { -1 } else { 1 };
                    if cx >= bx && cx < bx + bw {
                        at = Some(((cx - bx) as f32 / (bw - 1).max(1) as f32).clamp(0.0, 1.0));
                    }
                }
            } else if inside && cy >= l.buttons_y && cy < l.buttons_y + l.row {
                self.row = self.rows() - 1;
                self.button = ((cx - l.x) * 2 / l.w).clamp(0, 1) as usize;
                activate |= inp.click;
            }
        }
        let n = self.rows();
        if inp.up {
            self.row = (self.row + n - 1) % n;
        }
        if inp.down {
            self.row = (self.row + 1) % n;
        }
        self.row = self.row.min(n - 1);
        if self.row == 0 {
            if step != 0 {
                self.tab = (self.tab as i32 + step).rem_euclid(TABS.len() as i32) as usize;
                return MenuAction::Changed;
            }
            return MenuAction::None;
        }
        if self.row == n - 1 {
            if step != 0 {
                self.button = (self.button as i32 + step).rem_euclid(2) as usize;
            }
            return match (activate, self.button) {
                (true, 0) => MenuAction::Resume,
                (true, _) => MenuAction::Quit,
                _ => MenuAction::None,
            };
        }
        if activate && step == 0 {
            step = 1;
        }
        if step == 0 && at.is_none() {
            return MenuAction::None;
        }
        items(self.tab())[self.row - 1].change(st, step, at);
        MenuAction::Changed
    }

    /// Where the bars and switches of the settings are drawn (x, width).
    fn bar_span(&self, l: &Layout) -> (i32, i32) {
        let lw = self.list_w(l);
        let bw = (lw * 2 / 5).min(150 * l.s);
        (l.x + lw - 10 * l.s - bw, bw)
    }

    pub fn draw(&self, c: &mut Canvas, st: &Settings, online: bool, textures: &Textures) {
        let (w, h) = (c.w as i32, c.h as i32);
        let l = layout(w, h);
        let s = l.s;
        c.shade(0, 0, w, h, 120);
        // The panel: dark glass with a gold edge.
        c.tint(l.x, l.y, l.w, l.h, 0x0C1018, 200);
        c.frame(l.x, l.y, l.w, l.h, 1, 0x806A30);
        c.fill(l.x, l.y, l.w, 2 * s, GOLD);
        let title = "KEBITX CRAFT";
        c.text(l.x + 10 * s, l.y + 8 * s, 2 * s, GOLD, title);
        let sub = if online {
            "ONLINE: THE GAME GOES ON"
        } else {
            "PAUSED"
        };
        c.text(
            l.x + l.w - 10 * s - text_width(sub, s),
            l.y + 14 * s,
            s,
            0xA8B0C0,
            sub,
        );

        // Tabs.
        let ty = l.y + 30 * s;
        let tab_w = l.w / TABS.len() as i32;
        for (i, (_, name)) in TABS.iter().enumerate() {
            let x = l.x + i as i32 * tab_w;
            let (open, focus) = (i == self.tab, self.row == 0 && i == self.tab);
            c.tint(
                x + 2 * s,
                ty,
                tab_w - 4 * s,
                l.row - 2 * s,
                if open { 0x2A3448 } else { 0x141A26 },
                220,
            );
            if open {
                c.fill(x + 2 * s, ty + l.row - 4 * s, tab_w - 4 * s, 2 * s, GOLD);
            }
            if focus {
                c.frame(x + 2 * s, ty, tab_w - 4 * s, l.row - 2 * s, 1, GOLD);
            }
            let color = if open { 0xFFFFFF } else { 0x9098A8 };
            c.text(
                x + (tab_w - text_width(name, s)) / 2,
                ty + (l.row - 2 * s - 7 * s) / 2,
                s,
                color,
                name,
            );
        }

        // Settings.
        let lw = self.list_w(&l);
        let (bx, bw) = self.bar_span(&l);
        for (i, item) in items(self.tab()).iter().enumerate() {
            let y = l.rows_y + i as i32 * l.row;
            let sel = self.row == i + 1;
            let rh = l.row - 3 * s;
            c.tint(
                l.x + 8 * s,
                y,
                lw - 16 * s,
                rh,
                if sel { 0x334058 } else { 0x182030 },
                200,
            );
            if sel {
                c.fill(l.x + 8 * s, y, 2 * s, rh, GOLD);
            }
            let ty = y + (rh - 7 * s) / 2;
            let color = if sel { 0xFFFFFF } else { 0xC8CCD4 };
            c.text(l.x + 16 * s, ty, s, color, item.label());
            match item.value(st) {
                Value::Switch(on) => {
                    let (sw, sh) = (22 * s, rh - 4 * s);
                    let sx = bx + bw - sw;
                    c.tint(
                        sx,
                        y + 2 * s,
                        sw,
                        sh,
                        if on { 0x3C9050 } else { 0x40444C },
                        230,
                    );
                    let knob = if on { sx + sw - sh } else { sx };
                    c.fill(
                        knob + s,
                        y + 3 * s,
                        sh - 2 * s,
                        sh - 2 * s,
                        if on { 0xF0F4F0 } else { 0xA0A4AC },
                    );
                    let t = if on { "ON" } else { "OFF" };
                    c.text(sx - 6 * s - text_width(t, s), ty, s, color, t);
                }
                Value::Bar(t, text) => {
                    // The same room for every number: the bars line up.
                    let tw = text_width(&text, s);
                    let (gx, gw) = (bx, bw - text_width("100%", s) - 8 * s);
                    let gy = y + rh / 2 - s;
                    c.fill(gx, gy, gw, 2 * s, 0x50586A);
                    c.fill(gx, gy, (gw as f32 * t) as i32, 2 * s, GOLD);
                    let kx = gx + ((gw - 4 * s) as f32 * t) as i32;
                    c.fill(
                        kx,
                        y + 2 * s,
                        4 * s,
                        rh - 4 * s,
                        if sel { 0xFFFFFF } else { 0xD8D8D8 },
                    );
                    c.text(bx + bw - tw, ty, s, color, &text);
                }
                Value::Choice(text) => {
                    let v = format!("< {text} >");
                    c.text(bx + bw - text_width(&v, s), ty, s, color, &v);
                }
                Value::Swatch(rgb, text) => {
                    let v = format!("< {text} >");
                    let vw = text_width(&v, s);
                    c.text(bx + bw - vw, ty, s, color, &v);
                    let sz = rh - 4 * s;
                    c.fill(bx + bw - vw - 8 * s - sz, y + 2 * s, sz, sz, rgb);
                    c.frame(bx + bw - vw - 8 * s - sz, y + 2 * s, sz, sz, 1, 0x101010);
                }
                Value::Action => {
                    let v = "ENTER";
                    c.text(bx + bw - text_width(v, s), ty, s, 0x9098A8, v);
                }
            }
        }
        if self.tab() == Tab::Player {
            let (ax, aw) = (l.x + lw, l.w - lw);
            preview(
                c,
                textures,
                st.look,
                ax + aw / 2,
                l.buttons_y - 14 * s,
                (l.buttons_y - 14 * s - l.rows_y + 2 * s) as f32 / 1.95,
            );
        }

        // What the chosen setting does.
        let help = match self.row {
            0 => "LEFT AND RIGHT CHANGE THE TAB",
            r if r == self.rows() - 1 => "ESC ALSO RESUMES",
            r => items(self.tab())[r - 1].help(),
        };
        c.text(
            l.x + (l.w - text_width(help, 1)) / 2,
            l.buttons_y - 7 * s + s,
            1,
            0x98A0B0,
            help,
        );

        // Buttons.
        for (i, name) in ["RESUME", "SAVE AND QUIT"].iter().enumerate() {
            let bw = l.w / 2 - 12 * s;
            let x = l.x + 8 * s + i as i32 * (bw + 8 * s);
            let focus = self.row == self.rows() - 1 && self.button == i;
            c.tint(
                x,
                l.buttons_y,
                bw,
                l.row,
                if focus { 0x5A4818 } else { 0x202838 },
                230,
            );
            c.frame(
                x,
                l.buttons_y,
                bw,
                l.row,
                1,
                if focus { GOLD } else { 0x384050 },
            );
            c.text(
                x + (bw - text_width(name, s)) / 2,
                l.buttons_y + (l.row - 7 * s) / 2,
                s,
                if focus { 0xFFFFFF } else { 0xC8CCD4 },
                name,
            );
        }
        let keys = "ARROWS OR MOUSE  -  ENTER OR CLICK  -  RIGHT CLICK GOES BACK";
        c.text(
            (w - text_width(keys, 1)) / 2,
            l.y + l.h + 4 * s,
            1,
            0x8890A0,
            keys,
        );
    }
}

/// The avatar from the front, `scale` pixels per block, feet at (cx, base):
/// the same parts and textures as in the world.
fn preview(c: &mut Canvas, textures: &Textures, look: Look, cx: i32, base: i32, scale: f32) {
    let k = scale;
    // Rectangles in blocks: centre x, bottom y, width, height, texture.
    let r = |c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, t: Avatar| {
        let (px, py) = (
            (cx as f32 + (x - w / 2.0) * k) as i32,
            (base as f32 - (y + h) * k) as i32,
        );
        let (pw, ph) = ((w * k).round() as i32, (h * k).round() as i32);
        c.texture(px, py, pw, ph, textures, t.index() as usize);
    };
    c.tint(
        cx - (0.45 * k) as i32,
        base - (0.03 * k) as i32,
        (0.9 * k) as i32,
        (0.06 * k).max(2.0) as i32,
        0x000000,
        120,
    );
    for x in [-0.12f32, 0.12] {
        r(c, x, 0.18, 0.23, 0.62, Avatar::Trousers(look.trousers));
        r(c, x, 0.0, 0.26, 0.20, Avatar::Boots);
        r(c, x * 2.8, 0.86, 0.19, 0.48, Avatar::Sleeve(look.jacket));
        r(c, x * 2.8, 0.715, 0.17, 0.15, Avatar::Skin(look.skin));
    }
    r(c, 0.0, 0.83, 0.48, 0.54, Avatar::JacketFront(look.jacket));
    r(c, 0.0, 0.765, 0.50, 0.09, Avatar::Belt);
    r(c, 0.0, 1.33, 0.40, 0.12, Avatar::Scarf(look.scarf));
    r(c, 0.11, 1.07, 0.11, 0.30, Avatar::Scarf(look.scarf));
    r(c, 0.0, 1.42, 0.48, 0.48, Avatar::Face(look.skin));
    for x in [-0.2f32, 0.2] {
        r(c, x, 1.66, 0.12, 0.18, Avatar::Hair(look.hair));
    }
    r(c, 0.0, 1.79, 0.49, 0.08, Avatar::Hair(look.hair));
    r(c, 0.0, 1.83, 0.51, 0.10, Avatar::Hair(look.hair));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_and_tolerate_garbage() {
        let s = Settings {
            distance: 16,
            clouds: false,
            grading: true,
            vivid: true,
            volume: 3,
            sensitivity: 9,
            fov: 85,
            view: View::Behind,
            show_fps: true,
            invert: true,
            look: Look::from_bytes([2, 3, 4, 5, 1]),
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
        let odd = Settings::parse(
            "distance = 999\nvolume=abc\nnonsense\n=\nclouds = off\nsensitivity = 0\nfov = 7\nlook = 99 1\ncamera = upside_down",
        );
        assert_eq!(
            odd,
            Settings {
                distance: 32,
                clouds: false,
                sensitivity: 1,
                fov: 50,
                ..Settings::default()
            }
        );
        assert_eq!(
            Settings::parse("look = 99 99 99 99 99").look.to_bytes(),
            look::COUNTS.map(|n| n - 1),
            "clamped"
        );
    }

    fn press(f: fn(&mut MenuInput)) -> MenuInput {
        let mut i = MenuInput::default();
        f(&mut i);
        i
    }

    #[test]
    fn keys_move_through_tabs_settings_and_buttons() {
        let mut m = Menu {
            open: true,
            ..Menu::default()
        };
        let mut st = Settings::default();
        let fb = (960, 540);
        // Down from the tabs: view distance.
        m.handle(&press(|i| i.down = true), &mut st, fb);
        assert_eq!(
            m.handle(&press(|i| i.right = true), &mut st, fb),
            MenuAction::Changed
        );
        assert_eq!(st.distance, 10);
        m.handle(&press(|i| i.left = true), &mut st, fb);
        m.handle(&press(|i| i.left = true), &mut st, fb);
        assert_eq!(st.distance, 6);
        // Camera, then volume: a bar stops at its ends.
        m.handle(&press(|i| i.down = true), &mut st, fb);
        m.handle(&press(|i| i.enter = true), &mut st, fb);
        assert_eq!(st.view, View::Behind);
        for _ in 0..3 {
            m.handle(&press(|i| i.down = true), &mut st, fb);
        }
        for _ in 0..5 {
            m.handle(&press(|i| i.right = true), &mut st, fb);
        }
        assert_eq!(st.volume, 10);
        // Up past the tabs wraps to the buttons: resume, then save and quit.
        for _ in 0..5 {
            m.handle(&press(|i| i.up = true), &mut st, fb);
        }
        m.handle(&press(|i| i.up = true), &mut st, fb);
        assert_eq!(
            m.handle(&press(|i| i.enter = true), &mut st, fb),
            MenuAction::Resume
        );
        m.handle(&press(|i| i.right = true), &mut st, fb);
        assert_eq!(
            m.handle(&press(|i| i.enter = true), &mut st, fb),
            MenuAction::Quit
        );
        // The tabs: video has the field of view.
        m.handle(&press(|i| i.down = true), &mut st, fb);
        m.handle(&press(|i| i.right = true), &mut st, fb);
        assert_eq!(m.tab(), Tab::Video);
        m.handle(&press(|i| i.down = true), &mut st, fb);
        m.handle(&press(|i| i.down = true), &mut st, fb);
        m.handle(&press(|i| i.right = true), &mut st, fb);
        assert_eq!(st.fov, 75);
    }

    #[test]
    fn the_mouse_picks_tabs_rows_bars_and_buttons() {
        let mut m = Menu {
            open: true,
            ..Menu::default()
        };
        let mut st = Settings::default();
        let fb = (960, 540);
        let l = layout(960, 540);
        let click = |x: i32, y: i32| MenuInput {
            cursor: Some((x, y)),
            click: true,
            ..MenuInput::default()
        };
        // The player tab, then the third part (jacket) goes to the next colour.
        let tab_w = l.w / 3;
        assert_eq!(
            m.handle(&click(l.x + tab_w * 2 + 5, l.y + 30 * l.s + 3), &mut st, fb),
            MenuAction::Changed
        );
        assert_eq!(m.tab(), Tab::Player);
        let before = st.look.jacket;
        m.handle(&click(l.x + 20, l.rows_y + 2 * l.row + 3), &mut st, fb);
        assert_eq!(st.look.jacket, (before + 1) % look::COUNTS[2]);
        // Video: a click on the far end of the field-of-view bar sets it there.
        m.handle(&click(l.x + tab_w + 5, l.y + 30 * l.s + 3), &mut st, fb);
        let (bx, bw) = m.bar_span(&l);
        m.handle(&click(bx + bw - 1, l.rows_y + l.row + 3), &mut st, fb);
        assert_eq!(st.fov, *FOV.end());
        m.handle(&click(bx, l.rows_y + l.row + 3), &mut st, fb);
        assert_eq!(st.fov, *FOV.start());
        // The right button.
        assert_eq!(
            m.handle(&click(l.x + l.w - 20, l.buttons_y + 3), &mut st, fb),
            MenuAction::Quit
        );
    }
}
