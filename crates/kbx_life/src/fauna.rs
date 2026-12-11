//! The creatures of Kebitx Craft, all peaceful:
//!
//! - **Mosslings** live on grass: curious, they look at whoever comes close.
//! - **Dunehoppers** live on sand: shy, they leap away before you reach them.
//! - **Frosthorns** live on snow: big and slow, they keep to their herd and
//!   do not run when hit.
//! - **Glimmers** fly over grass at night, gather around lamps, and rise out
//!   of sight at dawn.
//!
//! Pure simulation: drawing and sound are the client's business (`update`
//! says who called).

use kbx_math::Vec3;
use kbx_voxel::World;
use kbx_voxel::block::{self, GRASS, LAMP, SAND, SNOW};

use crate::physics::{GRAVITY, box_collides, move_box, unbury};

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Mossling = 0,
    Dunehopper = 1,
    Frosthorn = 2,
    Glimmer = 3,
}

/// What sets the kinds apart.
pub struct Traits {
    pub half_width: f32,
    pub height: f32,
    walk: f32,
    run: f32,
    /// Upward speed to get over a step.
    jump: f32,
    /// How far a hit sends it (1 = a mossling).
    knock: f32,
    /// How long it runs after a hit, in seconds.
    flee: f32,
    /// Seconds between calls: at least, and up to this much more.
    call: [f32; 2],
    /// Radians of the walking cycle per block.
    stride: f32,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Mossling, Kind::Dunehopper, Kind::Frosthorn, Kind::Glimmer];

    pub fn from_u8(v: u8) -> Option<Kind> {
        Kind::ALL.get(v as usize).copied()
    }

    pub fn traits(self) -> &'static Traits {
        match self {
            Kind::Mossling => {
                &Traits { half_width: 0.35, height: 0.9, walk: 1.4, run: 4.2, jump: 6.8, knock: 1.0, flee: 3.0, call: [8.0, 18.0], stride: 5.0 }
            }
            Kind::Dunehopper => {
                &Traits { half_width: 0.25, height: 0.85, walk: 2.6, run: 6.5, jump: 7.6, knock: 1.2, flee: 4.0, call: [10.0, 20.0], stride: 3.0 }
            }
            Kind::Frosthorn => {
                &Traits { half_width: 0.6, height: 1.5, walk: 0.9, run: 0.9, jump: 7.0, knock: 0.3, flee: 0.0, call: [14.0, 26.0], stride: 2.6 }
            }
            Kind::Glimmer => {
                &Traits { half_width: 0.15, height: 0.3, walk: 1.6, run: 5.0, jump: 0.0, knock: 0.8, flee: 2.5, call: [9.0, 20.0], stride: 0.0 }
            }
        }
    }

    /// The kind that lives on a block by day.
    fn of_ground(b: block::Block) -> Option<Kind> {
        match b {
            GRASS => Some(Kind::Mossling),
            SAND => Some(Kind::Dunehopper),
            SNOW => Some(Kind::Frosthorn),
            _ => None,
        }
    }

    /// The box it fills with its feet at `pos`.
    pub fn bounds(self, pos: Vec3) -> (Vec3, Vec3) {
        let t = self.traits();
        (pos - Vec3::new(t.half_width, 0.0, t.half_width), pos + Vec3::new(t.half_width, t.height, t.half_width))
    }

    /// Advances the limbs: the walking phase (radians) and how much they
    /// move (0..1), for `moved` blocks in `dt` seconds. Wings never rest.
    pub fn animate(self, walk: &mut f32, swing: &mut f32, moved: f32, dt: f32) {
        if self == Kind::Glimmer {
            *walk = (*walk + dt * 45.0) % std::f32::consts::TAU;
            *swing = 1.0;
            return;
        }
        *walk += moved * self.traits().stride;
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

    /// Turns creature `id` towards a point, at rest for a few seconds.
    pub fn face(&mut self, id: u32, point: Vec3) {
        if let Some(m) = self.mobs.iter_mut().find(|m| m.id == id) {
            let d = point - m.pos;
            m.yaw = d.x.atan2(d.z);
            (m.target_yaw, m.walking, m.timer) = (m.yaw, false, 4.0);
        }
    }

    /// Places the animal that lives on the surface at `x, z`, if there is one
    /// and it fits.
    pub fn spawn_at(&mut self, world: &World, x: i32, z: i32) -> Option<u32> {
        let y = world.surface_y(x, z)?;
        self.place(Kind::of_ground(world.get_block(x, y, z))?, world, x, z)
    }

    /// Places a creature of `kind` on the surface at `x, z`, whatever it is
    /// made of, if there is room above.
    pub fn place(&mut self, kind: Kind, world: &World, x: i32, z: i32) -> Option<u32> {
        let y = world.surface_y(x, z)?;
        let t = kind.traits();
        let above = if kind == Kind::Glimmer { 2.5 } else { 1.0 };
        let pos = Vec3::new(x as f32 + 0.5, y as f32 + above, z as f32 + 0.5);
        if box_collides(world, pos, t.half_width, t.height) || block::is_water(world.get_block(x, y + 1, z)) {
            return None;
        }
        let (yaw, timer, call) = (self.rand() * std::f32::consts::TAU, 1.0 + self.rand() * 3.0, 4.0 + self.rand() * 16.0);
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
            // Glimmers rise at dawn until they are lost from sight.
            let gone = m.kind == Kind::Glimmer && daylight > DAWN && m.pos.y > world.surface_y(x, z).unwrap_or(0) as f32 + 24.0;
            near && !gone && world.is_loaded(x, z)
        });
        self.spawn_timer -= dt;
        if self.spawn_timer <= 0.0 {
            self.spawn_timer = 1.5 / players.len() as f32;
            let p = players[(self.rand() * players.len() as f32) as usize % players.len()];
            let night = daylight < DUSK;
            let near = self.mobs.iter().filter(|m| (m.kind == Kind::Glimmer) == night && horizontal(m.pos - p) < SPAWN_MAX + 8.0).count();
            if night || daylight > DAWN {
                let a = self.rand() * std::f32::consts::TAU;
                let r = SPAWN_MIN + self.rand() * (SPAWN_MAX - SPAWN_MIN);
                let (x, z) = ((p.x + a.cos() * r).floor() as i32, (p.z + a.sin() * r).floor() as i32);
                // A small herd: up to three on the same patch.
                let herd = 1 + (self.rand() * 3.0) as i32;
                for k in 0..herd {
                    if near + (k as usize) < PER_PLAYER {
                        let (x, z) = (x + k * 2, z + (k % 2) * 2);
                        if !night {
                            self.spawn_at(world, x, z);
                        } else if world.surface_y(x, z).is_some_and(|y| matches!(world.get_block(x, y, z), GRASS | block::LEAVES)) {
                            self.place(Kind::Glimmer, world, x, z);
                        }
                    }
                }
            }
        }
        let mut calls = Vec::new();
        for i in 0..self.mobs.len() {
            let r = [self.rand(), self.rand(), self.rand()];
            // The rest of its herd: the nearest of its kind.
            let (kind, pos) = (self.mobs[i].kind, self.mobs[i].pos);
            let mate = (kind == Kind::Frosthorn)
                .then(|| self.mobs.iter().filter(|m| m.kind == kind && m.id != self.mobs[i].id).map(|m| m.pos))
                .and_then(|others| others.min_by(|a, b| horizontal(*a - pos).total_cmp(&horizontal(*b - pos))));
            let m = &mut self.mobs[i];
            let nearest = players.iter().copied().min_by(|a, b| horizontal(*a - m.pos).total_cmp(&horizontal(*b - m.pos))).unwrap();
            if kind == Kind::Glimmer {
                m.fly(world, nearest, daylight, r, dt);
            } else {
                m.think(world, nearest, mate, r, dt);
            }
            m.call -= dt;
            if m.call <= 0.0 {
                let [least, more] = kind.traits().call;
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
                ray_box(origin, dir, lo, hi).filter(|&t| t <= reach).map(|t| (m.id, t))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Knocks creature `id` back along `dir`; most then run away from `from`
    /// for a few seconds. False if there is no such creature.
    pub fn knock(&mut self, id: u32, dir: Vec3, from: Vec3) -> bool {
        let Some(m) = self.mobs.iter_mut().find(|m| m.id == id) else { return false };
        let push = Vec3::new(dir.x, 0.0, dir.z).normalize();
        let t = m.kind.traits();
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
        let t = self.kind.traits();
        let hopper = self.kind == Kind::Dunehopper;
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
            self.timer = if self.walking { 2.0 + r[1] * 3.0 } else { 1.0 + r[1] * 3.5 };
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

        let fwd = self.turn(if self.kind == Kind::Frosthorn { 2.5 } else { 6.0 }, dt);

        // Never walk into water or off a drop of more than two blocks.
        if self.walking && self.on_ground {
            let ahead = self.pos + fwd * (t.half_width + 0.45);
            let (ax, az, fy) = (ahead.x.floor() as i32, ahead.z.floor() as i32, self.pos.y.floor() as i32);
            let water = block::is_water(world.get_block(ax, fy, az)) || block::is_water(world.get_block(ax, fy - 1, az));
            let cliff = (1..=3).all(|k| !world.is_solid_at(ax, fy - k, az));
            if water || cliff {
                self.target_yaw += std::f32::consts::PI * (0.6 + r[0] * 0.8);
                self.walking = self.flee > 0.0;
            }
        }

        let speed = if !self.walking { 0.0 } else if self.flee > 0.0 { t.run } else { t.walk };
        let k = (if self.on_ground { 10.0 } else { 2.0 } * dt).min(1.0);
        self.vel.x += (fwd.x * speed - self.vel.x) * k;
        self.vel.z += (fwd.z * speed - self.vel.z) * k;
        self.vel.y = (self.vel.y - GRAVITY * dt).max(-40.0);
        let wanted = horizontal(self.vel);
        let before = self.pos;
        unbury(world, &mut self.pos, t.half_width, t.height);
        self.on_ground = move_box(world, &mut self.pos, &mut self.vel, t.half_width, t.height, dt);
        // Blocked while walking on the ground: hop up the step.
        let moved = horizontal(self.pos - before);
        if self.on_ground && speed > 0.0 && wanted > 0.5 && moved < wanted * dt * 0.3 {
            self.vel.y = t.jump;
        } else if hopper && self.on_ground && speed > 0.0 {
            self.vel.y = if self.flee > 0.0 { 6.5 } else { 4.5 }; // it only knows how to leap
        }
        self.kind.animate(&mut self.walk, &mut self.swing, moved, dt);
    }

    /// Turns towards `target_yaw`; returns the new direction.
    fn turn(&mut self, rate: f32, dt: f32) -> Vec3 {
        let mut d = (self.target_yaw - self.yaw).rem_euclid(std::f32::consts::TAU);
        if d > std::f32::consts::PI {
            d -= std::f32::consts::TAU;
        }
        self.yaw += d * (dt * rate).min(1.0);
        Vec3::new(self.yaw.sin(), 0.0, self.yaw.cos())
    }

    /// A glimmer: drifts over the ground, around a lamp if there is one near,
    /// or towards the player to have a look.
    fn fly(&mut self, world: &World, player: Vec3, daylight: f32, r: [f32; 3], dt: f32) {
        let t = self.kind.traits();
        self.timer -= dt;
        self.flee -= dt;
        let (x, y, z) = (self.pos.x.floor() as i32, self.pos.y.floor() as i32, self.pos.z.floor() as i32);
        if self.timer <= 0.0 {
            self.timer = 1.5 + r[1] * 2.0;
            self.lamp = nearest_lamp(world, [x, y, z]);
            self.target_yaw = r[2] * std::f32::consts::TAU;
        }
        let ground = world.surface_y(x, z).unwrap_or(0) as f32 + 1.0;
        let mut height = ground + 1.6 + (self.id % 5) as f32 * 0.5;
        let to = self.lamp.unwrap_or(player) - self.pos;
        let (close, sight) = if self.lamp.is_some() { (1.3, 12.0) } else { (3.5, 10.0) };
        if self.flee > 0.0 {
            let away = self.pos - self.flee_from;
            self.target_yaw = away.x.atan2(away.z);
        } else if horizontal(to) < sight && daylight < DAWN {
            // Circles it: straight in from afar, sideways once close.
            let side = if self.id % 2 == 0 { 1.0 } else { -1.0 };
            let out = ((close + 1.0 - horizontal(to)) / 1.0).clamp(0.0, 1.4);
            self.target_yaw = to.x.atan2(to.z) + side * out * std::f32::consts::FRAC_PI_2;
            if let Some(l) = self.lamp {
                height = l.y + 0.4 + (self.id % 3) as f32 * 0.4;
            }
        }
        if daylight > DAWN {
            height = self.pos.y + 4.0; // time to go
        }
        let fwd = self.turn(4.0, dt);
        let speed = if self.flee > 0.0 { t.run } else { t.walk };
        let bob = (self.timer * 5.0).sin() * 0.5;
        let want = Vec3::new(fwd.x * speed, (height - self.pos.y).clamp(-1.5, 1.5) + bob, fwd.z * speed);
        self.vel += (want - self.vel) * (3.0 * dt).min(1.0);
        let wanted = horizontal(self.vel);
        let before = self.pos;
        move_box(world, &mut self.pos, &mut self.vel, t.half_width, t.height, dt);
        let moved = horizontal(self.pos - before);
        if wanted > 0.5 && moved < wanted * dt * 0.3 {
            self.vel.y = 2.5; // over the obstacle
            self.target_yaw += 1.0;
        }
        self.kind.animate(&mut self.walk, &mut self.swing, moved, dt);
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

    #[test]
    fn ray_hits_the_box_in_front_only() {
        let (lo, hi) = (Vec3::new(-0.5, 0.0, 4.0), Vec3::new(0.5, 1.0, 5.0));
        let t = ray_box(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.0, 1.0), lo, hi).unwrap();
        assert!((t - 4.0).abs() < 1e-5);
        assert!(ray_box(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.0, -1.0), lo, hi).is_none(), "behind");
        assert!(ray_box(Vec3::new(2.0, 0.5, 0.0), Vec3::new(0.0, 0.0, 1.0), lo, hi).is_none(), "beside");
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
        (0..(seconds * 30.0) as usize).map(|_| h.update(w, &[player], daylight, 1.0 / 30.0).len()).sum()
    }

    #[test]
    fn each_ground_has_its_animal() {
        for (top, kind) in [(GRASS, Kind::Mossling), (SAND, Kind::Dunehopper), (SNOW, Kind::Frosthorn)] {
            let (w, mut h) = (plain(top), Herd::new(5));
            let player = Vec3::new(0.0, 101.0, 0.0);
            let calls = run(&mut h, &w, player, 1.0, 60.0);
            let here: Vec<_> = h.mobs.iter().filter(|m| m.pos.y > 99.0).collect();
            assert!(!here.is_empty() && calls > 0, "{kind:?}: {} alive, {calls} calls", here.len());
            assert!(here.iter().all(|m| m.kind == kind), "{kind:?} expected");
            for m in &here {
                assert!(!box_collides(&w, m.pos, kind.traits().half_width, kind.traits().height), "{kind:?} inside a block");
            }
        }
    }

    #[test]
    fn dunehoppers_run_and_frosthorns_do_not() {
        let w = plain(SAND);
        let player = Vec3::new(0.5, 101.0, 0.5);
        let mut h = Herd::new(9);
        let hopper = h.place(Kind::Dunehopper, &w, 3, 0).unwrap();
        let horn = h.place(Kind::Frosthorn, &w, -3, 0).unwrap();
        h.knock(horn, Vec3::new(-1.0, 0.0, 0.0), player);
        run(&mut h, &w, player, 1.0, 2.0);
        let far = |h: &Herd, id| horizontal(h.get(id).unwrap().pos - player);
        assert!(far(&h, hopper) > 7.0, "the dunehopper stayed at {}", far(&h, hopper));
        assert!(far(&h, horn) < 6.0, "the frosthorn went to {}", far(&h, horn));
    }

    #[test]
    fn glimmers_gather_at_lamps_and_leave_at_dawn() {
        let mut w = plain(GRASS);
        w.set_block(8, 102, 0, LAMP);
        let mut h = Herd::new(3);
        let ids: Vec<u32> = (0..3).map(|k| h.place(Kind::Glimmer, &w, 4, k * 3 - 3).unwrap()).collect();
        let player = Vec3::new(-30.0, 101.0, 0.0);
        run(&mut h, &w, player, 0.0, 15.0);
        let lamp = Vec3::new(8.5, 102.5, 0.5);
        for &id in &ids {
            let d = (h.get(id).unwrap().pos - lamp).length();
            assert!(d < 5.0, "{d} blocks from the lamp");
        }
        assert!(h.mobs.iter().all(|m| m.kind == Kind::Glimmer), "only glimmers at night");
        run(&mut h, &w, player, 1.0, 40.0);
        assert!(h.mobs.iter().all(|m| m.kind != Kind::Glimmer), "still here by day");
    }
}
