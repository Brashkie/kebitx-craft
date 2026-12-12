//! Player movement (the box physics it uses lives in kbx_life).

use kbx_math::Vec3;
use kbx_voxel::World;
use kbx_voxel::block::is_water;

pub use kbx_life::physics::{GRAVITY, move_box, unbury};

pub const HALF_WIDTH: f32 = 0.3;
pub const HEIGHT: f32 = 1.8;
pub const EYE: f32 = 1.62;
const JUMP_SPEED: f32 = 8.6;
const WALK_SPEED: f32 = 4.4;
const SPRINT_SPEED: f32 = 6.6;
const SWIM_SPEED: f32 = 3.0;
const FLY_SPEED: f32 = 14.0;

pub struct Player {
    /// Feet position (centre of the bottom of the bounding box).
    pub pos: Vec3,
    pub vel: Vec3,
    pub on_ground: bool,
    pub flying: bool,
    pub in_water: bool,
    /// Limbs: see `animate`.
    pub walk: f32,
    pub swing: f32,
}

/// The limbs of a player who moved to `to` from `from` in `dt` seconds: the
/// phase of the walk, and how much they swing (0..1).
pub fn animate(walk: &mut f32, swing: &mut f32, from: Vec3, to: Vec3, dt: f32) {
    let moved = Vec3::new(to.x - from.x, 0.0, to.z - from.z).length();
    let speed = if dt > 0.0 { moved / dt } else { 0.0 };
    *walk += moved * 2.8;
    *swing += ((speed / 4.0).min(1.0) - *swing) * (dt * 12.0).min(1.0);
}

pub struct MoveInput {
    /// Desired horizontal direction in world space (not normalized).
    pub wish: Vec3,
    pub jump: bool,
    pub descend: bool,
    pub sprint: bool,
}

impl MoveInput {
    pub const NONE: MoveInput = MoveInput {
        wish: Vec3::ZERO,
        jump: false,
        descend: false,
        sprint: false,
    };
}

impl Player {
    pub fn new(pos: Vec3) -> Player {
        Player {
            pos,
            vel: Vec3::ZERO,
            on_ground: false,
            flying: false,
            in_water: false,
            walk: 0.0,
            swing: 0.0,
        }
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
        let before = self.pos;
        let mut wish = input.wish;
        wish.y = 0.0;
        let wish = wish.normalize();
        let (fx, fy, fz) = (
            self.pos.x.floor() as i32,
            (self.pos.y + 0.4).floor() as i32,
            self.pos.z.floor() as i32,
        );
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
            let speed = if input.sprint {
                SPRINT_SPEED
            } else {
                WALK_SPEED
            };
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

        if !self.flying {
            unbury(world, &mut self.pos, HALF_WIDTH, HEIGHT);
        }
        self.on_ground = move_box(world, &mut self.pos, &mut self.vel, HALF_WIDTH, HEIGHT, dt);
        animate(
            &mut self.walk,
            &mut self.swing,
            before,
            self.pos,
            if self.flying { 0.0 } else { dt },
        );
    }
}
