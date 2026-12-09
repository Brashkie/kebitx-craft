//! Dynamic water: a cellular automaton driven by a deduplicated update queue.
//!
//! Levels: a source (`WATER`) is 8, flowing water is 1..=7.
//! - A cell under any water becomes level 7 ("falling").
//! - Water spreads sideways losing one level per block, but only from a cell
//!   that is supported: standing on a solid block or on a source. That keeps
//!   waterfalls from spreading out in mid-air.
//! - Flowing water that is no longer fed recedes.
//!
//! Only cells next to a change are ever examined, and each tick processes a
//! bounded number of them, so the cost is proportional to what actually moves.

use std::collections::{HashSet, VecDeque};

use crate::block::{AIR, WATER, flow_block, is_solid, is_water, water_level};
use crate::world::World;

const NEIGHBOURS: [[i32; 3]; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

#[derive(Default)]
pub struct FluidQueue {
    queue: VecDeque<[i32; 3]>,
    queued: HashSet<[i32; 3]>,
}

impl FluidQueue {
    pub fn schedule(&mut self, p: [i32; 3]) {
        if self.queued.insert(p) {
            self.queue.push_back(p);
        }
    }

    /// Schedules `p` and its 6 neighbours.
    pub fn schedule_around(&mut self, p: [i32; 3]) {
        self.schedule(p);
        for d in NEIGHBOURS {
            self.schedule([p[0] + d[0], p[1] + d[1], p[2] + d[2]]);
        }
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

impl World {
    /// Level a non-source cell should have given its neighbours (0 = dry).
    fn wanted_level(&self, [x, y, z]: [i32; 3]) -> u8 {
        if is_water(self.get_block(x, y + 1, z)) {
            return 7;
        }
        let mut best = 0;
        for [dx, _, dz] in [NEIGHBOURS[0], NEIGHBOURS[1], NEIGHBOURS[4], NEIGHBOURS[5]] {
            let (nx, nz) = (x + dx, z + dz);
            let level = water_level(self.get_block(nx, y, nz));
            if level < 2 {
                continue;
            }
            let below = self.get_block(nx, y - 1, nz);
            if is_solid(below) || below == WATER {
                best = best.max(if level == 8 { 7 } else { level - 1 });
            }
        }
        best
    }

    /// Processes up to `max` queued cells (those queued before this call).
    /// Returns how many blocks changed.
    pub fn tick_fluids(&mut self, max: usize) -> usize {
        let n = self.fluid.len().min(max);
        let mut changed = 0;
        for _ in 0..n {
            let Some(p) = self.fluid.queue.pop_front() else { break };
            self.fluid.queued.remove(&p);
            if !self.is_loaded(p[0], p[2]) {
                continue;
            }
            let cur = self.get_block(p[0], p[1], p[2]);
            // Sources never change; solids are not fluid cells.
            if cur == WATER || (cur != AIR && !is_water(cur)) {
                continue;
            }
            let want = self.wanted_level(p);
            let new = if want == 0 { AIR } else { flow_block(want) };
            if new != cur && self.set_block(p[0], p[1], p[2], new) {
                changed += 1; // set_block schedules the neighbours
            }
        }
        changed
    }

    pub fn fluid_backlog(&self) -> usize {
        self.fluid.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::STONE;

    fn settle(w: &mut World) {
        for _ in 0..20_000 {
            if w.stream(0, 0, 2).pending == 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("streaming did not settle");
    }

    /// A pool on a flat stone floor: open a channel next to a source and
    /// water must flow along it, weakening by one level per block, then
    /// recede when the source is walled off.
    #[test]
    fn water_flows_and_recedes() {
        let mut w = World::new(7, 2, None);
        settle(&mut w);
        let y = 120; // high in the sky, away from terrain
        // Floor 12 x 1 x 3, walls around a 1-wide channel.
        for x in -1..=12 {
            for z in -1..=1 {
                w.set_block(x, y - 1, z, STONE);
                if z != 0 {
                    w.set_block(x, y, z, STONE);
                }
            }
        }
        w.set_block(-1, y, 0, STONE);
        w.set_block(0, y, 0, WATER);
        for _ in 0..200 {
            w.tick_fluids(10_000);
        }
        assert_eq!(water_level(w.get_block(1, y, 0)), 7);
        assert_eq!(water_level(w.get_block(4, y, 0)), 4);
        assert_eq!(water_level(w.get_block(7, y, 0)), 1);
        assert_eq!(w.get_block(8, y, 0), AIR, "spread farther than 7 blocks");

        // Remove the source: the flow must dry up.
        w.set_block(0, y, 0, STONE);
        for _ in 0..200 {
            w.tick_fluids(10_000);
        }
        for x in 1..=8 {
            assert_eq!(w.get_block(x, y, 0), AIR, "water left at x={x}");
        }
    }

    /// Water poured off a ledge falls straight down without spreading in
    /// mid-air, then spreads on the ground.
    #[test]
    fn waterfall_does_not_spread_mid_air() {
        let mut w = World::new(7, 2, None);
        settle(&mut w);
        let y = 120;
        w.set_block(0, y - 1, 0, STONE);
        w.set_block(0, y, 0, WATER);
        // Ground 6 blocks lower, one step to the side.
        for x in -3..=5 {
            for z in -3..=3 {
                w.set_block(x, y - 7, z, STONE);
            }
        }
        for _ in 0..300 {
            w.tick_fluids(10_000);
        }
        // Falls from the edge at x = 1.
        assert_eq!(water_level(w.get_block(1, y, 0)), 7);
        for dy in 1..=6 {
            assert!(is_water(w.get_block(1, y - dy, 0)), "gap in waterfall at dy={dy}");
        }
        // Above the ground row (y - 6) nothing may spread sideways.
        for dy in 1..=5 {
            assert_eq!(w.get_block(1, y - dy, 1), AIR, "spread mid-air at dy={dy}");
        }
        // On the ground it spreads sideways.
        assert!(is_water(w.get_block(2, y - 6, 0)));
    }
}
