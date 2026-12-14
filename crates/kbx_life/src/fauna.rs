//! The creatures of Kebitx Craft, all peaceful:
//!
//! - **Mosslings** live on grass: curious, they look at whoever comes close.
//! - **Dunehoppers** live on sand: shy, they leap away before you reach them.
//! - **Frosthorns** live on snow: big and slow, they keep to their herd and
//!   do not run when hit.
//! - **Glimmers** fly over grass at night, gather around lamps, and rise out
//!   of sight at dawn.
//! - **Fernstags** graze in herds and run when hit. **Pebblets** are stones
//!   of the mountains that walk. **Skylarks** fly in flocks by day.
//!   **Finlings** swim, **shellbacks** crawl on beaches, and **duskfoxes**
//!   come out at night.
//!
//! Pure simulation: drawing and sound are the client's business (`update`
//! says who called).

use kbx_math::{Rng, Vec3, angle_to};
use kbx_voxel::World;
use kbx_voxel::block::{self, LAMP};

use crate::physics::{GRAVITY, box_collides, move_box, unbury};
use crate::species::{self, Behaviour, Species};

/// A kind of creature: an index into `species`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Kind(pub u8);

impl Kind {
    pub const MOSSLING: Kind = Kind(0);
    pub const DUNEHOPPER: Kind = Kind(1);
    pub const FROSTHORN: Kind = Kind(2);
    pub const GLIMMER: Kind = Kind(3);

    /// The game's own.
    pub fn game() -> impl Iterator<Item = Kind> {
        (0..species::GAME as u8).map(Kind)
    }

    /// A kind that exists.
    pub fn from_u8(v: u8) -> Option<Kind> {
        species::get(v).map(|_| Kind(v))
    }

    pub fn species(self) -> &'static Species {
        species::get(self.0).unwrap_or_else(|| species::get(0).unwrap())
    }

    pub fn flies(self) -> bool {
        self.species().behaviour == Behaviour::Flying
    }

    pub fn swims(self) -> bool {
        self.species().behaviour == Behaviour::Swimming
    }

    /// How big one of them is (1 = as its species says): no two are the
    /// same, and one in six of those that walk is a young one.
    pub fn size_of(self, id: u32) -> f32 {
        let h = id.wrapping_mul(0x9E37_79B9) >> 16;
        let young = h % 6 == 0 && !self.flies() && !self.swims();
        if young {
            0.52 + (h >> 8) as f32 * 0.0005
        } else {
            0.86 + (h >> 8) as f32 * 0.0012
        }
    }

    /// The box it fills with its feet at `pos`.
    pub fn bounds(self, pos: Vec3) -> (Vec3, Vec3) {
        let t = self.species();
        (
            pos - Vec3::new(t.half_width, 0.0, t.half_width),
            pos + Vec3::new(t.half_width, t.height, t.half_width),
        )
    }

    /// Advances the limbs: the walking phase (radians) and how much they
    /// move (0..1), for `moved` blocks in `dt` seconds. Wings and fins never
    /// rest: for them the stride is per second.
    pub fn animate(self, walk: &mut f32, swing: &mut f32, moved: f32, dt: f32) {
        if self.flies() || self.swims() {
            let beat = if self.species().stride > 0.0 {
                self.species().stride
            } else {
                45.0
            };
            // (A whole number of turns of every movement: no jump.)
            *walk = (*walk + dt * beat) % (std::f32::consts::TAU * 10.0);
            *swing = 1.0;
            return;
        }
        *walk += moved * self.species().stride;
        *swing += (((moved / dt.max(1e-4)) / 2.0).min(1.0) - *swing) * (dt * 10.0).min(1.0);
    }
}

/// At most this many of each group (ground animals, glimmers) per player,
/// appearing 20-44 blocks away and gone beyond 72 blocks from every player.
const PER_PLAYER: usize = 10;
const SPAWN_MIN: f32 = 20.0;
const SPAWN_MAX: f32 = 44.0;
const DESPAWN: f32 = 72.0;
/// Daylight below which glimmers come out, and above which they leave.
const DUSK: f32 = 0.2;
const DAWN: f32 = 0.35;

pub struct Mob {
    pub id: u32,
    pub kind: Kind,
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
    /// Glimmers: the lamp it is drawn to.
    lamp: Option<Vec3>,
    /// Swimmers: how fast it goes up.
    rise: f32,
}

pub struct Herd {
    pub mobs: Vec<Mob>,
    rng: Rng,
    spawn_timer: f32,
    next_id: u32,
}

fn horizontal(v: Vec3) -> f32 {
    (v.x * v.x + v.z * v.z).sqrt()
}

impl Herd {
    pub fn new(seed: u32) -> Herd {
        Herd {
            mobs: Vec::new(),
            rng: Rng::new(seed),
            spawn_timer: 0.0,
            next_id: 1,
        }
    }

    /// Uniform in [0, 1).
    fn rand(&mut self) -> f32 {
        self.rng.unit()
    }

    pub fn get(&self, id: u32) -> Option<&Mob> {
        self.mobs.iter().find(|m| m.id == id)
    }

    /// Turns creature `id` towards a point, at rest for a few seconds.
    pub fn face(&mut self, id: u32, point: Vec3) {
        if let Some(m) = self.mobs.iter_mut().find(|m| m.id == id) {
            let d = point - m.pos;
            m.yaw = d.x.atan2(d.z);
            (m.target_yaw, m.walking, m.timer) = (m.yaw, false, 4.0);
        }
    }

    /// Places a creature that lives on the surface at `x, z` and comes out at
    /// this time (night or day), if there is one and it fits.
    pub fn spawn_at(&mut self, world: &World, x: i32, z: i32) -> Option<u32> {
        self.spawn_when(world, x, z, false)
    }

    fn spawn_when(&mut self, world: &World, x: i32, z: i32, night: bool) -> Option<u32> {
        let y = world.surface_y(x, z)?;
        let ground = if block::is_water(world.get_block(x, y + 1, z)) {
            block::WATER
        } else {
            world.get_block(x, y, z)
        };
        let fit: Vec<u8> = species::all()
            .iter()
            .enumerate()
            .filter(|(_, s)| s.night == night && s.lives_on.contains(&ground))
            .map(|(i, _)| i as u8)
            .collect();
        let pick = *fit.get((self.rand() * fit.len() as f32) as usize)?;
        self.place(Kind(pick), world, x, z)
    }

    /// Places a creature of `kind` on the surface at `x, z`, whatever it is
    /// made of, if there is room above.
    pub fn place(&mut self, kind: Kind, world: &World, x: i32, z: i32) -> Option<u32> {
        let y = world.surface_y(x, z)?;
        let t = kind.species();
        // Swimmers start half way up the water.
        let deep = (1..24)
            .take_while(|k| block::is_water(world.get_block(x, y + k, z)))
            .count();
        let above = if kind.flies() {
            2.5
        } else if kind.swims() {
            1.0 + deep as f32 * 0.4
        } else {
            1.0
        };
        let pos = Vec3::new(x as f32 + 0.5, y as f32 + above, z as f32 + 0.5);
        let suits = if kind.swims() { deep >= 2 } else { deep == 0 };
        if box_collides(world, pos, t.half_width, t.height) || !suits {
            return None;
        }
        let (yaw, timer, call) = (
            self.rand() * std::f32::consts::TAU,
            1.0 + self.rand() * 3.0,
            4.0 + self.rand() * 16.0,
        );
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.mobs.push(Mob {
            id,
            kind,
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
            lamp: None,
            rise: 0.0,
        });
        Some(id)
    }

    /// Spawning around the players, despawning far from all of them, and
    /// behaviour. `daylight` (0..1) decides who comes out. Returns the ids of
    /// the creatures that called this step.
    pub fn update(&mut self, world: &World, players: &[Vec3], daylight: f32, dt: f32) -> Vec<u32> {
        if dt <= 0.0 || players.is_empty() {
            return Vec::new();
        }
        self.mobs.retain(|m| {
            let (x, z) = (m.pos.x.floor() as i32, m.pos.z.floor() as i32);
            let near = players.iter().any(|&p| horizontal(m.pos - p) < DESPAWN);
            // Out of their hours, those that fly rise until they are lost
            // from sight, and those of the night leave if nobody is near.
            let t = m.kind.species();
            let gone = out_of_hours(t, daylight)
                && if m.kind.flies() {
                    m.pos.y > world.surface_y(x, z).unwrap_or(0) as f32 + 24.0
                } else {
                    t.night && !players.iter().any(|&p| horizontal(m.pos - p) < SPAWN_MIN)
                };
            near && !gone && world.is_loaded(x, z)
        });
        self.spawn_timer -= dt;
        if self.spawn_timer <= 0.0 {
            self.spawn_timer = 1.5 / players.len() as f32;
            let p = players[(self.rand() * players.len() as f32) as usize % players.len()];
            let night = daylight < DUSK;
            let near = self
                .mobs
                .iter()
                .filter(|m| {
                    m.kind.species().night == night && horizontal(m.pos - p) < SPAWN_MAX + 8.0
                })
                .count();
            if night || daylight > DAWN {
                let a = self.rand() * std::f32::consts::TAU;
                let r = SPAWN_MIN + self.rand() * (SPAWN_MAX - SPAWN_MIN);
                let (x, z) = (
                    (p.x + a.cos() * r).floor() as i32,
                    (p.z + a.sin() * r).floor() as i32,
                );
                // A small herd: up to three on the same patch.
                let herd = 1 + (self.rand() * 3.0) as i32;
                for k in 0..herd {
                    if near + (k as usize) < PER_PLAYER {
                        let (x, z) = (x + k * 2, z + (k % 2) * 2);
                        self.spawn_when(world, x, z, night);
                    }
                }
            }
        }
        let mut calls = Vec::new();
        for i in 0..self.mobs.len() {
            let r = [self.rand(), self.rand(), self.rand()];
            // The rest of its herd: the nearest of its kind.
            let (kind, pos) = (self.mobs[i].kind, self.mobs[i].pos);
            let flock = kind.flies() && !kind.species().night;
            let mate = (kind.species().behaviour == Behaviour::Herd || flock)
                .then(|| {
                    self.mobs
                        .iter()
                        .filter(|m| m.kind == kind && m.id != self.mobs[i].id)
                        .map(|m| m.pos)
                })
                .and_then(|others| {
                    others.min_by(|a, b| horizontal(*a - pos).total_cmp(&horizontal(*b - pos)))
                });
            let m = &mut self.mobs[i];
            let nearest = players
                .iter()
                .copied()
                .min_by(|a, b| horizontal(*a - m.pos).total_cmp(&horizontal(*b - m.pos)))
                .unwrap();
            if kind.flies() {
                m.fly(world, nearest, mate, daylight, r, dt);
            } else if kind.swims() {
                m.swim(world, nearest, r, dt);
            } else {
                m.think(world, nearest, mate, r, dt);
            }
            m.call -= dt;
            if m.call <= 0.0 {
                let [least, more] = kind.species().call;
                m.call = least + r[0] * more;
                calls.push(m.id);
            }
        }
        calls
    }

    /// The nearest creature a ray (origin, unit direction) hits within `reach`.
    pub fn pick(&self, origin: Vec3, dir: Vec3, reach: f32) -> Option<(u32, f32)> {
        self.mobs
            .iter()
            .filter_map(|m| {
                let (lo, hi) = m.kind.bounds(m.pos);
                ray_box(origin, dir, lo, hi)
                    .filter(|&t| t <= reach)
                    .map(|t| (m.id, t))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Knocks creature `id` back along `dir`; most then run away from `from`
    /// for a few seconds. False if there is no such creature.
    pub fn knock(&mut self, id: u32, dir: Vec3, from: Vec3) -> bool {
        let Some(m) = self.mobs.iter_mut().find(|m| m.id == id) else {
            return false;
        };
        let push = Vec3::new(dir.x, 0.0, dir.z).normalize();
        let t = m.kind.species();
        m.vel = (push * 7.0 + Vec3::new(0.0, 5.5, 0.0)) * t.knock;
        m.flee = t.flee;
        m.flee_from = from;
        if t.flee > 0.0 {
            m.walking = true;
            m.target_yaw = push.x.atan2(push.z);
        } else {
            // It stands its ground, and turns to see who did that.
            m.walking = false;
            m.timer = 3.0;
            m.target_yaw = (-push.x).atan2(-push.z);
        }
        true
    }
}

impl Mob {
    /// An animal on its feet. `mate`: the nearest of its herd.
    fn think(&mut self, world: &World, player: Vec3, mate: Option<Vec3>, r: [f32; 3], dt: f32) {
        let t = self.kind.species();
        let hopper = t.behaviour == Behaviour::Shy;
        let to_player = player - self.pos;
        if hopper && self.flee <= 0.0 && to_player.length() < 7.0 {
            (self.flee, self.flee_from) = (1.5, player); // shy: never lets you close
        }
        self.timer -= dt;
        self.flee -= dt;
        if self.flee > 0.0 {
            let away = self.pos - self.flee_from;
            self.walking = true;
            self.target_yaw = away.x.atan2(away.z);
        } else if self.timer <= 0.0 {
            self.walking = r[0] < 0.55;
            self.timer = if self.walking {
                2.0 + r[1] * 3.0
            } else {
                1.0 + r[1] * 3.5
            };
            if self.walking {
                self.target_yaw = r[2] * std::f32::consts::TAU;
                if let Some(d) = mate.map(|m| m - self.pos).filter(|&d| horizontal(d) > 6.0) {
                    self.target_yaw = d.x.atan2(d.z); // back to the herd
                }
            }
        }
        if !self.walking && horizontal(to_player) < 5.0 && self.flee <= 0.0 {
            self.target_yaw = to_player.x.atan2(to_player.z); // curious: look at the player
        }

        let fwd = self.turn(
            if t.behaviour == Behaviour::Herd {
                2.5
            } else {
                6.0
            },
            dt,
        );

        // Never walk into water or off a drop of more than two blocks.
        if self.walking && self.on_ground {
            let ahead = self.pos + fwd * (t.half_width + 0.45);
            let (ax, az, fy) = (
                ahead.x.floor() as i32,
                ahead.z.floor() as i32,
                self.pos.y.floor() as i32,
            );
            let water = block::is_water(world.get_block(ax, fy, az))
                || block::is_water(world.get_block(ax, fy - 1, az));
            let cliff = (1..=3).all(|k| !world.is_solid_at(ax, fy - k, az));
            if water || cliff {
                self.target_yaw += std::f32::consts::PI * (0.6 + r[0] * 0.8);
                self.walking = self.flee > 0.0;
            }
        }

        let speed = if !self.walking {
            0.0
        } else if self.flee > 0.0 {
            t.run
        } else {
            t.walk
        };
        let k = (if self.on_ground { 10.0 } else { 2.0 } * dt).min(1.0);
        self.vel.x += (fwd.x * speed - self.vel.x) * k;
        self.vel.z += (fwd.z * speed - self.vel.z) * k;
        self.vel.y = (self.vel.y - GRAVITY * dt).max(-40.0);
        let wanted = horizontal(self.vel);
        let before = self.pos;
        unbury(world, &mut self.pos, t.half_width, t.height);
        self.on_ground = move_box(
            world,
            &mut self.pos,
            &mut self.vel,
            t.half_width,
            t.height,
            dt,
        );
        // Blocked while walking on the ground: hop up the step.
        let moved = horizontal(self.pos - before);
        if self.on_ground && speed > 0.0 && wanted > 0.5 && moved < wanted * dt * 0.3 {
            self.vel.y = t.jump;
        } else if hopper && self.on_ground && speed > 0.0 {
            self.vel.y = if self.flee > 0.0 { 6.5 } else { 4.5 }; // it only knows how to leap
        }
        self.kind
            .animate(&mut self.walk, &mut self.swing, moved, dt);
    }

    /// Turns towards `target_yaw`; returns the new direction.
    fn turn(&mut self, rate: f32, dt: f32) -> Vec3 {
        self.yaw += angle_to(self.yaw, self.target_yaw) * (dt * rate).min(1.0);
        Vec3::new(self.yaw.sin(), 0.0, self.yaw.cos())
    }

    /// A fish: wanders about, up and down, without leaving the water.
    fn swim(&mut self, world: &World, player: Vec3, r: [f32; 3], dt: f32) {
        let t = self.kind.species();
        self.timer -= dt;
        self.flee -= dt;
        let wet = |p: Vec3| {
            block::is_water(world.get_block(
                p.x.floor() as i32,
                p.y.floor() as i32,
                p.z.floor() as i32,
            ))
        };
        if self.flee <= 0.0 && (player - self.pos).length() < 3.0 {
            (self.flee, self.flee_from) = (1.2, player);
        }
        if self.flee > 0.0 {
            let away = self.pos - self.flee_from;
            self.target_yaw = away.x.atan2(away.z);
        } else if self.timer <= 0.0 {
            self.timer = 1.0 + r[1] * 3.0;
            self.target_yaw = self.yaw + (r[2] - 0.5) * 2.4;
            self.rise = (r[0] - 0.5) * 0.9;
        }
        let fwd = self.turn(4.0, dt);
        let up = |v: f32| Vec3::new(0.0, v, 0.0);
        let middle = self.pos + up(t.height * 0.5);
        if !wet(middle + fwd * 0.9) {
            self.target_yaw += std::f32::consts::PI * (0.5 + r[0] * 0.5) * dt * 8.0; // the shore
        }
        let rise = if !wet(middle + up(0.6)) {
            -0.5
        } else if !wet(middle - up(0.6)) {
            0.4
        } else {
            self.rise
        };
        if wet(middle) {
            let speed = if self.flee > 0.0 { t.run } else { t.walk };
            let want = Vec3::new(fwd.x * speed, rise, fwd.z * speed);
            self.vel += (want - self.vel) * (3.0 * dt).min(1.0);
        } else {
            self.vel.y -= GRAVITY * dt; // out of the water: back down
        }
        let before = self.pos;
        move_box(
            world,
            &mut self.pos,
            &mut self.vel,
            t.half_width,
            t.height,
            dt,
        );
        self.kind.animate(
            &mut self.walk,
            &mut self.swing,
            horizontal(self.pos - before),
            dt,
        );
    }

    /// By night it drifts over the ground, around a lamp if there is one
    /// near, or towards the player to have a look; by day it flies higher,
    /// with its flock (`mate`: the nearest).
    fn fly(
        &mut self,
        world: &World,
        player: Vec3,
        mate: Option<Vec3>,
        daylight: f32,
        r: [f32; 3],
        dt: f32,
    ) {
        let t = self.kind.species();
        self.timer -= dt;
        self.flee -= dt;
        let (x, y, z) = (
            self.pos.x.floor() as i32,
            self.pos.y.floor() as i32,
            self.pos.z.floor() as i32,
        );
        if self.timer <= 0.0 {
            self.timer = 1.5 + r[1] * 2.0;
            self.lamp = if t.night {
                nearest_lamp(world, [x, y, z])
            } else {
                None
            };
            self.target_yaw = match mate.map(|m| m - self.pos).filter(|&d| horizontal(d) > 5.0) {
                Some(d) => d.x.atan2(d.z),
                None if t.night => r[2] * std::f32::consts::TAU,
                None => self.yaw + (r[2] - 0.5) * 1.6, // wide turns
            };
        }
        let ground = world.surface_y(x, z).unwrap_or(0) as f32 + 1.0;
        let mut height = ground + if t.night { 1.6 } else { 6.0 } + (self.id % 5) as f32 * 0.5;
        let to = self.lamp.unwrap_or(player) - self.pos;
        let (close, sight) = if self.lamp.is_some() {
            (1.3, 12.0)
        } else {
            (3.5, 10.0)
        };
        if self.flee > 0.0 {
            let away = self.pos - self.flee_from;
            self.target_yaw = away.x.atan2(away.z);
        } else if t.night && horizontal(to) < sight && daylight < DAWN {
            // Circles it: straight in from afar, sideways once close.
            let side = if self.id % 2 == 0 { 1.0 } else { -1.0 };
            let out = ((close + 1.0 - horizontal(to)) / 1.0).clamp(0.0, 1.4);
            self.target_yaw = to.x.atan2(to.z) + side * out * std::f32::consts::FRAC_PI_2;
            if let Some(l) = self.lamp {
                height = l.y + 0.4 + (self.id % 3) as f32 * 0.4;
            }
        }
        if out_of_hours(t, daylight) {
            height = self.pos.y + 4.0; // time to go
        }
        let fwd = self.turn(4.0, dt);
        let speed = if self.flee > 0.0 { t.run } else { t.walk };
        let bob = (self.timer * 5.0).sin() * 0.5;
        let want = Vec3::new(
            fwd.x * speed,
            (height - self.pos.y).clamp(-1.5, 1.5) + bob,
            fwd.z * speed,
        );
        self.vel += (want - self.vel) * (3.0 * dt).min(1.0);
        let wanted = horizontal(self.vel);
        let before = self.pos;
        move_box(
            world,
            &mut self.pos,
            &mut self.vel,
            t.half_width,
            t.height,
            dt,
        );
        let moved = horizontal(self.pos - before);
        if wanted > 0.5 && moved < wanted * dt * 0.3 {
            self.vel.y = 2.5; // over the obstacle
            self.target_yaw += 1.0;
        }
        self.kind
            .animate(&mut self.walk, &mut self.swing, moved, dt);
    }
}

/// Whether a creature that flies or lives by night should be gone by now.
fn out_of_hours(t: &Species, daylight: f32) -> bool {
    if t.night {
        daylight > DAWN
    } else {
        t.behaviour == Behaviour::Flying && daylight < DUSK
    }
}

/// The lamp nearest to a cell, up to 8 blocks away (4 up or down).
fn nearest_lamp(world: &World, c: [i32; 3]) -> Option<Vec3> {
    let mut best: Option<(i32, Vec3)> = None;
    for dy in -4..=4i32 {
        for dz in -8..=8i32 {
            for dx in -8..=8i32 {
                let d = dx * dx + dy * dy + dz * dz;
                let (x, y, z) = (c[0] + dx, c[1] + dy, c[2] + dz);
                if best.is_none_or(|b| d < b.0) && world.get_block(x, y, z) == LAMP {
                    best = Some((d, Vec3::new(x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5)));
                }
            }
        }
    }
    best.map(|b| b.1)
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
    use kbx_voxel::block::{GRASS, SAND, SNOW};

    #[test]
    fn ray_hits_the_box_in_front_only() {
        let (lo, hi) = (Vec3::new(-0.5, 0.0, 4.0), Vec3::new(0.5, 1.0, 5.0));
        let t = ray_box(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.0, 1.0), lo, hi).unwrap();
        assert!((t - 4.0).abs() < 1e-5);
        assert!(
            ray_box(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.0, -1.0), lo, hi).is_none(),
            "behind"
        );
        assert!(
            ray_box(Vec3::new(2.0, 0.5, 0.0), Vec3::new(0.0, 0.0, 1.0), lo, hi).is_none(),
            "beside"
        );
    }

    /// A flat, loaded world: `top` covers everything at height 100.
    fn plain(top: block::Block) -> World {
        let mut w = World::new(7, 2, None);
        w.headless = true;
        for _ in 0..20_000 {
            if w.stream(0, 0, 3).pending == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        for z in -40..40 {
            for x in -40..40 {
                w.set_block(x, 100, z, top);
            }
        }
        w
    }

    fn run(h: &mut Herd, w: &World, player: Vec3, daylight: f32, seconds: f32) -> usize {
        (0..(seconds * 30.0) as usize)
            .map(|_| h.update(w, &[player], daylight, 1.0 / 30.0).len())
            .sum()
    }

    #[test]
    fn each_ground_has_its_animal() {
        for (top, kind) in [
            (GRASS, Kind::MOSSLING),
            (SAND, Kind::DUNEHOPPER),
            (SNOW, Kind::FROSTHORN),
        ] {
            let (w, mut h) = (plain(top), Herd::new(5));
            let player = Vec3::new(0.0, 101.0, 0.0);
            let calls = run(&mut h, &w, player, 1.0, 60.0);
            let here: Vec<_> = h.mobs.iter().filter(|m| m.pos.y > 99.0).collect();
            assert!(
                !here.is_empty() && calls > 0,
                "{kind:?}: {} alive, {calls} calls",
                here.len()
            );
            // (Other tests may register kinds that live there too.)
            assert!(here.iter().any(|m| m.kind == kind), "no {kind:?}");
            for m in &here {
                let t = m.kind.species();
                assert!(
                    t.lives_on.contains(&top) && !t.night,
                    "{:?} does not live here by day",
                    m.kind
                );
                assert!(
                    !box_collides(&w, m.pos, t.half_width, t.height),
                    "{:?} inside a block",
                    m.kind
                );
            }
        }
    }

    #[test]
    fn dunehoppers_run_and_frosthorns_do_not() {
        let w = plain(SAND);
        let player = Vec3::new(0.5, 101.0, 0.5);
        let mut h = Herd::new(9);
        let hopper = h.place(Kind::DUNEHOPPER, &w, 3, 0).unwrap();
        let horn = h.place(Kind::FROSTHORN, &w, -3, 0).unwrap();
        h.knock(horn, Vec3::new(-1.0, 0.0, 0.0), player);
        run(&mut h, &w, player, 1.0, 2.0);
        let far = |h: &Herd, id| horizontal(h.get(id).unwrap().pos - player);
        assert!(
            far(&h, hopper) > 7.0,
            "the dunehopper stayed at {}",
            far(&h, hopper)
        );
        assert!(
            far(&h, horn) < 6.0,
            "the frosthorn went to {}",
            far(&h, horn)
        );
    }

    #[test]
    fn glimmers_gather_at_lamps_and_leave_at_dawn() {
        let mut w = plain(GRASS);
        w.set_block(8, 102, 0, LAMP);
        let mut h = Herd::new(3);
        let ids: Vec<u32> = (0..3)
            .map(|k| h.place(Kind::GLIMMER, &w, 4, k * 3 - 3).unwrap())
            .collect();
        let player = Vec3::new(-30.0, 101.0, 0.0);
        run(&mut h, &w, player, 0.0, 15.0);
        let lamp = Vec3::new(8.5, 102.5, 0.5);
        for &id in &ids {
            let d = (h.get(id).unwrap().pos - lamp).length();
            assert!(d < 5.0, "{d} blocks from the lamp");
        }
        assert!(
            h.mobs.iter().all(|m| m.kind.species().night),
            "only those of the night"
        );
        run(&mut h, &w, player, 1.0, 40.0);
        assert!(
            h.mobs.iter().all(|m| m.kind != Kind::GLIMMER),
            "still here by day"
        );
    }

    /// Fish never leave their pond; foxes come out at night and go by day.
    #[test]
    fn finlings_stay_in_the_water_and_duskfoxes_in_the_dark() {
        let mut w = plain(GRASS);
        for i in 0..11 * 11 * 5 {
            let (x, y, z): (i32, i32, i32) = (i % 11 - 5, 100 - i / 121, i / 11 % 11 - 5);
            let inside = x.abs() < 5 && z.abs() < 5 && y > 96;
            w.set_block(x, y, z, if inside { block::WATER } else { block::STONE });
        }
        let mut h = Herd::new(2);
        let fish: Vec<u32> = (0..4)
            .map(|k| h.place(Kind(7), &w, k - 2, 0).expect("room for a fish"))
            .collect();
        assert_eq!(h.place(Kind(7), &w, 12, 0), None, "a fish on land");
        assert_eq!(
            h.place(Kind::MOSSLING, &w, 0, 0),
            None,
            "a mossling in the pond"
        );
        let start: Vec<Vec3> = fish.iter().map(|&id| h.get(id).unwrap().pos).collect();
        let mut far = 0.0f32;
        for _ in 0..40 {
            run(&mut h, &w, Vec3::new(14.0, 101.0, 0.0), 1.0, 0.5);
            for (&id, s) in fish.iter().zip(&start) {
                let m = h.get(id).unwrap();
                let middle = m.pos.y + 0.1;
                assert!(
                    block::is_water(w.get_block(
                        m.pos.x.floor() as i32,
                        middle.floor() as i32,
                        m.pos.z.floor() as i32
                    )),
                    "out of the water at {:?}",
                    m.pos
                );
                far = far.max((m.pos - *s).length());
            }
        }
        assert!(far > 2.0, "they do not swim: {far}");

        let fox = h.place(Kind(9), &w, 30, 0).unwrap();
        run(&mut h, &w, Vec3::new(0.0, 101.0, 0.0), 0.0, 2.0);
        assert!(h.get(fox).is_some());
        run(&mut h, &w, Vec3::new(0.0, 101.0, 0.0), 1.0, 2.0);
        assert!(h.get(fox).is_none(), "a fox in daylight");
        assert!(
            (0..200).any(|id| Kind(4).size_of(id) < 0.7)
                && (0..200).all(|id| (0.5..1.2).contains(&Kind(4).size_of(id)))
        );
    }

    /// A kind that is only data (as an add-on makes them) lives where it
    /// says and behaves as it says.
    #[test]
    fn kinds_of_add_ons_live_where_they_say() {
        let mut fox = Kind::DUNEHOPPER.species().clone();
        (fox.name, fox.lives_on, fox.behaviour) =
            ("test_snow_fox".into(), vec![SNOW], Behaviour::Shy);
        let id = species::register(fox).unwrap();
        assert!(id as usize >= species::GAME && species::find("test_snow_fox") == Some(id));
        assert_eq!(
            species::register(Kind(id).species().clone()),
            Some(id),
            "registered again, same id"
        );
        let (w, mut h) = (plain(SNOW), Herd::new(11));
        run(&mut h, &w, Vec3::new(0.0, 101.0, 0.0), 1.0, 90.0);
        let here: Vec<Kind> = h
            .mobs
            .iter()
            .filter(|m| m.pos.y > 99.0)
            .map(|m| m.kind)
            .collect();
        assert!(
            here.contains(&Kind(id)) && here.iter().any(|k| (k.0 as usize) < species::GAME),
            "{here:?}"
        );
        assert!(here.iter().all(|k| k.species().lives_on.contains(&SNOW)));
    }
}
