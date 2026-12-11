//! What each kind of creature is: size, speed, ways, where it lives, its
//! voice and, for the kinds of add-ons, its body. The game's four are the
//! first entries; add-ons add more. The simulation (`fauna`) reads only this,
//! so a creature of an add-on behaves exactly as well as one of the game.

use std::sync::RwLock;

use kbx_voxel::Block;
use kbx_voxel::block::{GRASS, LEAVES, SAND, SNOW};

/// Its ways.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behaviour {
    /// Wanders, and looks at whoever comes close.
    Curious = 0,
    /// Leaps along, and away from anyone who comes close.
    Shy = 1,
    /// Keeps to its herd; does not run when hit.
    Herd = 2,
    /// Flies over the ground, and gathers around lamps.
    Flying = 3,
}

impl Behaviour {
    pub const ALL: [Behaviour; 4] = [Behaviour::Curious, Behaviour::Shy, Behaviour::Herd, Behaviour::Flying];
}

/// How a part of a body moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Still = 0,
    /// Swings from its top as it walks (alternating by corner).
    Leg = 1,
    /// Flaps (by side).
    Wing = 2,
    /// Nods a little as it walks.
    Head = 3,
    /// Wags from side to side.
    Tail = 4,
}

impl Motion {
    pub const ALL: [Motion; 5] = [Motion::Still, Motion::Leg, Motion::Wing, Motion::Head, Motion::Tail];
}

/// A box of a body. Positions are from the feet: x to its right, y up, z
/// forward; `at` is the centre, `size` the whole size.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub at: [f32; 3],
    pub size: [f32; 3],
    /// Texture (an id of the creature textures, see `kbx_voxel::custom`),
    /// and the one of its front, if it has a face.
    pub texture: Block,
    pub face: Option<Block>,
    pub motion: Motion,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Species {
    pub name: String,
    pub behaviour: Behaviour,
    pub half_width: f32,
    pub height: f32,
    pub walk: f32,
    pub run: f32,
    /// Upward speed to get over a step (and to leap, if shy).
    pub jump: f32,
    /// How far a hit sends it (1 = a mossling), and seconds it runs after.
    pub knock: f32,
    pub flee: f32,
    /// Seconds between calls: at least, and up to this much more.
    pub call: [f32; 2],
    /// Radians of the walking cycle per block.
    pub stride: f32,
    /// Blocks it appears on; whether it comes out at night (not by day).
    pub lives_on: Vec<Block>,
    pub night: bool,
    /// Whether it gives light.
    pub glows: bool,
    /// The game's creature whose call it has.
    pub voice: u8,
    /// Its body; the game's four draw their own.
    pub parts: Vec<Part>,
}

/// Most kinds there may be: the game's 4 and those of add-ons.
pub const MAX: usize = 64;

fn builtin() -> Vec<Species> {
    let s = |name: &str, behaviour, (half_width, height): (f32, f32), [walk, run, jump, knock, flee, stride]: [f32; 6], call, lives_on: &[Block], night, voice| Species {
        name: name.into(),
        behaviour,
        half_width,
        height,
        walk,
        run,
        jump,
        knock,
        flee,
        call,
        stride,
        lives_on: lives_on.to_vec(),
        night,
        glows: night,
        voice,
        parts: Vec::new(),
    };
    vec![
        s("mossling", Behaviour::Curious, (0.35, 0.9), [1.4, 4.2, 6.8, 1.0, 3.0, 5.0], [8.0, 18.0], &[GRASS], false, 0),
        s("dunehopper", Behaviour::Shy, (0.25, 0.85), [2.6, 6.5, 7.6, 1.2, 4.0, 3.0], [10.0, 20.0], &[SAND], false, 1),
        s("frosthorn", Behaviour::Herd, (0.6, 1.5), [0.9, 0.9, 7.0, 0.3, 0.0, 2.6], [14.0, 26.0], &[SNOW], false, 2),
        s("glimmer", Behaviour::Flying, (0.15, 0.3), [1.6, 5.0, 0.0, 0.8, 2.5, 0.0], [9.0, 20.0], &[GRASS, LEAVES], true, 3),
    ]
}

/// Leaked when registered: there are few, and they are handed out as
/// `&'static`.
static ALL: RwLock<Vec<&'static Species>> = RwLock::new(Vec::new());

/// Every kind, by id.
pub fn all() -> Vec<&'static Species> {
    let mut list = ALL.write().unwrap();
    if list.is_empty() {
        list.extend(builtin().into_iter().map(|s| &*Box::leak(Box::new(s))));
    }
    list.clone()
}

/// A kind by id.
pub fn get(id: u8) -> Option<&'static Species> {
    all().get(id as usize).copied()
}

/// Adds a kind and returns its id; `None` if there are too many. A kind of
/// the same name is replaced (an add-on loaded again).
pub fn register(s: Species) -> Option<u8> {
    let _ = all();
    let mut list = ALL.write().unwrap();
    let s: &'static Species = Box::leak(Box::new(s));
    if let Some(i) = list.iter().position(|k| k.name == s.name) {
        list[i] = s;
        return Some(i as u8);
    }
    if list.len() >= MAX {
        return None;
    }
    list.push(s);
    Some(list.len() as u8 - 1)
}

/// Puts a kind at a given id (a client, told by its server).
pub fn register_at(id: u8, s: Species) {
    let _ = all();
    let mut list = ALL.write().unwrap();
    if (id as usize) < MAX && id as usize >= builtin().len() {
        while list.len() <= id as usize {
            let filler = list[0];
            list.push(filler);
        }
        list[id as usize] = Box::leak(Box::new(s));
    }
}

pub fn find(name: &str) -> Option<u8> {
    all().iter().position(|s| s.name == name).map(|i| i as u8)
}

impl Species {
    /// Size from the body: the parts, as they stand still, with the feet at 0.
    pub fn fit_to_parts(&mut self) {
        let (mut w, mut h) = (0.1f32, 0.1f32);
        for p in &self.parts {
            w = w.max(p.at[0].abs() + p.size[0] * 0.5).max(p.at[2].abs() + p.size[2] * 0.5);
            h = h.max(p.at[1] + p.size[1] * 0.5);
        }
        (self.half_width, self.height) = (w.min(1.4), h.min(3.0));
    }
}
