//! Player movement and the shared AABB-vs-voxel collision used by every
//! entity.

use kbx_math::Vec3;
use kbx_voxel::World;
use kbx_voxel::block::is_water;

pub const HALF_WIDTH: f32 = 0.3;
pub const HEIGHT: f32 = 1.8;
pub const EYE: f32 = 1.62;
pub const GRAVITY: f32 = 28.0;
const JUMP_SPEED: f32 = 8.6;
const WALK_SPEED: f32 = 4.4;
const SPRINT_SPEED: f32 = 6.6;
const SWIM_SPEED: f32 = 3.0;
const FLY_SPEED: f32 = 14.0;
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

pub struct Player {
    /// Feet position (centre of the bottom of the bounding box).
    pub pos: Vec3,
    pub vel: Vec3,
    pub on_ground: bool,
    pub flying: bool,
    pub in_water: bool,
}

pub struct MoveInput {
    /// Desired horizontal direction in world space (not normalized).
    pub wish: Vec3,
    pub jump: bool,
    pub descend: bool,
    pub sprint: bool,
}

impl MoveInput {
    pub const NONE: MoveInput = MoveInput { wish: Vec3::ZERO, jump: false, descend: false, sprint: false };
}

impl Player {
    pub fn new(pos: Vec3) -> Player {
        Player { pos, vel: Vec3::ZERO, on_ground: false, flying: false, in_water: false }
    }

    pub fn eye(&self) -> Vec3 {
        self.pos + Vec3::new(0.0, EYE, 0.0)
    }

    pub fn centre(&self) -> Vec3 {
        self.pos + Vec3::new(0.0, HEIGHT * 0.5, 0.0)
    }

    /// Whether the block cell (x, y, z) intersects the player box.
    pub fn overlaps_block(&self, x: i32, y: i32, z: i32) -> bool {
        let p = self.pos;
        (p.x + HALF_WIDTH) > x as f32
            && (p.x - HALF_WIDTH) < (x + 1) as f32
            && (p.y + HEIGHT) > y as f32
            && p.y < (y + 1) as f32
            && (p.z + HALF_WIDTH) > z as f32
            && (p.z - HALF_WIDTH) < (z + 1) as f32
    }

    pub fn update(&mut self, world: &World, input: &MoveInput, dt: f32) {
        let mut wish = input.wish;
        wish.y = 0.0;
        let wish = wish.normalize();
        let (fx, fy, fz) = (self.pos.x.floor() as i32, (self.pos.y + 0.4).floor() as i32, self.pos.z.floor() as i32);
        self.in_water = is_water(world.get_block(fx, fy, fz));

        if self.flying {
            let mut v = wish * FLY_SPEED * if input.sprint { 2.0 } else { 1.0 };
            if input.jump {
                v.y += FLY_SPEED;
            }
            if input.descend {
                v.y -= FLY_SPEED;
            }
            self.vel = v;
        } else if self.in_water {
            // Swimming: slow, heavy drag, weak sinking, jump to rise.
            let k = (6.0 * dt).min(1.0);
            self.vel.x += (wish.x * SWIM_SPEED - self.vel.x) * k;
            self.vel.z += (wish.z * SWIM_SPEED - self.vel.z) * k;
            self.vel.y += (if input.jump { 4.0 } else { -2.0 } - self.vel.y) * k;
        } else {
            let speed = if input.sprint { SPRINT_SPEED } else { WALK_SPEED };
            // Snappy ground control, weaker in the air.
            let control = if self.on_ground { 18.0 } else { 4.0 };
            let k = (control * dt).min(1.0);
            self.vel.x += (wish.x * speed - self.vel.x) * k;
            self.vel.z += (wish.z * speed - self.vel.z) * k;
            self.vel.y = (self.vel.y - GRAVITY * dt).max(-60.0);
            if input.jump && self.on_ground {
                self.vel.y = JUMP_SPEED;
            }
        }

        self.on_ground = move_box(world, &mut self.pos, &mut self.vel, HALF_WIDTH, HEIGHT, dt);
    }
}
