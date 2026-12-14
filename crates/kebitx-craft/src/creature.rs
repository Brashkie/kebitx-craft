//! The creatures on the client: drawing (box models, own textures) and which
//! sound each makes. The simulation itself is `kbx_life::fauna` (offline
//! here, on the server online).

use kbx_audio::Sound;
use kbx_life::fauna::{Herd, Kind};
use kbx_life::species::{Motion, Part};
use kbx_math::Vec3;
use kbx_render::FreeQuad;
use kbx_voxel::World;
use kbx_voxel::block::{
    GLIMMER, GLIMMER_WING, HOPPER_FACE, HOPPER_FUR, HORN, HORN_FACE, HORN_WOOL, LEAVES, MOSS_FACE,
    MOSS_FUR,
};

use crate::entity::{Body, light_at};

/// The calls: every kind has one of these.
const VOICES: [Sound; 7] = [
    Sound::Critter,
    Sound::Yip,
    Sound::Horn,
    Sound::Chime,
    Sound::Chirp,
    Sound::Bark,
    Sound::Hoot,
];

pub fn call_of(kind: Kind) -> Sound {
    VOICES[kind.species().voice as usize % VOICES.len()]
}

/// Where each creature that shines is, to light what is around it.
pub fn lights(herd: &Herd, online: Option<&crate::netplay::Online>) -> Vec<Vec3> {
    let middle = |k: Kind| Vec3::new(0.0, k.species().height * 0.5, 0.0);
    match online {
        Some(o) => o
            .mobs()
            .filter(|m| m.0.species().glows)
            .map(|m| m.1 + middle(m.0))
            .collect(),
        None => herd
            .mobs
            .iter()
            .filter(|m| m.kind.species().glows)
            .map(|m| m.pos + middle(m.kind))
            .collect(),
    }
}

/// Quads of every creature of a herd.
pub fn herd_quads(herd: &Herd, world: &World, out: &mut Vec<FreeQuad>) {
    for m in &herd.mobs {
        push_creature(out, (m.kind, m.id), world, m.pos, m.yaw, m.walk, m.swing);
    }
}

/// One creature with its feet at `feet`, facing `yaw`; `walk` and `swing`
/// as in `Kind::animate`. Its `id` says how big it is.
pub fn push_creature(
    out: &mut Vec<FreeQuad>,
    (kind, id): (Kind, u32),
    world: &World,
    feet: Vec3,
    yaw: f32,
    walk: f32,
    swing: f32,
) {
    let light = light_at(world, feet + Vec3::new(0.0, 0.5, 0.0));
    let first = out.len();
    let mut body = Body {
        out,
        feet,
        yaw,
        light,
    };
    match kind {
        Kind::MOSSLING => mossling(&mut body, walk, swing),
        Kind::DUNEHOPPER => dunehopper(&mut body, walk, swing),
        Kind::FROSTHORN => frosthorn(&mut body, walk, swing),
        Kind::GLIMMER => glimmer(&mut body, walk),
        _ => described(&mut body, &kind.species().parts, walk, swing),
    }
    let (size, glows) = (kind.size_of(id), kind.species().glows);
    for q in &mut out[first..] {
        for p in &mut q.pos {
            *p = [
                feet.x + (p[0] - feet.x) * size,
                feet.y + (p[1] - feet.y) * size,
                feet.z + (p[2] - feet.z) * size,
            ];
        }
        if glows {
            q.glow = 255.0;
        }
    }
}

/// A body described by its species: boxes, and how each moves.
fn described(b: &mut Body, parts: &[Part], walk: f32, swing: f32) {
    for p in parts {
        let half = p.size.map(|v| v * 0.5);
        let side = |v: f32| if v < 0.0 { -1.0 } else { 1.0 };
        match p.motion {
            Motion::Leg => {
                // Diagonal corners together, as animals walk.
                let angle = walk.sin() * 0.7 * swing * side(p.at[0]) * side(p.at[2]);
                b.leg(
                    [p.at[0], p.at[1] + half[1], p.at[2]],
                    half,
                    angle,
                    p.texture,
                );
            }
            Motion::Wing => b.part(
                p.at,
                half,
                [0.0, side(p.at[0]) * walk.sin() * 0.9 * swing],
                p.texture,
                p.face,
            ),
            Motion::Head => {
                let nod = (walk * 0.5).sin() * 0.06 * swing;
                b.part(
                    [p.at[0], p.at[1] + nod, p.at[2]],
                    half,
                    [nod, 0.0],
                    p.texture,
                    p.face,
                );
            }
            Motion::Tail => b.part(
                p.at,
                half,
                [0.3, (walk * 1.7).sin() * 0.35],
                p.texture,
                p.face,
            ),
            Motion::Still => b.part(p.at, half, [0.0, 0.0], p.texture, p.face),
        }
    }
}

/// Small and upright: long ears, long hind legs, a tail for balance.
fn dunehopper(b: &mut Body, walk: f32, swing: f32) {
    let a = walk.sin() * 0.9 * swing;
    let lean = 0.18 + 0.2 * swing;
    for x in [-0.12, 0.12] {
        b.leg([x, 0.34, -0.06], [0.05, 0.17, 0.07], -a, HOPPER_FUR); // hind legs
        b.part(
            [x, 0.03, 0.06 - a * 0.12],
            [0.05, 0.03, 0.13],
            [0.0, 0.0],
            HOPPER_FUR,
            None,
        ); // long feet
        b.leg(
            [x * 0.8, 0.46, 0.2],
            [0.03, 0.09, 0.03],
            0.5 + a * 0.5,
            HOPPER_FUR,
        ); // paws
        b.part(
            [x * 0.75, 1.0, 0.1],
            [0.045, 0.2, 0.02],
            [-0.25 - 0.3 * swing, -x * 1.6],
            HOPPER_FUR,
            None,
        ); // ears
    }
    b.part(
        [0.0, 0.42, 0.0],
        [0.16, 0.16, 0.22],
        [lean, 0.0],
        HOPPER_FUR,
        None,
    );
    b.part(
        [0.0, 0.68, 0.18],
        [0.15, 0.14, 0.15],
        [0.0, 0.0],
        HOPPER_FUR,
        Some(HOPPER_FACE),
    );
    b.part(
        [0.0, 0.44, -0.36],
        [0.025, 0.025, 0.18],
        [-0.5, 0.0],
        HOPPER_FUR,
        None,
    ); // tail
    b.part(
        [0.0, 0.56, -0.57],
        [0.05, 0.05, 0.08],
        [-0.5, 0.0],
        HORN,
        None,
    );
}

/// A hill of wool with curled horns, low to the ground.
fn frosthorn(b: &mut Body, walk: f32, swing: f32) {
    let a = walk.sin() * 0.4 * swing;
    let sway = walk.sin() * 0.03 * swing;
    for (x, z, k) in [
        (-0.3, 0.45, 1.0),
        (0.3, 0.45, -1.0),
        (-0.3, -0.45, -1.0),
        (0.3, -0.45, 1.0),
    ] {
        b.leg([x, 0.5, z], [0.13, 0.25, 0.13], a * k, HORN_WOOL);
    }
    b.part(
        [0.0, 0.82, 0.0],
        [0.5, 0.42, 0.72],
        [0.0, sway],
        HORN_WOOL,
        None,
    );
    b.part(
        [0.0, 1.28, 0.22],
        [0.36, 0.14, 0.42],
        [0.0, sway],
        HORN_WOOL,
        None,
    ); // hump
    let nod = (walk * 0.5).sin() * 0.06 * swing;
    b.part(
        [0.0, 0.98 + nod, 0.88],
        [0.28, 0.28, 0.24],
        [0.0, 0.0],
        HORN_WOOL,
        Some(HORN_FACE),
    );
    b.part(
        [0.0, 0.64 + nod, 0.9],
        [0.14, 0.1, 0.1],
        [0.0, 0.0],
        HORN_WOOL,
        None,
    ); // beard
    for x in [-1.0f32, 1.0] {
        // Out of the brow, down past the cheek, and forward to a point.
        b.part(
            [x * 0.36, 1.16 + nod, 0.84],
            [0.13, 0.085, 0.085],
            [0.0, x * 0.25],
            HORN,
            None,
        );
        b.part(
            [x * 0.5, 1.0 + nod, 0.84],
            [0.075, 0.17, 0.075],
            [0.0, 0.0],
            HORN,
            None,
        );
        b.part(
            [x * 0.5, 0.86 + nod, 1.0],
            [0.06, 0.06, 0.14],
            [0.15, 0.0],
            HORN,
            None,
        );
        b.part(
            [x * 0.48, 0.92 + nod, 1.16],
            [0.035, 0.035, 0.07],
            [0.5, 0.0],
            HORN,
            None,
        );
    }
}

/// A lantern with wings (its light: `Species::glows`).
fn glimmer(b: &mut Body, walk: f32) {
    let flap = walk.sin() * 0.9;
    b.part(
        [0.0, 0.17, 0.11],
        [0.05, 0.05, 0.06],
        [0.0, 0.0],
        GLIMMER_WING,
        Some(GLIMMER),
    ); // head
    b.part(
        [0.0, 0.14, -0.04],
        [0.085, 0.085, 0.1],
        [0.0, 0.0],
        GLIMMER,
        None,
    ); // lantern
    for x in [-1.0f32, 1.0] {
        let reach = flap.cos() * 0.15;
        b.part(
            [x * (0.05 + reach), 0.22 + flap.sin() * 0.15, 0.03],
            [0.15, 0.004, 0.1],
            [0.0, x * flap],
            GLIMMER_WING,
            None,
        );
        b.part(
            [x * 0.03, 0.25, 0.17],
            [0.006, 0.05, 0.006],
            [-0.5, -x * 0.3],
            GLIMMER,
            None,
        ); // antennae
    }
}

/// A round mossy body, a big-eyed head with a leaf sprout, four stubby legs.
fn mossling(b: &mut Body, walk: f32, swing: f32) {
    // A little bob while walking.
    let bob = (walk * 2.0).sin().abs() * 0.04 * swing;
    let a = walk.sin() * 0.6 * swing;
    for (x, z, k) in [
        (-0.2, 0.22, 1.0),
        (0.2, 0.22, -1.0),
        (-0.2, -0.24, -1.0),
        (0.2, -0.24, 1.0),
    ] {
        b.leg([x, 0.24, z], [0.09, 0.12, 0.09], a * k, MOSS_FUR);
    }
    b.part(
        [0.0, 0.5 + bob, -0.02],
        [0.34, 0.27, 0.4],
        [0.0, 0.0],
        MOSS_FUR,
        None,
    );
    b.part(
        [0.0, 0.66 + bob, 0.44],
        [0.27, 0.24, 0.22],
        [0.0, 0.0],
        MOSS_FUR,
        Some(MOSS_FACE),
    );
    b.part(
        [0.0, 0.98 + bob, 0.42],
        [0.03, 0.08, 0.03],
        [0.0, 0.0],
        LEAVES,
        None,
    ); // sprout
    b.part(
        [0.08, 1.06 + bob, 0.42],
        [0.08, 0.025, 0.06],
        [0.0, 0.0],
        LEAVES,
        None,
    );
}
