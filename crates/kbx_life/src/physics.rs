//! Axis-aligned box physics against the voxel world, shared by the player,
//! dropped items and creatures (client and server).

use kbx_math::Vec3;
use kbx_voxel::World;

pub const GRAVITY: f32 = 28.0;
const EPS: f32 = 0.001;

/// Does a box (feet at `p`, half width `hw`, height `h`) overlap a solid block?
pub fn box_collides(world: &World, p: Vec3, hw: f32, h: f32) -> bool {
    let (x0, x1) = ((p.x - hw).floor() as i32, (p.x + hw).floor() as i32);
    let (y0, y1) = (p.y.floor() as i32, (p.y + h).floor() as i32);
    let (z0, z1) = ((p.z - hw).floor() as i32, (p.z + hw).floor() as i32);
    for y in y0..=y1 {
        for z in z0..=z1 {
            for x in x0..=x1 {
                if world.is_solid_at(x, y, z) {
                    return true;
                }
            }
        }
    }
    false
}

/// Lifts a box out of a block that appeared where it is (fallen sand), if
/// there is room within two blocks above.
pub fn unbury(world: &World, pos: &mut Vec3, hw: f32, h: f32) {
    if !box_collides(world, *pos, hw, h) {
        return;
    }
    for up in 1..=2 {
        let p = Vec3::new(pos.x, pos.y.floor() + up as f32 + EPS, pos.z);
        if !box_collides(world, p, hw, h) {
            *pos = p;
            return;
        }
    }
}

/// Moves a box by `vel * dt` with per-axis collision; velocity on a blocked
/// axis is zeroed. Returns whether the box landed on something.
pub fn move_box(world: &World, pos: &mut Vec3, vel: &mut Vec3, hw: f32, h: f32, dt: f32) -> bool {
    let delta = *vel * dt;
    // Sub-steps keep every move below one block, so nothing tunnels.
    let steps = (delta.length() / 0.4).ceil().max(1.0) as i32;
    let step = delta * (1.0 / steps as f32);
    let mut grounded = false;
    for _ in 0..steps {
        for axis in [1usize, 0, 2] {
            let amount = step.get(axis);
            if amount == 0.0 || vel.get(axis) == 0.0 {
                continue;
            }
            let mut next = *pos;
            next.set(axis, next.get(axis) + amount);
            if !box_collides(world, next, hw, h) {
                *pos = next;
                continue;
            }
            // Snap flush against the block face we ran into.
            let (lo, hi) = if axis == 1 { (0.0, h) } else { (-hw, hw) };
            let snapped = if amount > 0.0 {
                (next.get(axis) + hi).floor() - hi - EPS
            } else {
                (next.get(axis) + lo).floor() + 1.0 - lo + EPS
            };
            next.set(axis, snapped);
            if !box_collides(world, next, hw, h) {
                *pos = next;
            }
            if axis == 1 && amount < 0.0 {
                grounded = true;
            }
            vel.set(axis, 0.0);
        }
    }
    grounded
}
