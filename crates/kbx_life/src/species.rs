//! What each kind of creature is: size, speed, ways, where it lives, its
//! voice and its body. The game's own are the first entries; add-ons add
//! more. The simulation (`fauna`) reads only this,
//! so a creature of an add-on behaves exactly as well as one of the game.

use std::sync::RwLock;

use kbx_voxel::Block;
use kbx_voxel::block::*;

/// Its ways.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Behaviour {
    /// Wanders, and looks at whoever comes close.
    Curious = 0,
    /// Leaps along, and away from anyone who comes close.
    Shy = 1,
    /// Keeps to its herd; does not run when hit.
    Herd = 2,
    /// Flies over the ground: by night around lamps, by day in a flock.
    Flying = 3,
    /// Lives in water, and never leaves it.
    Swimming = 4,
}

impl Behaviour {
    pub const ALL: [Behaviour; 5] = [
        Behaviour::Curious,
        Behaviour::Shy,
        Behaviour::Herd,
        Behaviour::Flying,
        Behaviour::Swimming,
    ];

    /// The game's creature that best shows it.
    pub fn example(self) -> &'static Species {
        get([0, 1, 2, 3, FINLING][self as usize]).unwrap()
    }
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
    pub const ALL: [Motion; 5] = [
        Motion::Still,
        Motion::Leg,
        Motion::Wing,
        Motion::Head,
        Motion::Tail,
    ];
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
    /// Its body; the game's first four draw their own.
    pub parts: Vec<Part>,
}

/// Most kinds there may be: the game's and those of add-ons.
pub const MAX: usize = 64;
/// How many are the game's own.
pub const GAME: usize = 13;
const FINLING: u8 = 7;

fn builtin() -> Vec<Species> {
    let s = |name: &str,
             behaviour,
             (half_width, height): (f32, f32),
             [walk, run, jump, knock, flee, stride]: [f32; 6],
             call,
             lives_on: &[Block],
             night,
             voice| Species {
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
        s(
            "mossling",
            Behaviour::Curious,
            (0.35, 0.9),
            [1.4, 4.2, 6.8, 1.0, 3.0, 5.0],
            [8.0, 18.0],
            &[GRASS],
            false,
            0,
        ),
        s(
            "dunehopper",
            Behaviour::Shy,
            (0.25, 0.85),
            [2.6, 6.5, 7.6, 1.2, 4.0, 3.0],
            [10.0, 20.0],
            &[SAND],
            false,
            1,
        ),
        s(
            "frosthorn",
            Behaviour::Herd,
            (0.6, 1.5),
            [0.9, 0.9, 7.0, 0.3, 0.0, 2.6],
            [14.0, 26.0],
            &[SNOW],
            false,
            2,
        ),
        s(
            "glimmer",
            Behaviour::Flying,
            (0.15, 0.3),
            [1.6, 5.0, 0.0, 0.8, 2.5, 0.0],
            [9.0, 20.0],
            &[GRASS, LEAVES],
            true,
            3,
        ),
        // [walk, run, jump, knock, flee, stride]
        Species {
            parts: stag(),
            ..s(
                "fernstag",
                Behaviour::Herd,
                (0.45, 1.6),
                [1.5, 6.0, 7.6, 0.6, 5.0, 2.6],
                [16.0, 30.0],
                &[GRASS],
                false,
                5,
            )
        },
        Species {
            parts: pebblet(),
            ..s(
                "pebblet",
                Behaviour::Curious,
                (0.25, 0.55),
                [0.8, 2.6, 6.8, 0.4, 2.5, 9.0],
                [12.0, 25.0],
                &[STONE, COBBLE, MOSSY],
                false,
                0,
            )
        },
        Species {
            parts: lark(),
            ..s(
                "skylark",
                Behaviour::Flying,
                (0.15, 0.3),
                [3.6, 7.0, 0.0, 1.2, 3.0, 16.0],
                [6.0, 14.0],
                &[GRASS, LEAVES, BIRCH_LEAVES, AUTUMN_LEAVES],
                false,
                4,
            )
        },
        Species {
            parts: finling(),
            ..s(
                "finling",
                Behaviour::Swimming,
                (0.15, 0.3),
                [1.1, 3.6, 0.0, 0.6, 3.0, 7.0],
                SILENT,
                &[WATER],
                false,
                0,
            )
        },
        Species {
            parts: shellback(),
            ..s(
                "shellback",
                Behaviour::Curious,
                (0.35, 0.45),
                [0.45, 0.6, 6.6, 0.2, 2.0, 9.0],
                SILENT,
                &[SAND],
                false,
                0,
            )
        },
        Species {
            parts: duskfox(),
            glows: false,
            ..s(
                "duskfox",
                Behaviour::Curious,
                (0.3, 0.75),
                [2.0, 6.2, 7.4, 1.1, 4.0, 5.0],
                [14.0, 26.0],
                &[GRASS, SNOW],
                true,
                5,
            )
        },
        // [walk, run, jump, knock, flee, stride]
        Species {
            parts: hushwing(),
            glows: false,
            ..s(
                "hushwing",
                Behaviour::Flying,
                (0.2, 0.5),
                [2.2, 5.5, 0.0, 0.7, 3.0, 4.0],
                [12.0, 22.0],
                &[LEAVES, NEEDLES, FROST_NEEDLES, BIRCH_LEAVES, AUTUMN_LEAVES],
                true,
                6,
            )
        },
        Species {
            parts: snowpuff(),
            ..s(
                "snowpuff",
                Behaviour::Shy,
                (0.22, 0.6),
                [2.2, 7.2, 7.8, 1.3, 4.5, 3.4],
                [16.0, 30.0],
                &[SNOW],
                false,
                1,
            )
        },
        Species {
            parts: bramblebeetle(),
            ..s(
                "bramblebeetle",
                Behaviour::Curious,
                (0.2, 0.26),
                [0.5, 1.4, 6.4, 0.5, 2.0, 14.0],
                SILENT,
                &[MOSSY, GRASS],
                false,
                0,
            )
        },
    ]
}

/// The calls of those that never call.
const SILENT: [f32; 2] = [1e9, 0.0];

/// A box of a body, and its twin on the other side if it is not in the
/// middle.
fn part(out: &mut Vec<Part>, at: [f32; 3], size: [f32; 3], texture: Block, motion: Motion) {
    out.push(Part {
        at,
        size,
        texture,
        face: None,
        motion,
    });
    if at[0] != 0.0 {
        out.push(Part {
            at: [-at[0], at[1], at[2]],
            size,
            texture,
            face: None,
            motion,
        });
    }
}

fn head(out: &mut Vec<Part>, at: [f32; 3], size: [f32; 3], texture: Block, face: Block) {
    out.push(Part {
        at,
        size,
        texture,
        face: Some(face),
        motion: Motion::Head,
    });
}

/// Tall and wary, with antlers like dry branches.
fn stag() -> Vec<Part> {
    let mut b = Vec::new();
    for z in [0.4, -0.4] {
        part(
            &mut b,
            [0.16, 0.3, z],
            [0.12, 0.6, 0.13],
            STAG_FUR,
            Motion::Leg,
        );
    }
    part(
        &mut b,
        [0.0, 0.82, 0.0],
        [0.46, 0.46, 1.06],
        STAG_FUR,
        Motion::Still,
    );
    part(
        &mut b,
        [0.0, 1.14, 0.48],
        [0.22, 0.5, 0.26],
        STAG_FUR,
        Motion::Head,
    );
    head(
        &mut b,
        [0.0, 1.44, 0.64],
        [0.27, 0.27, 0.38],
        STAG_FUR,
        STAG_FACE,
    );
    part(
        &mut b,
        [0.18, 1.56, 0.52],
        [0.14, 0.09, 0.04],
        STAG_FUR,
        Motion::Head,
    ); // ears
    part(
        &mut b,
        [0.1, 1.76, 0.56],
        [0.045, 0.4, 0.045],
        HORN,
        Motion::Head,
    );
    part(
        &mut b,
        [0.2, 1.8, 0.56],
        [0.18, 0.045, 0.045],
        HORN,
        Motion::Head,
    );
    part(
        &mut b,
        [0.28, 1.93, 0.56],
        [0.045, 0.26, 0.045],
        HORN,
        Motion::Head,
    );
    part(
        &mut b,
        [0.0, 0.94, -0.56],
        [0.12, 0.18, 0.08],
        FEATHER,
        Motion::Tail,
    );
    b
}

/// A stone that walks, with moss on its back.
fn pebblet() -> Vec<Part> {
    let mut b = Vec::new();
    for z in [0.13, -0.13] {
        part(
            &mut b,
            [0.15, 0.06, z],
            [0.12, 0.13, 0.12],
            PEBBLE,
            Motion::Leg,
        );
    }
    head(
        &mut b,
        [0.0, 0.29, 0.0],
        [0.5, 0.38, 0.46],
        PEBBLE,
        PEBBLE_FACE,
    );
    part(
        &mut b,
        [0.0, 0.5, -0.03],
        [0.4, 0.07, 0.34],
        MOSS_FUR,
        Motion::Head,
    );
    b
}

/// A small bird.
fn lark() -> Vec<Part> {
    let mut b = Vec::new();
    part(
        &mut b,
        [0.0, 0.14, 0.0],
        [0.16, 0.15, 0.3],
        FEATHER,
        Motion::Still,
    );
    head(
        &mut b,
        [0.0, 0.25, 0.17],
        [0.14, 0.14, 0.14],
        FEATHER,
        LARK_FACE,
    );
    part(
        &mut b,
        [0.0, 0.23, 0.27],
        [0.04, 0.035, 0.08],
        HORN,
        Motion::Head,
    ); // beak
    part(
        &mut b,
        [0.21, 0.18, 0.0],
        [0.28, 0.02, 0.18],
        FEATHER,
        Motion::Wing,
    );
    part(
        &mut b,
        [0.0, 0.16, -0.22],
        [0.11, 0.02, 0.17],
        FEATHER,
        Motion::Still,
    );
    b
}

/// A fish of shallow water.
fn finling() -> Vec<Part> {
    let mut b = Vec::new();
    head(
        &mut b,
        [0.0, 0.15, 0.0],
        [0.12, 0.24, 0.42],
        SCALES,
        FIN_FACE,
    );
    part(
        &mut b,
        [0.0, 0.15, -0.29],
        [0.03, 0.22, 0.17],
        SCALES,
        Motion::Tail,
    );
    part(
        &mut b,
        [0.1, 0.1, 0.06],
        [0.09, 0.015, 0.12],
        SCALES,
        Motion::Wing,
    );
    part(
        &mut b,
        [0.0, 0.31, -0.03],
        [0.02, 0.09, 0.2],
        SCALES,
        Motion::Still,
    );
    b
}

/// A turtle: in no hurry.
fn shellback() -> Vec<Part> {
    let mut b = Vec::new();
    for z in [0.27, -0.27] {
        part(
            &mut b,
            [0.28, 0.08, z],
            [0.16, 0.16, 0.2],
            TURTLE_SKIN,
            Motion::Leg,
        );
    }
    part(
        &mut b,
        [0.0, 0.17, 0.0],
        [0.7, 0.08, 0.8],
        TURTLE_SKIN,
        Motion::Still,
    );
    part(
        &mut b,
        [0.0, 0.28, 0.0],
        [0.62, 0.16, 0.72],
        SHELL,
        Motion::Still,
    );
    part(
        &mut b,
        [0.0, 0.4, 0.0],
        [0.42, 0.1, 0.5],
        SHELL,
        Motion::Still,
    );
    head(
        &mut b,
        [0.0, 0.22, 0.5],
        [0.2, 0.18, 0.24],
        TURTLE_SKIN,
        TURTLE_FACE,
    );
    part(
        &mut b,
        [0.0, 0.14, -0.46],
        [0.07, 0.06, 0.14],
        TURTLE_SKIN,
        Motion::Tail,
    );
    b
}

/// A fox that comes out at dusk.
fn duskfox() -> Vec<Part> {
    let mut b = Vec::new();
    for z in [0.21, -0.21] {
        part(
            &mut b,
            [0.09, 0.15, z],
            [0.085, 0.3, 0.09],
            FOX_FUR,
            Motion::Leg,
        );
    }
    part(
        &mut b,
        [0.0, 0.42, 0.0],
        [0.28, 0.28, 0.62],
        FOX_FUR,
        Motion::Still,
    );
    head(
        &mut b,
        [0.0, 0.58, 0.4],
        [0.3, 0.25, 0.26],
        FOX_FUR,
        FOX_FACE,
    );
    part(
        &mut b,
        [0.0, 0.52, 0.57],
        [0.12, 0.1, 0.12],
        FEATHER,
        Motion::Head,
    ); // muzzle
    part(
        &mut b,
        [0.1, 0.76, 0.38],
        [0.08, 0.13, 0.04],
        FOX_FUR,
        Motion::Head,
    ); // ears
    part(
        &mut b,
        [0.0, 0.46, -0.48],
        [0.15, 0.15, 0.4],
        FOX_FUR,
        Motion::Tail,
    );
    b
}

/// A night owl of the woods, all ears and eyes.
fn hushwing() -> Vec<Part> {
    let mut b = Vec::new();
    part(
        &mut b,
        [0.0, 0.2, 0.0],
        [0.3, 0.32, 0.26],
        OWL_FEATHER,
        Motion::Still,
    );
    head(
        &mut b,
        [0.0, 0.46, 0.02],
        [0.32, 0.24, 0.26],
        OWL_FEATHER,
        OWL_FACE,
    );
    part(
        &mut b,
        [0.1, 0.61, 0.0],
        [0.06, 0.07, 0.06],
        OWL_FEATHER,
        Motion::Head,
    ); // tufts
    part(
        &mut b,
        [0.18, 0.24, -0.02],
        [0.06, 0.26, 0.22],
        OWL_FEATHER,
        Motion::Wing,
    );
    part(
        &mut b,
        [0.0, 0.1, -0.17],
        [0.14, 0.06, 0.12],
        OWL_FEATHER,
        Motion::Tail,
    );
    part(
        &mut b,
        [0.07, 0.02, 0.05],
        [0.06, 0.05, 0.08],
        BEETLE_LEG,
        Motion::Still,
    ); // talons
    b
}

/// A hare of the snow: long hind legs, longer ears.
fn snowpuff() -> Vec<Part> {
    let mut b = Vec::new();
    part(
        &mut b,
        [0.1, 0.09, -0.12],
        [0.09, 0.18, 0.2],
        HARE_FUR,
        Motion::Leg,
    );
    part(
        &mut b,
        [0.07, 0.08, 0.13],
        [0.06, 0.16, 0.06],
        HARE_FUR,
        Motion::Leg,
    );
    part(
        &mut b,
        [0.0, 0.27, -0.02],
        [0.26, 0.24, 0.4],
        HARE_FUR,
        Motion::Still,
    );
    head(
        &mut b,
        [0.0, 0.39, 0.22],
        [0.2, 0.19, 0.2],
        HARE_FUR,
        HARE_FACE,
    );
    part(
        &mut b,
        [0.05, 0.57, 0.18],
        [0.05, 0.2, 0.04],
        HARE_FUR,
        Motion::Head,
    ); // ears
    part(
        &mut b,
        [0.0, 0.3, -0.25],
        [0.1, 0.1, 0.06],
        HORN_WOOL,
        Motion::Tail,
    );
    b
}

/// A beetle of the moss with a shell like oil on water.
fn bramblebeetle() -> Vec<Part> {
    let mut b = Vec::new();
    for z in [0.1, -0.02, -0.13] {
        part(
            &mut b,
            [0.15, 0.05, z],
            [0.05, 0.1, 0.04],
            BEETLE_LEG,
            Motion::Leg,
        );
    }
    part(
        &mut b,
        [0.0, 0.14, -0.03],
        [0.3, 0.15, 0.36],
        BEETLE_SHELL,
        Motion::Still,
    );
    head(
        &mut b,
        [0.0, 0.11, 0.2],
        [0.17, 0.11, 0.1],
        BEETLE_LEG,
        BEETLE_FACE,
    );
    part(
        &mut b,
        [0.0, 0.19, 0.28],
        [0.04, 0.05, 0.1],
        BEETLE_LEG,
        Motion::Head,
    ); // horn
    part(
        &mut b,
        [0.05, 0.16, 0.29],
        [0.02, 0.02, 0.09],
        BEETLE_LEG,
        Motion::Head,
    ); // feelers
    b
}

/// Leaked when registered: there are few, and they are handed out as
/// `&'static`.
static ALL: RwLock<Vec<&'static Species>> = RwLock::new(Vec::new());

/// Looks at the list, which has at least the game's own.
fn look<R>(f: impl FnOnce(&[&'static Species]) -> R) -> R {
    let list = ALL.read().unwrap();
    if !list.is_empty() {
        return f(&list);
    }
    drop(list);
    let mut list = ALL.write().unwrap();
    if list.is_empty() {
        list.extend(builtin().into_iter().map(|s| &*Box::leak(Box::new(s))));
    }
    f(&list)
}

/// Every kind, by id.
pub fn all() -> Vec<&'static Species> {
    look(<[_]>::to_vec)
}

/// A kind by id.
pub fn get(id: u8) -> Option<&'static Species> {
    look(|l| l.get(id as usize).copied())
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
    if (id as usize) < MAX && id as usize >= GAME {
        while list.len() <= id as usize {
            let filler = list[0];
            list.push(filler);
        }
        list[id as usize] = Box::leak(Box::new(s));
    }
}

pub fn find(name: &str) -> Option<u8> {
    look(|l| l.iter().position(|s| s.name == name).map(|i| i as u8))
}

impl Species {
    /// Size from the body: the parts, as they stand still, with the feet at 0.
    pub fn fit_to_parts(&mut self) {
        let (mut w, mut h) = (0.1f32, 0.1f32);
        for p in &self.parts {
            w = w
                .max(p.at[0].abs() + p.size[0] * 0.5)
                .max(p.at[2].abs() + p.size[2] * 0.5);
            h = h.max(p.at[1] + p.size[1] * 0.5);
        }
        (self.half_width, self.height) = (w.min(1.4), h.min(3.0));
    }
}
