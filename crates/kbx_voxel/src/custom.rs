//! Blocks that add-ons bring. What a block *does* (stop light, shine, let
//! see through, fall) is decided by the range its id is in (see `block`), so
//! the engine's tables stay constant. What it *is* (name, textures, sound,
//! what it drops) is here, set when a world opens.

use std::sync::RwLock;

use crate::block::{AIR, Block, CUSTOM_CLEAR, CUSTOM_GLOWING, CUSTOM_LOOSE, CUSTOM_SOLID};

/// 16x16 texels, 0x00RRGGBB; `CLEAR_TEXEL` is a hole.
pub type Face = [u32; 256];
pub const CLEAR_TEXEL: u32 = 0xFF00_0000;

/// Longest name of a block, in bytes.
pub const MAX_NAME: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behaviour {
    Solid,
    /// Shines, at a level 1..=15 (an even one goes up to the next odd).
    Glowing(u8),
    /// Light and sight go through.
    Clear,
    /// Falls without support.
    Loose,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Custom {
    pub name: String,
    /// Index of the block it sounds like (one of the game's own).
    pub sounds_like: Block,
    /// What breaking it gives.
    pub drops: Option<Block>,
    /// Top, side, bottom.
    pub faces: Box<[Face; 3]>,
}

/// Names are leaked when registered: a world opens once per run, and they
/// are handed out as `&'static str`.
static REGISTRY: RwLock<[Option<&'static Custom>; 256]> = RwLock::new([None; 256]);

/// A name is one block: registering it elsewhere forgets where it was (the
/// palette of a world never repeats a name; a process that opens several
/// sets of add-ons, as the tests do, would otherwise keep the old ones).
pub fn register(id: Block, c: Custom) {
    if behaviour_range(id) {
        let mut all = REGISTRY.write().unwrap();
        all.iter_mut()
            .filter(|e| e.is_some_and(|e| e.name == c.name))
            .for_each(|e| *e = None);
        all[id as usize] = Some(Box::leak(Box::new(c)));
    }
}

/// Textures of creatures (ids in `CREATURE_TEXTURES`): never blocks.
static TEXTURES: RwLock<[Option<&'static [Face; 3]>; 256]> = RwLock::new([None; 256]);

pub fn register_texture(id: Block, faces: [Face; 3]) {
    if crate::block::CREATURE_TEXTURES.contains(&id) {
        TEXTURES.write().unwrap()[id as usize] = Some(Box::leak(Box::new(faces)));
    }
}

pub fn texture(id: Block) -> Option<&'static [Face; 3]> {
    TEXTURES.read().unwrap()[id as usize]
}

/// Every registered creature texture, by id.
pub fn textures() -> Vec<(Block, &'static [Face; 3])> {
    TEXTURES
        .read()
        .unwrap()
        .iter()
        .enumerate()
        .filter_map(|(i, t)| Some((i as Block, (*t)?)))
        .collect()
}

/// The id for these faces: the one they already have, or a free one.
pub fn texture_id(faces: &[Face; 3]) -> Option<Block> {
    let all = TEXTURES.read().unwrap();
    let ids = crate::block::CREATURE_TEXTURES;
    ids.clone()
        .find(|&i| all[i as usize].is_some_and(|f| f == faces))
        .or_else(|| ids.clone().find(|&i| all[i as usize].is_none()))
}

pub fn get(id: Block) -> Option<&'static Custom> {
    REGISTRY.read().unwrap()[id as usize]
}

/// Every registered block, by id.
pub fn all() -> Vec<(Block, &'static Custom)> {
    REGISTRY
        .read()
        .unwrap()
        .iter()
        .enumerate()
        .filter_map(|(i, c)| Some((i as Block, (*c)?)))
        .collect()
}

pub fn find(name: &str) -> Option<Block> {
    all().into_iter().find(|c| c.1.name == name).map(|c| c.0)
}

fn behaviour_range(id: Block) -> bool {
    (CUSTOM_SOLID.start..CUSTOM_LOOSE.end).contains(&id)
}

/// The ids a block of this behaviour may take.
pub fn ids(b: Behaviour) -> std::ops::Range<Block> {
    match b {
        Behaviour::Solid => CUSTOM_SOLID,
        Behaviour::Glowing(level) => {
            let first = CUSTOM_GLOWING.start + level.clamp(1, 15) / 2 * 8;
            first..first + 8
        }
        Behaviour::Clear => CUSTOM_CLEAR,
        Behaviour::Loose => CUSTOM_LOOSE,
    }
}

/// The texture of a block nobody describes: its add-on is gone.
pub fn missing_face() -> Face {
    std::array::from_fn(|i| {
        if (i % 16 / 4 + i / 64) % 2 == 0 {
            0xD040D0
        } else {
            0x202020
        }
    })
}

/// Which id each block of a world has, by name: it must never change while
/// the world holds them. Saved next to the world as `id = name` lines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Palette(Vec<(Block, String)>);

impl Palette {
    pub fn parse(text: &str) -> Palette {
        let mut p = Palette::default();
        for line in text.lines() {
            let Some((id, name)) = line.split_once('=') else {
                continue;
            };
            if let (Ok(id), name) = (id.trim().parse(), name.trim()) {
                if behaviour_range(id)
                    && !name.is_empty()
                    && p.name(id).is_none()
                    && p.0.iter().all(|e| e.1 != name)
                {
                    p.0.push((id, name.to_string()));
                }
            }
        }
        p
    }

    pub fn to_text(&self) -> String {
        let mut all = self.0.clone();
        all.sort();
        all.iter()
            .map(|(id, name)| format!("{id} = {name}\n"))
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn name(&self, id: Block) -> Option<&str> {
        self.0.iter().find(|e| e.0 == id).map(|e| e.1.as_str())
    }

    /// The id of a block: the one it had, or a free one. `None` if there are
    /// too many of its kind.
    pub fn assign(&mut self, name: &str, b: Behaviour) -> Option<Block> {
        if let Some((id, _)) = self.0.iter().find(|e| e.1 == name) {
            if ids(b).contains(id) {
                return Some(*id);
            }
            // It behaves otherwise now. The old id stays taken: there may be
            // blocks of it in the world.
            let id = *id;
            self.0.iter_mut().find(|e| e.0 == id).unwrap().1 = format!("old {name} {id}");
        }
        let id = ids(b).find(|&id| self.name(id).is_none())?;
        self.0.push((id, name.to_string()));
        Some(id)
    }

    /// Gives a stand-in to the blocks of the world nobody has registered.
    pub fn register_missing(&self) {
        for (id, name) in &self.0 {
            if get(*id).is_none() {
                let faces = Box::new([missing_face(); 3]);
                register(
                    *id,
                    Custom {
                        name: name.clone(),
                        sounds_like: crate::block::STONE,
                        drops: None,
                        faces,
                    },
                );
            }
        }
    }
}

/// Whether a player may hold and place this block.
pub fn is_item(b: Block) -> bool {
    use crate::block::{BEDROCK, is_own, is_water};
    b != AIR && b != BEDROCK && !is_water(b) && (is_own(b) || get(b).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::{emission, falls, is_clear, opacity};

    #[test]
    fn ranges_behave_as_they_say() {
        for level in 1..=15 {
            for id in ids(Behaviour::Glowing(level)) {
                assert!(
                    emission(id) >= level && emission(id) <= level + 1 && opacity(id) == 15,
                    "{id}"
                );
            }
        }
        assert!(
            ids(Behaviour::Solid)
                .all(|b| emission(b) == 0 && opacity(b) == 15 && !falls(b) && !is_clear(b))
        );
        assert!(ids(Behaviour::Clear).all(|b| opacity(b) == 0 && is_clear(b)));
        assert!(ids(Behaviour::Loose).all(|b| falls(b) && opacity(b) == 15));
    }

    #[test]
    fn a_name_is_one_block() {
        let make = |name: &str| Custom {
            name: name.into(),
            sounds_like: crate::block::STONE,
            drops: None,
            faces: Box::new([[0; 256]; 3]),
        };
        let (a, b) = (
            ids(Behaviour::Glowing(3)).end - 1,
            ids(Behaviour::Glowing(11)).end - 1,
        );
        register(a, make("twice_named_test_block"));
        register(b, make("twice_named_test_block"));
        assert_eq!((find("twice_named_test_block"), get(a)), (Some(b), None));
        assert_eq!(emission(b), 11);
    }

    #[test]
    fn a_world_keeps_its_ids() {
        let mut p = Palette::default();
        let ruby = p.assign("ruby", Behaviour::Solid).unwrap();
        let lamp = p.assign("blue_lamp", Behaviour::Glowing(15)).unwrap();
        assert_ne!(ruby, lamp);
        let mut q = Palette::parse(&format!("# nonsense\n300 = x\n3 = grass\n{}", p.to_text()));
        assert_eq!(q.to_text(), p.to_text());
        // Another order, and one more: nothing moves.
        assert_eq!(q.assign("topaz", Behaviour::Solid), Some(ruby + 1));
        assert_eq!(
            (
                q.assign("blue_lamp", Behaviour::Glowing(15)),
                q.assign("ruby", Behaviour::Solid)
            ),
            (Some(lamp), Some(ruby))
        );
        // A block that changes its ways gets another id, and nobody its old one.
        let glass = q.assign("ruby", Behaviour::Clear).unwrap();
        assert!(ids(Behaviour::Clear).contains(&glass));
        assert_eq!(q.assign("onyx", Behaviour::Solid), Some(ruby + 2));
        let full = (0..100)
            .filter(|k| q.assign(&format!("b{k}"), Behaviour::Loose).is_some())
            .count();
        assert_eq!(full, 16);
    }
}
