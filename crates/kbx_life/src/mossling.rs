//! Mosslings: small, peaceful creatures that live on grass. They wander,
//! hop up steps, avoid water and cliffs, look at the nearest player who
//! comes close, and run off when hit. Pure simulation: drawing and sound
//! are the client's business (`calls` says who chirped).

use kbx_math::Vec3;
use kbx_voxel::World;
use kbx_voxel::block::{self, GRASS};

use crate::physics::{GRAVITY, box_collides, move_box};

pub const HALF_WIDTH: f32 = 0.35;
pub const HEIGHT: f32 = 0.9;
const WALK: f32 = 1.4;
const RUN: f32 = 4.2;
const JUMP: f32 = 6.8;
/// At most this many per player, appearing 20-44 blocks away and gone
/// beyond 72 blocks from every player.
const PER_PLAYER: usize = 10;
const SPAWN_MIN: f32 = 20.0;
const SPAWN_MAX: f32 = 44.0;
const DESPAWN: f32 = 72.0;

pub struct Mob {
    pub id: u32,
    /// Feet (bottom centre).
    pub pos: Vec3,
    pub yaw: f32,
    /// Walking phase (radians) and how much the legs move (0..1).
    pub walk: f32,
    pub swing: f32,
    vel: Vec3,
    target_yaw: f32,
    walking: bool,
    timer: f32,
    flee: f32,
    flee_from: Vec3,
    call: f32,
    on_ground: bool,
}

pub struct Herd {
    pub mobs: Vec<Mob>,
    rng: u32,
    spawn_timer: f32,
    next_id: u32,
}

fn horizontal(v: Vec3) -> f32 {
    (v.x * v.x + v.z * v.z).sqrt()
}

impl Herd {
    pub fn new(seed: u32) -> Herd {
        Herd { mobs: Vec::new(), rng: seed | 1, spawn_timer: 0.0, next_id: 1 }
    }

    /// Uniform in [0, 1).
    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }

    pub fn get(&self, id: u32) -> Option<&Mob> {
        self.mobs.iter().find(|m| m.id == id)
    }

    /// Places a mossling on a grass surface, if `x, z` has one with room above.
    pub fn spawn_at(&mut self, world: &World, x: i32, z: i32) -> bool {
        let Some(y) = world.surface_y(x, z) else { return false };
        if world.get_block(x, y, z) != GRASS {
            return false;
        }
        let pos = Vec3::new(x as f32 + 0.5, (y + 1) as f32, z as f32 + 0.5);
        if box_collides(world, pos, HALF_WIDTH, HEIGHT) {
            return false;
        }
        let (yaw, timer, call) = (self.rand() * std::f32::consts::TAU, 1.0 + self.rand() * 3.0, 4.0 + self.rand() * 16.0);
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.mobs.push(Mob {
            id,
            pos,
            yaw,
            walk: 0.0,
            swing: 0.0,
            vel: Vec3::ZERO,
            target_yaw: yaw,
            walking: false,
            timer,
            flee: 0.0,
            flee_from: pos,
            call,
            on_ground: false,
        });
        true
    }

    /// Spawning around the players, despawning far from all of them, and
    /// behaviour. `daylight` (0..1) gates spawning. Returns the ids of the
    /// mosslings that chirped this step.
    pub fn update(&mut self, world: &World, players: &[Vec3], daylight: f32, dt: f32) -> Vec<u32> {
        if dt <= 0.0 || players.is_empty() {
            return Vec::new();
        }
        self.mobs.retain(|m| {
            players.iter().any(|&p| horizontal(m.pos - p) < DESPAWN) && world.is_loaded(m.pos.x.floor() as i32, m.pos.z.floor() as i32)
        });
        self.spawn_timer -= dt;
        if self.spawn_timer <= 0.0 {
            self.spawn_timer = 1.5 / players.len() as f32;
            let p = players[(self.rand() * players.len() as f32) as usize % players.len()];
            let near = self.mobs.iter().filter(|m| horizontal(m.pos - p) < SPAWN_MAX + 8.0).count();
            if near < PER_PLAYER && daylight > 0.35 {
                let a = self.rand() * std::f32::consts::TAU;
                let r = SPAWN_MIN + self.rand() * (SPAWN_MAX - SPAWN_MIN);
                let (x, z) = ((p.x + a.cos() * r).floor() as i32, (p.z + a.sin() * r).floor() as i32);
                // A small herd: up to three on the same patch.
                let herd = 1 + (self.rand() * 3.0) as i32;
                for k in 0..herd {
                    if near + (k as usize) < PER_PLAYER {
                        self.spawn_at(world, x + k * 2, z + (k % 2) * 2);
                    }
                }
            }
        }
        let mut calls = Vec::new();
        for i in 0..self.mobs.len() {
            let r = [self.rand(), self.rand(), self.rand()];
            let m = &mut self.mobs[i];
            let nearest = players.iter().copied().min_by(|a, b| horizontal(*a - m.pos).total_cmp(&horizontal(*b - m.pos))).unwrap();
            m.think(world, nearest, r, dt);
            m.call -= dt;
            if m.call <= 0.0 {
                m.call = 8.0 + r[0] * 18.0;
                calls.push(m.id);
            }
        }
        calls
    }

    /// The nearest mossling a ray (origin, unit direction) hits within `reach`.
    pub fn pick(&self, origin: Vec3, dir: Vec3, reach: f32) -> Option<(u32, f32)> {
        self.mobs
            .iter()
            .filter_map(|m| {
                let lo = m.pos - Vec3::new(HALF_WIDTH, 0.0, HALF_WIDTH);
                let hi = m.pos + Vec3::new(HALF_WIDTH, HEIGHT, HALF_WIDTH);
                ray_box(origin, dir, lo, hi).filter(|&t| t <= reach).map(|t| (m.id, t))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Knocks mossling `id` back along `dir` and makes it run away from
    /// `from` for a few seconds. False if there is no such mossling.
    pub fn knock(&mut self, id: u32, dir: Vec3, from: Vec3) -> bool {
        let Some(m) = self.mobs.iter_mut().find(|m| m.id == id) else { return false };
        let push = Vec3::new(dir.x, 0.0, dir.z).normalize();
        m.vel = push * 7.0 + Vec3::new(0.0, 5.5, 0.0);
        m.flee = 3.0;
        m.flee_from = from;
        m.walking = true;
        m.target_yaw = push.x.atan2(push.z);
        true
    }
}

impl Mob {
    fn think(&mut self, world: &World, player: Vec3, r: [f32; 3], dt: f32) {
        let to_player = player - self.pos;
        self.timer -= dt;
        self.flee -= dt;
        if self.flee > 0.0 {
            let away = self.pos - self.flee_from;
            self.walking = true;
            self.target_yaw = away.x.atan2(away.z);
        } else if self.timer <= 0.0 {
            self.walking = r[0] < 0.55;
            self.timer = if self.walking { 2.0 + r[1] * 3.0 } else { 1.0 + r[1] * 3.5 };
            if self.walking {
                self.target_yaw = r[2] * std::f32::consts::TAU;
            }
        }
        if !self.walking && horizontal(to_player) < 5.0 && self.flee <= 0.0 {
            self.target_yaw = to_player.x.atan2(to_player.z); // curious: look at the player
        }

        let mut d = (self.target_yaw - self.yaw).rem_euclid(std::f32::consts::TAU);
        if d > std::f32::consts::PI {
            d -= std::f32::consts::TAU;
        }
        self.yaw += d * (dt * 6.0).min(1.0);
        let fwd = Vec3::new(self.yaw.sin(), 0.0, self.yaw.cos());

        // Never walk into water or off a drop of more than two blocks.
        if self.walking && self.on_ground {
            let ahead = self.pos + fwd * 0.8;
            let (ax, az, fy) = (ahead.x.floor() as i32, ahead.z.floor() as i32, self.pos.y.floor() as i32);
            let water = block::is_water(world.get_block(ax, fy, az)) || block::is_water(world.get_block(ax, fy - 1, az));
            let cliff = (1..=3).all(|k| !world.is_solid_at(ax, fy - k, az));
            if water || cliff {
                self.target_yaw += std::f32::consts::PI * (0.6 + r[0] * 0.8);
                self.walking = self.flee > 0.0;
            }
        }

        let speed = if !self.walking { 0.0 } else if self.flee > 0.0 { RUN } else { WALK };
        let k = (if self.on_ground { 10.0 } else { 2.0 } * dt).min(1.0);
        self.vel.x += (fwd.x * speed - self.vel.x) * k;
        self.vel.z += (fwd.z * speed - self.vel.z) * k;
        self.vel.y = (self.vel.y - GRAVITY * dt).max(-40.0);
        let wanted = horizontal(self.vel);
        let before = self.pos;
        self.on_ground = move_box(world, &mut self.pos, &mut self.vel, HALF_WIDTH, HEIGHT, dt);
        // Blocked while walking on the ground: hop up the step.
        let moved = horizontal(self.pos - before);
        if self.on_ground && speed > 0.0 && wanted > 0.5 && moved < wanted * dt * 0.3 {
            self.vel.y = JUMP;
        }
        self.walk += moved * 5.0;
        self.swing += (((moved / dt.max(1e-4)) / 2.0).min(1.0) - self.swing) * (dt * 10.0).min(1.0);
    }
}

/// How much daylight there is at a time of day (0 = sunrise, 0.25 = noon),
/// 0..1: the same sun the client draws.
pub fn daylight(time: f32) -> f32 {
    let a = time.rem_euclid(1.0) * std::f32::consts::TAU;
    (Vec3::new(a.cos(), a.sin(), 0.3).normalize().y * 4.0).clamp(0.0, 1.0)
}

/// Slab-test ray vs axis-aligned box: entry distance, if it hits.
pub fn ray_box(o: Vec3, d: Vec3, lo: Vec3, hi: Vec3) -> Option<f32> {
    let (mut t0, mut t1) = (0.0f32, f32::MAX);
    for a in 0..3 {
        let (oa, da) = (o.get(a), d.get(a));
        if da.abs() < 1e-9 {
            if oa < lo.get(a) || oa > hi.get(a) {
                return None;
            }
            continue;
        }
        let (mut n, mut f) = ((lo.get(a) - oa) / da, (hi.get(a) - oa) / da);
        if n > f {
            std::mem::swap(&mut n, &mut f);
        }
        t0 = t0.max(n);
        t1 = t1.min(f);
        if t0 > t1 {
            return None;
        }
    }
    Some(t0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_hits_the_box_in_front_only() {
        let (lo, hi) = (Vec3::new(-0.5, 0.0, 4.0), Vec3::new(0.5, 1.0, 5.0));
        let t = ray_box(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.0, 1.0), lo, hi).unwrap();
        assert!((t - 4.0).abs() < 1e-5);
        assert!(ray_box(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.0, -1.0), lo, hi).is_none(), "behind");
        assert!(ray_box(Vec3::new(2.0, 0.5, 0.0), Vec3::new(0.0, 0.0, 1.0), lo, hi).is_none(), "beside");
    }
}
