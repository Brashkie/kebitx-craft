//! Mosslings on the client: drawing (box model, own textures) and their
//! chirps. The simulation itself is `kbx_life::mossling` (offline here,
//! on the server online).

use kbx_life::mossling::Herd;
use kbx_math::Vec3;
use kbx_render::texture::Slot;
use kbx_render::{FreeQuad, Textures};
use kbx_voxel::World;
use kbx_voxel::block::{self, MOSS_FACE, MOSS_FUR};

use crate::entity::{light_at, push_box};

/// Quads of every mossling of a herd.
pub fn herd_quads(herd: &Herd, world: &World, out: &mut Vec<FreeQuad>) {
    for m in &herd.mobs {
        let light = light_at(world, m.pos + Vec3::new(0.0, 0.5, 0.0));
        push_mossling(out, m.pos, m.yaw, m.walk, m.swing, light);
    }
}

/// A round mossy body, a big-eyed head with a leaf sprout, four stubby legs.
pub fn push_mossling(out: &mut Vec<FreeQuad>, feet: Vec3, yaw: f32, walk: f32, swing: f32, light: f32) {
    let t = |b, s| Textures::index(b, s) as u16;
    let fwd = Vec3::new(yaw.sin(), 0.0, yaw.cos());
    let right = Vec3::new(yaw.cos(), 0.0, -yaw.sin());
    let up = Vec3::UP;
    let at = |x: f32, y: f32, z: f32| feet + right * x + up * y + fwd * z;
    let fur = [t(MOSS_FUR, Slot::Side), t(MOSS_FUR, Slot::Side), t(MOSS_FUR, Slot::Side), t(MOSS_FUR, Slot::Side), t(MOSS_FUR, Slot::Top), t(MOSS_FUR, Slot::Bottom)];
    // A little bob while walking.
    let bob = (walk * 2.0).sin().abs() * 0.04 * swing;
    let a = walk.sin() * 0.6 * swing;
    let mut leg = |x: f32, z: f32, angle: f32| {
        let (s, c) = angle.sin_cos();
        let (u2, f2) = (up * c + fwd * s, fwd * c - up * s);
        let half = [0.09, 0.12, 0.09];
        push_box(out, at(x, 0.24, z) - u2 * half[1], half, [right, u2, f2], fur, light);
    };
    leg(-0.2, 0.22, a);
    leg(0.2, 0.22, -a);
    leg(-0.2, -0.24, -a);
    leg(0.2, -0.24, a);
    push_box(out, at(0.0, 0.5 + bob, -0.02), [0.34, 0.27, 0.4], [right, up, fwd], fur, light);
    let mut head = fur;
    head[2] = t(MOSS_FACE, Slot::Side);
    push_box(out, at(0.0, 0.66 + bob, 0.44), [0.27, 0.24, 0.22], [right, up, fwd], head, light);
    // Leaf sprout on the head.
    let leaf = t(block::LEAVES, Slot::Side);
    push_box(out, at(0.0, 0.98 + bob, 0.42), [0.03, 0.08, 0.03], [right, up, fwd], [leaf; 6], light);
    push_box(out, at(0.08, 1.06 + bob, 0.42), [0.08, 0.025, 0.06], [right, up, fwd], [leaf; 6], light);
}
