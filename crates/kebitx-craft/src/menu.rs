//! Pause menu and player settings (saved to `kebitx-craft.cfg` as plain
//! `key = value` lines; unknown or broken lines are ignored).

use crate::hud::{Canvas, text_width};

pub const SETTINGS_FILE: &str = "kebitx-craft.cfg";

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
        }
    }
}

pub const DISTANCES: [i32; 8] = [4, 6, 8, 10, 12, 16, 20, 24];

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
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        format!(
            "# Kebitx Craft settings\ndistance = {}\nclouds = {}\ngrading = {}\nvivid = {}\nvolume = {}\nsensitivity = {}\n",
            self.distance, self.clouds, self.grading, self.vivid, self.volume, self.sensitivity
        )
    }

    pub fn load() -> Settings {
        std::fs::read_to_string(SETTINGS_FILE)
            .map(|t| Settings::parse(&t))
            .unwrap_or_default()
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
enum Item {
    Resume,
    Distance,
    Vivid,
    Clouds,
    Grading,
    Volume,
    Sensitivity,
    Quit,
}

const ITEMS: [Item; 8] = [
    Item::Resume,
    Item::Distance,
    Item::Vivid,
    Item::Clouds,
    Item::Grading,
    Item::Volume,
    Item::Sensitivity,
    Item::Quit,
];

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

#[derive(Default)]
pub struct Menu {
    pub open: bool,
    sel: usize,
}

struct Layout {
    x: i32,
    y0: i32,
    w: i32,
    row: i32,
    s: i32,
}

fn layout(w: i32, h: i32) -> Layout {
    let s = if h >= 500 { 2 } else { 1 };
    let row = 14 * s;
    let bw = (w * 5 / 8).min(w - 16);
    let total = row * ITEMS.len() as i32;
    Layout {
        x: (w - bw) / 2,
        y0: (h - total) / 2 + 10 * s,
        w: bw,
        row,
        s,
    }
}

impl Menu {
    pub fn handle(&mut self, inp: &MenuInput, st: &mut Settings, fb: (i32, i32)) -> MenuAction {
        let l = layout(fb.0, fb.1);
        let mut activate = inp.enter;
        let mut step = (inp.right as i32) - (inp.left as i32);
        if let Some((cx, cy)) = inp.cursor {
            if cx >= l.x && cx < l.x + l.w && cy >= l.y0 {
                let i = ((cy - l.y0) / l.row) as usize;
                if i < ITEMS.len() {
                    self.sel = i;
                    if inp.click {
                        activate = true;
                        step = 1;
                    } else if inp.right_click {
                        step = -1;
                    }
                }
            }
        }
        if inp.up {
            self.sel = (self.sel + ITEMS.len() - 1) % ITEMS.len();
        }
        if inp.down {
            self.sel = (self.sel + 1) % ITEMS.len();
        }
        if activate && step == 0 {
            step = 1;
        }
        let item = ITEMS[self.sel];
        match item {
            Item::Resume if activate => return MenuAction::Resume,
            Item::Quit if activate => return MenuAction::Quit,
            Item::Resume | Item::Quit => return MenuAction::None,
            _ if step == 0 => return MenuAction::None,
            Item::Distance => {
                let i = DISTANCES
                    .iter()
                    .position(|&d| d >= st.distance)
                    .unwrap_or(DISTANCES.len() - 1) as i32;
                st.distance = DISTANCES[(i + step).rem_euclid(DISTANCES.len() as i32) as usize];
            }
            Item::Vivid => st.vivid = !st.vivid,
            Item::Clouds => st.clouds = !st.clouds,
            Item::Grading => st.grading = !st.grading,
            Item::Volume => st.volume = (st.volume as i32 + step).rem_euclid(11) as u8,
            Item::Sensitivity => {
                st.sensitivity = ((st.sensitivity as i32 - 1 + step).rem_euclid(10) + 1) as u8
            }
        }
        MenuAction::Changed
    }

    pub fn draw(&self, c: &mut Canvas, st: &Settings, online: bool) {
        let (w, h) = (c.w as i32, c.h as i32);
        let l = layout(w, h);
        c.shade(0, 0, w, h, 150);
        let title = if online {
            "MENU  (ONLINE: THE GAME KEEPS RUNNING)"
        } else {
            "PAUSED"
        };
        c.text(
            (w - text_width(title, l.s)) / 2,
            l.y0 - 22 * l.s,
            l.s,
            0xF0D060,
            title,
        );
        let onoff = |b: bool| if b { "ON" } else { "OFF" };
        for (i, item) in ITEMS.iter().enumerate() {
            let y = l.y0 + i as i32 * l.row;
            let sel = i == self.sel;
            c.shade(l.x, y, l.w, l.row - 2 * l.s, if sel { 200 } else { 120 });
            if sel {
                c.frame(l.x, y, l.w, l.row - 2 * l.s, 1, 0xF0D060);
            }
            let (label, value) = match item {
                Item::Resume => ("RESUME".to_string(), String::new()),
                Item::Distance => (
                    "VIEW DISTANCE".into(),
                    format!("< {} CHUNKS >", st.distance),
                ),
                Item::Vivid => ("VIVID VISUALS".into(), format!("< {} >", onoff(st.vivid))),
                Item::Clouds => ("CLOUDS".into(), format!("< {} >", onoff(st.clouds))),
                Item::Grading => ("COLOR GRADING".into(), format!("< {} >", onoff(st.grading))),
                Item::Volume => ("VOLUME".into(), format!("< {}% >", st.volume as u32 * 10)),
                Item::Sensitivity => (
                    "MOUSE SENSITIVITY".into(),
                    format!("< {} >", st.sensitivity),
                ),
                Item::Quit => ("SAVE AND QUIT".to_string(), String::new()),
            };
            let color = if sel { 0xFFFFFF } else { 0xC8C8C8 };
            let ty = y + (l.row - 2 * l.s - 7 * l.s) / 2;
            if value.is_empty() {
                c.text(
                    l.x + (l.w - text_width(&label, l.s)) / 2,
                    ty,
                    l.s,
                    color,
                    &label,
                );
            } else {
                c.text(l.x + 6 * l.s, ty, l.s, color, &label);
                c.text(
                    l.x + l.w - 6 * l.s - text_width(&value, l.s),
                    ty,
                    l.s,
                    color,
                    &value,
                );
            }
        }
        let help = "ARROWS / MOUSE  -  ENTER OR CLICK  -  ESC RESUMES";
        c.text(
            (w - text_width(help, 1)) / 2,
            l.y0 + ITEMS.len() as i32 * l.row + 8 * l.s,
            1,
            0xA0A0A0,
            help,
        );
    }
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
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
        let odd = Settings::parse(
            "distance = 999\nvolume=abc\nnonsense\n=\nclouds = off\nsensitivity = 0",
        );
        assert_eq!(
            odd,
            Settings {
                distance: 32,
                clouds: false,
                sensitivity: 1,
                ..Settings::default()
            }
        );
    }

    #[test]
    fn menu_keys_change_values_and_wrap() {
        let mut m = Menu { open: true, sel: 0 };
        let mut st = Settings::default();
        let fb = (960, 540);
        let press = |f: fn(&mut MenuInput)| {
            let mut i = MenuInput::default();
            f(&mut i);
            i
        };
        assert_eq!(
            m.handle(&press(|i| i.enter = true), &mut st, fb),
            MenuAction::Resume
        );
        m.handle(&press(|i| i.down = true), &mut st, fb); // view distance
        assert_eq!(
            m.handle(&press(|i| i.right = true), &mut st, fb),
            MenuAction::Changed
        );
        assert_eq!(st.distance, 10);
        m.handle(&press(|i| i.left = true), &mut st, fb);
        m.handle(&press(|i| i.left = true), &mut st, fb);
        assert_eq!(st.distance, 6);
        m.handle(&press(|i| i.down = true), &mut st, fb); // vivid
        m.handle(&press(|i| i.enter = true), &mut st, fb);
        assert!(st.vivid);
        for _ in 0..3 {
            m.handle(&press(|i| i.down = true), &mut st, fb); // clouds, grading, volume
        }
        for _ in 0..3 {
            m.handle(&press(|i| i.right = true), &mut st, fb);
        }
        assert_eq!(st.volume, 0, "8 -> 9 -> 10 -> wraps to 0");
        m.handle(&press(|i| i.up = true), &mut st, fb);
        m.handle(&press(|i| i.up = true), &mut st, fb); // clouds
        m.handle(&press(|i| i.enter = true), &mut st, fb);
        assert!(!st.clouds);
        m.handle(&press(|i| i.up = true), &mut st, fb);
        m.handle(&press(|i| i.up = true), &mut st, fb);
        m.handle(&press(|i| i.up = true), &mut st, fb);
        m.handle(&press(|i| i.up = true), &mut st, fb); // wraps to quit
        assert_eq!(
            m.handle(&press(|i| i.enter = true), &mut st, fb),
            MenuAction::Quit
        );
    }

    #[test]
    fn mouse_selects_the_row_under_the_cursor() {
        let mut m = Menu { open: true, sel: 0 };
        let mut st = Settings::default();
        let l = layout(960, 540);
        let at = |i: i32| Some((l.x + 10, l.y0 + i * l.row + 3));
        let click = |i: i32| MenuInput {
            cursor: at(i),
            click: true,
            ..MenuInput::default()
        };
        assert_eq!(
            m.handle(&click(4), &mut st, (960, 540)),
            MenuAction::Changed
        );
        assert!(!st.grading);
        assert_eq!(m.handle(&click(7), &mut st, (960, 540)), MenuAction::Quit);
        let hover = MenuInput {
            cursor: at(4),
            ..MenuInput::default()
        };
        m.handle(&hover, &mut st, (960, 540));
        assert_eq!(m.sel, 4);
    }
}
