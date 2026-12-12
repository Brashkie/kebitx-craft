//! `level.dat`: world settings, player state and inventory, as plain
//! `key=value` text (easy to read, diff and repair by hand).

use std::path::Path;

use kbx_voxel::custom::Palette;

use crate::inventory::{Inventory, SLOTS, Stack};

pub const FILE: &str = "level.dat";
/// Which id each block of an add-on has in this world.
pub const PALETTE: &str = "blocks.txt";

pub fn load_palette(dir: &Path) -> Palette {
    std::fs::read_to_string(dir.join(PALETTE))
        .map(|t| Palette::parse(&t))
        .unwrap_or_default()
}

pub fn save_palette(dir: &Path, p: &Palette) {
    if p.is_empty() {
        return;
    }
    let write = replace(
        &dir.join(PALETTE),
        &format!(
            "# Blocks of add-ons in this world: never change these ids by hand\n{}",
            p.to_text()
        ),
    );
    if let Err(e) = write {
        eprintln!("error: cannot save {PALETTE}: {e}");
    }
}

/// The variables of the add-ons (see `Mods::variables`).
pub const VARIABLES: &str = "addons.txt";

pub fn load_variables(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(VARIABLES)).unwrap_or_default()
}

/// Writes a whole file or leaves the one there was.
fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, path)
}

pub fn save_variables(dir: &Path, text: &str) -> std::io::Result<()> {
    // Nothing to keep, and nothing to take back.
    if text.is_empty() && !dir.join(VARIABLES).exists() {
        return Ok(());
    }
    replace(
        &dir.join(VARIABLES),
        &format!("# Variables of add-ons in this world: file, name, value\n{text}"),
    )
}

#[derive(Clone)]
pub struct Level {
    pub seed: u32,
    pub time: f32,
    /// `Weather::to_text`.
    pub weather: String,
    pub pos: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub flying: bool,
    pub inventory: Inventory,
}

impl Level {
    pub fn to_text(&self) -> String {
        let mut s = String::from("# Kebitx level\nversion=1\n");
        s += &format!(
            "seed={}\ntime={}\nweather={}\n",
            self.seed, self.time, self.weather
        );
        s += &format!(
            "pos={},{},{}\nlook={},{}\n",
            self.pos[0], self.pos[1], self.pos[2], self.yaw, self.pitch
        );
        s += &format!(
            "flying={}\ncreative={}\nselected={}\n",
            self.flying as u8, self.inventory.creative as u8, self.inventory.selected
        );
        for (i, st) in self.inventory.slots.iter().enumerate() {
            if !st.is_empty() {
                s += &format!("slot={},{},{}\n", i, st.block, st.count);
            }
        }
        s
    }

    pub fn from_text(text: &str) -> Option<Level> {
        let mut lv = Level {
            seed: 0,
            time: 0.18,
            weather: String::new(),
            pos: [8.5, 80.0, 8.5],
            yaw: 0.0,
            pitch: 0.0,
            flying: false,
            inventory: Inventory::default(),
        };
        let mut has_seed = false;
        let floats = |v: &str| {
            v.split(',')
                .map(|p| p.trim().parse::<f32>().ok())
                .collect::<Option<Vec<f32>>>()
        };
        for line in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let (k, v) = line.split_once('=')?;
            match k.trim() {
                "version" => (v.trim() == "1").then_some(())?,
                "seed" => {
                    lv.seed = v.trim().parse().ok()?;
                    has_seed = true;
                }
                "weather" => lv.weather = v.trim().to_string(),
                "time" => lv.time = v.trim().parse().ok()?,
                "pos" => {
                    let f = floats(v)?;
                    lv.pos = [*f.first()?, *f.get(1)?, *f.get(2)?];
                }
                "look" => {
                    let f = floats(v)?;
                    (lv.yaw, lv.pitch) = (*f.first()?, *f.get(1)?);
                }
                "flying" => lv.flying = v.trim() == "1",
                "creative" => lv.inventory.creative = v.trim() == "1",
                "selected" => lv.inventory.selected = v.trim().parse::<usize>().ok()?.min(8),
                "slot" => {
                    let p: Vec<u32> = v
                        .split(',')
                        .map(|x| x.trim().parse().ok())
                        .collect::<Option<_>>()?;
                    let (i, b, n) = (*p.first()? as usize, *p.get(1)?, *p.get(2)?);
                    if i < SLOTS && b < 256 && kbx_voxel::custom::is_item(b as u8) {
                        lv.inventory.slots[i] = Stack {
                            block: b as u8,
                            count: n.min(64) as u16,
                        };
                    }
                }
                _ => {} // unknown keys are ignored (forward compatibility)
            }
        }
        has_seed.then_some(lv)
    }

    pub fn load(dir: &Path) -> Option<Level> {
        Level::from_text(&std::fs::read_to_string(dir.join(FILE)).ok()?)
    }

    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        replace(&dir.join(FILE), &self.to_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kbx_voxel::block::{BRICK, DIRT};

    #[test]
    fn roundtrip() {
        let mut inv = Inventory::default();
        inv.add(DIRT, 70);
        inv.add(BRICK, 3);
        inv.selected = 4;
        let lv = Level {
            seed: 99,
            time: 0.6,
            weather: "1,42".into(),
            pos: [1.5, 70.0, -3.25],
            yaw: 1.0,
            pitch: -0.5,
            flying: true,
            inventory: inv,
        };
        let back = Level::from_text(&lv.to_text()).unwrap();
        assert_eq!((back.seed, back.weather.as_str()), (99, "1,42"));
        assert_eq!(back.pos, [1.5, 70.0, -3.25]);
        assert!(back.flying);
        assert_eq!(back.inventory.selected, 4);
        assert_eq!(back.inventory.count(DIRT), 70);
        assert_eq!(back.inventory.count(BRICK), 3);
        assert!(Level::from_text("time=0.5\n").is_none(), "seed is required");
    }
}
