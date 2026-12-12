//! The world changes by itself:
//!
//! - **Falling blocks:** sand without support falls with real acceleration,
//!   sinks through water, and settles where it lands, one block after another.
//! - **Grass** spreads to open dirt next to it, and dies under a block.
//! - **Leaves** wither once the tree that held them is gone.
//!
//! Like water, it is driven by what changes: a still world costs nothing but
//! a few random looks at the surface. The server runs it online.

use std::collections::{HashSet, VecDeque};

use crate::block::{
    AIR, Block, DIRT, GRASS, falls, is_leaves, is_log, is_solid, is_water, opacity,
};
use crate::chunk::CHUNK_W;
use crate::world::World;
use kbx_math::Rng;

const GRAVITY: f32 = 28.0;
const MAX_SPEED: f32 = 40.0;
/// Water slows them down to this.
const SINK_SPEED: f32 = 4.0;
/// Seconds between one loose block and the next above it.
const LOOSE_TICK: f32 = 0.05;
/// More blocks than this in the air at once wait their turn.
const MAX_FALLING: usize = 400;
/// Leaves further than this from any trunk wither.
const HOLD: i32 = 4;

/// A block in the air.
#[derive(Clone, Copy, Debug)]
pub struct Falling {
    pub block: Block,
    pub x: i32,
    pub z: i32,
    /// Height of its bottom.
    pub y: f32,
    vel: f32,
    /// Only a picture of what the server simulates.
    ghost: bool,
}

#[derive(Default)]
pub(crate) struct Living {
    pub falling: Vec<Falling>,
    loose: VecDeque<[i32; 3]>,
    queued: HashSet<[i32; 3]>,
    loose_timer: f32,
    /// Leaves to look at, and seconds left.
    withering: Vec<([i32; 3], f32)>,
    /// Blocks that started to fall since the last `take_falls`.
    started: Vec<([i32; 3], Block)>,
    grow_timer: f32,
    rng: Rng,
}

impl Living {
    fn rand(&mut self, n: u32) -> u32 {
        self.rng.below(n)
    }

    fn schedule(&mut self, p: [i32; 3]) {
        if self.queued.insert(p) {
            self.loose.push_back(p);
        }
    }
}

impl World {
    /// Told by `set_block`: cell `p` was `old` and is now `new`.
    pub(crate) fn disturb(&mut self, p: [i32; 3], old: Block, new: Block) {
        if !self.simulate {
            return;
        }
        let [x, y, z] = p;
        if falls(new) {
            self.living.schedule(p);
        }
        if !is_solid(new) && falls(self.get_block(x, y + 1, z)) {
            self.living.schedule([x, y + 1, z]);
        }
        if is_log(old) && !is_log(new) {
            for dy in -HOLD..=HOLD {
                for dz in -HOLD..=HOLD {
                    for dx in -HOLD..=HOLD {
                        let q = [x + dx, y + dy, z + dz];
                        if is_leaves(self.get_block(q[0], q[1], q[2])) {
                            let wait = 2.0 + self.living.rand(1000) as f32 * 0.012;
                            self.living.withering.push((q, wait));
                        }
                    }
                }
            }
        }
    }

    /// Blocks in the air now.
    pub fn falling(&self) -> &[Falling] {
        &self.living.falling
    }

    /// Where blocks began to fall since the last call (a server tells its
    /// players, who see them with `show_fall`).
    pub fn take_falls(&mut self) -> Vec<([i32; 3], Block)> {
        std::mem::take(&mut self.living.started)
    }

    /// A falling block to look at: it vanishes where it lands, without
    /// changing the world.
    pub fn show_fall(&mut self, [x, y, z]: [i32; 3], block: Block) {
        if self.living.falling.len() < MAX_FALLING {
            self.living.falling.push(Falling {
                block,
                x,
                z,
                y: y as f32,
                vel: 0.0,
                ghost: true,
            });
        }
    }

    /// Moves what falls and withers what must. Call every frame or tick.
    pub fn tick_physics(&mut self, dt: f32) {
        self.living.loose_timer += dt;
        if self.living.loose_timer >= LOOSE_TICK {
            self.living.loose_timer = (self.living.loose_timer - LOOSE_TICK).min(LOOSE_TICK);
            // Those found now: what they leave loose waits for the next tick.
            for _ in 0..self.living.loose.len() {
                if self.living.falling.len() >= MAX_FALLING {
                    break;
                }
                let Some(p) = self.living.loose.pop_front() else {
                    break;
                };
                self.living.queued.remove(&p);
                let [x, y, z] = p;
                let b = self.get_block(x, y, z);
                if y >= 1
                    && falls(b)
                    && self.is_loaded(x, z)
                    && !is_solid(self.get_block(x, y - 1, z))
                {
                    self.set_block(x, y, z, AIR);
                    self.living.falling.push(Falling {
                        block: b,
                        x,
                        z,
                        y: y as f32,
                        vel: 0.0,
                        ghost: false,
                    });
                    self.living.started.push((p, b));
                }
            }
        }

        let mut i = 0;
        while i < self.living.falling.len() {
            let mut f = self.living.falling[i];
            if !self.is_loaded(f.x, f.z) {
                // A real one waits for its column to come back.
                if f.ghost {
                    self.living.falling.swap_remove(i);
                } else {
                    i += 1;
                }
                continue;
            }
            f.vel = (f.vel + GRAVITY * dt).min(MAX_SPEED);
            if is_water(self.get_block(f.x, (f.y + 0.5).floor() as i32, f.z)) {
                f.vel = f.vel.min(SINK_SPEED);
            }
            // Cell by cell, so that nothing is crossed at any speed.
            let end = f.y - f.vel * dt;
            let mut floor = None;
            let mut cell = f.y.ceil() as i32 - 1;
            while cell as f32 >= end.floor() {
                if cell < 0 || is_solid(self.get_block(f.x, cell, f.z)) {
                    floor = Some(cell + 1);
                    break;
                }
                cell -= 1;
            }
            match floor {
                Some(y) if end <= y as f32 => {
                    self.living.falling.swap_remove(i);
                    if !f.ghost {
                        self.settle(f, y);
                    }
                }
                _ => {
                    f.y = end;
                    self.living.falling[i] = f;
                    i += 1;
                }
            }
        }

        if self.living.withering.is_empty() {
            return;
        }
        let mut due = Vec::new();
        self.living.withering.retain_mut(|(p, wait)| {
            *wait -= dt;
            if *wait <= 0.0 {
                due.push(*p);
            }
            *wait > 0.0
        });
        for [x, y, z] in due {
            if is_leaves(self.get_block(x, y, z)) && !self.held(x, y, z) {
                self.set_block(x, y, z, AIR);
            }
        }
    }

    /// Puts a fallen block in the first free cell from `y` up.
    fn settle(&mut self, f: Falling, y: i32) {
        for y in y..crate::chunk::CHUNK_H as i32 {
            if !is_solid(self.get_block(f.x, y, f.z)) {
                self.set_block(f.x, y, f.z, f.block);
                return;
            }
        }
    }

    /// Puts down at once everything in the air (before saving).
    pub fn settle_all(&mut self) {
        for f in std::mem::take(&mut self.living.falling) {
            if f.ghost || !self.is_loaded(f.x, f.z) {
                continue;
            }
            let mut y = f.y.floor() as i32;
            while y > 0 && !is_solid(self.get_block(f.x, y - 1, f.z)) {
                y -= 1;
            }
            self.settle(f, y);
        }
    }

    /// Whether a trunk is near enough to hold the leaves at a cell.
    fn held(&self, x: i32, y: i32, z: i32) -> bool {
        (-HOLD..=HOLD).any(|dy| {
            (-HOLD..=HOLD)
                .any(|dz| (-HOLD..=HOLD).any(|dx| is_log(self.get_block(x + dx, y + dy, z + dz))))
        })
    }

    /// Grass grows and dies around `centres` (chunks), slowly: a few random
    /// cells of each column twice a second.
    pub fn tick_growth(&mut self, centres: &[(i32, i32)], dt: f32) {
        const RADIUS: i32 = 4;
        self.living.grow_timer += dt;
        if self.living.grow_timer < 0.5 {
            return;
        }
        self.living.grow_timer = (self.living.grow_timer - 0.5).min(0.5);
        let mut near: Vec<(i32, i32)> = centres
            .iter()
            .flat_map(|&(cx, cz)| {
                (-RADIUS..=RADIUS)
                    .flat_map(move |dz| (-RADIUS..=RADIUS).map(move |dx| (cx + dx, cz + dz)))
            })
            .filter(|c| self.columns.contains_key(c))
            .collect();
        near.sort_unstable();
        near.dedup();
        let w = CHUNK_W as i32;
        for (cx, cz) in near {
            for _ in 0..3 {
                let (x, z) = (
                    cx * w + self.living.rand(w as u32) as i32,
                    cz * w + self.living.rand(w as u32) as i32,
                );
                let Some(y) = self.surface_y(x, z) else {
                    continue;
                };
                let (here, above) = (self.get_block(x, y, z), self.get_block(x, y + 1, z));
                let open = opacity(above) == 0;
                if here == DIRT && open {
                    // From a neighbour, a step up or down at most.
                    let (dx, dy, dz) = (
                        self.living.rand(3) as i32 - 1,
                        self.living.rand(3) as i32 - 1,
                        self.living.rand(3) as i32 - 1,
                    );
                    if self.get_block(x + dx, y + dy, z + dz) == GRASS {
                        self.set_block(x, y, z, GRASS);
                    }
                } else if opacity(here) >= 15 && self.get_block(x, y - 1, z) == GRASS {
                    self.set_block(x, y - 1, z, DIRT); // buried
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::{LEAVES, LOG};
    use crate::block::{SAND, STONE, WATER};

    fn world() -> World {
        let mut w = World::new(7, 2, None);
        for _ in 0..20_000 {
            if w.stream(0, 0, 2).pending == 0 {
                return w;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("streaming did not settle");
    }

    fn run(w: &mut World, seconds: f32, dt: f32) {
        for _ in 0..(seconds / dt) as usize {
            w.tick_physics(dt);
        }
    }

    #[test]
    fn sand_falls_in_order_and_piles_up() {
        // Any frame rate, however bad, gives the same pile.
        for dt in [0.004, 0.05, 0.3] {
            let mut w = world();
            for x in 0..3 {
                w.set_block(x, 100, 5, STONE);
            }
            w.set_block(1, 101, 5, WATER);
            for y in 110..114 {
                w.set_block(1, y, 5, STONE);
                w.set_block(1, y, 5, SAND);
            }
            assert!(w.falling().is_empty());
            run(&mut w, 0.5, dt);
            assert!(!w.falling().is_empty() && w.falling().len() <= 4);
            assert!(!w.take_falls().is_empty());
            run(&mut w, 10.0, dt);
            assert!(w.falling().is_empty());
            for y in 101..105 {
                assert_eq!(w.get_block(1, y, 5), SAND, "height {y}, dt {dt}");
            }
            assert_eq!(w.get_block(1, 105, 5), AIR);
            // The floor goes: it all falls again, as far as the terrain.
            w.set_block(1, 100, 5, AIR);
            run(&mut w, 0.4, dt);
            w.settle_all();
            assert!(w.falling().is_empty());
            let sand = (0..128).filter(|&y| w.get_block(1, y, 5) == SAND).count();
            run(&mut w, 10.0, dt);
            assert_eq!(
                sand,
                (0..128).filter(|&y| w.get_block(1, y, 5) == SAND).count(),
                "none lost"
            );
            let top = w.surface_y(1, 5).unwrap();
            assert!(top < 100, "still at {top}");
        }
    }

    #[test]
    fn pictures_of_falls_change_nothing() {
        let mut w = world();
        w.simulate = false;
        w.set_block(1, 110, 5, SAND);
        run(&mut w, 2.0, 0.05);
        assert_eq!(
            w.get_block(1, 110, 5),
            SAND,
            "a client waits for its server"
        );
        w.show_fall([3, 110, 5], SAND);
        let top = w.surface_y(3, 5);
        run(&mut w, 0.2, 0.05);
        assert_eq!(w.falling().len(), 1);
        run(&mut w, 8.0, 0.05);
        assert!(w.falling().is_empty() && w.surface_y(3, 5) == top);
    }

    #[test]
    fn leaves_wither_without_their_trunk() {
        let mut w = world();
        for y in 100..104 {
            w.set_block(5, y, 5, LOG);
        }
        for (x, z) in [(4, 5), (6, 5), (5, 4), (5, 6)] {
            w.set_block(x, 103, z, LEAVES);
        }
        w.set_block(5, 100, 5, AIR);
        run(&mut w, 20.0, 0.05);
        assert_eq!(w.get_block(4, 103, 5), LEAVES, "some trunk is left");
        for y in 101..104 {
            w.set_block(5, y, 5, AIR);
        }
        run(&mut w, 20.0, 0.05);
        for (x, z) in [(4, 5), (6, 5), (5, 4), (5, 6)] {
            assert_eq!(w.get_block(x, 103, z), AIR);
        }
    }

    #[test]
    fn grass_spreads_and_dies_buried() {
        let mut w = world();
        for z in 0..8 {
            for x in 0..8 {
                w.set_block(x, 110, z, if x == 0 { GRASS } else { DIRT });
            }
        }
        w.set_block(0, 111, 0, STONE);
        let count = |w: &World| {
            (0..64)
                .filter(|i| w.get_block(i % 8, 110, i / 8) == GRASS)
                .count()
        };
        for _ in 0..6000 {
            w.tick_growth(&[(0, 0)], 0.5);
        }
        assert!(count(&w) > 55, "{} of 64", count(&w));
        assert_eq!(w.get_block(0, 110, 0), DIRT, "buried grass");
    }
}
