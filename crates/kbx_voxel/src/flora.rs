//! What grows and lies on the ground: trees, bushes, cacti and boulders.
//!
//! No two trees are alike: each grows by its kind's rules from the random
//! numbers of its place (trunk, branches, and a ragged ball of leaves at the
//! end of each). Crowns cross the borders of columns. For that every column
//! works out the trees of all the places around it and draws its own part:
//! the same tree from every side, without asking the neighbours.
//!
//! Only arithmetic that every machine does alike is used (no sines): a server
//! and its players must grow the same forest.

use crate::block::*;
use crate::chunk::{CHUNK_H, CHUNK_W, Column};
use crate::noise::{hash2, hash3};
use crate::worldgen::{Biome, SEA_LEVEL, WorldGen};

/// There is at most one plant in each square of this side.
const PLOT: i32 = 6;
/// The farthest a plant reaches from its place.
const REACH: i32 = 9;

/// 16 directions on the ground, a step of 1 each.
const AROUND: [[f32; 2]; 16] = [
    [1.0, 0.0],
    [0.924, 0.383],
    [0.707, 0.707],
    [0.383, 0.924],
    [0.0, 1.0],
    [-0.383, 0.924],
    [-0.707, 0.707],
    [-0.924, 0.383],
    [-1.0, 0.0],
    [-0.924, -0.383],
    [-0.707, -0.707],
    [-0.383, -0.924],
    [0.0, -1.0],
    [0.383, -0.924],
    [0.707, -0.707],
    [0.924, -0.383],
];

/// The random numbers of a place.
struct Dice {
    place: [i32; 2],
    seed: u32,
    thrown: i32,
}

impl Dice {
    fn next(&mut self) -> u32 {
        self.thrown += 1;
        hash3(self.place[0], self.thrown, self.place[1], self.seed)
    }
    /// 0..n
    fn upto(&mut self, n: i32) -> i32 {
        (self.next() % n as u32) as i32
    }
    /// Between two numbers.
    fn between(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * ((self.next() & 0xFFFF) as f32 / 65535.0)
    }
}

/// Draws in world coordinates what falls in one column.
struct Brush<'a> {
    col: &'a mut Column,
    corner: [i32; 2],
}

impl Brush<'_> {
    /// The part of `lo..=hi` inside this column along x (`axis` 0) or z (1):
    /// what lies outside would only be thrown away.
    fn clip(&self, axis: usize, lo: i32, hi: i32) -> std::ops::RangeInclusive<i32> {
        lo.max(self.corner[axis])..=hi.min(self.corner[axis] + CHUNK_W as i32 - 1)
    }

    /// The block at a place of this column, to be changed.
    fn at(&mut self, x: i32, y: i32, z: i32) -> Option<&mut Block> {
        let w = CHUNK_W as i32;
        let (x, z) = (x - self.corner[0], z - self.corner[1]);
        let inside = (0..w).contains(&x) && (0..w).contains(&z) && (1..CHUNK_H as i32).contains(&y);
        inside.then(|| &mut self.col.blocks[Column::index(x as usize, y as usize, z as usize)])
    }

    /// Leaves only take the place of air.
    fn leaf(&mut self, x: i32, y: i32, z: i32, b: Block) {
        if let Some(c) = self.at(x, y, z).filter(|c| **c == AIR) {
            *c = b;
        }
    }

    /// Wood pushes leaves away.
    fn wood(&mut self, [x, y, z]: [i32; 3], b: Block) {
        if let Some(c) = self.at(x, y, z).filter(|c| **c == AIR || is_leaves(**c)) {
            *c = b;
        }
    }

    /// A trunk standing on whatever there is below: where a cave opened the
    /// ground, the roots go down to its floor.
    fn trunk(&mut self, x: i32, ground: i32, z: i32, top: i32, b: Block) {
        (ground + 1..=top).for_each(|y| self.wood([x, y, z], b));
        for y in (ground - 7..=ground).rev() {
            match self.at(x, y, z) {
                Some(c) if *c == AIR => *c = b,
                // Nothing grows under a tree.
                Some(c) if *c == GRASS => return *c = DIRT,
                _ => return,
            }
        }
    }

    /// A ball of leaves with a ragged edge, `r` wide and `tall` high (radii).
    fn ball(&mut self, [cx, cy, cz]: [f32; 3], r: f32, tall: f32, b: Block, seed: u32) {
        let low = |c: f32, r: f32| (c - r).floor() as i32;
        let high = |c: f32, r: f32| (c + r).ceil() as i32;
        let (xs, zs) = (
            self.clip(0, low(cx, r), high(cx, r)),
            self.clip(1, low(cz, r), high(cz, r)),
        );
        for y in low(cy, tall)..=high(cy, tall) {
            for z in zs.clone() {
                for x in xs.clone() {
                    let (dx, dy, dz) = (
                        (x as f32 - cx) / r,
                        (y as f32 - cy) / tall,
                        (z as f32 - cz) / r,
                    );
                    let d = dx * dx + dy * dy + dz * dz;
                    let ragged = (hash3(x, y, z, seed) & 255) as f32 / 255.0;
                    if d < 1.0 - 0.35 * ragged {
                        self.leaf(x, y, z, b);
                    }
                }
            }
        }
    }

    /// A branch from `from` along `AROUND[dir]`, `long` blocks, rising
    /// `rise` per block; returns its end.
    fn branch(&mut self, from: [f32; 3], dir: usize, long: f32, rise: f32, b: Block) -> [f32; 3] {
        let d = AROUND[dir % 16];
        let mut p = from;
        let steps = (long * 2.0) as i32;
        for _ in 0..steps {
            p = [p[0] + d[0] * 0.5, p[1] + rise * 0.5, p[2] + d[1] * 0.5];
            self.wood(p.map(|v| (v + 0.5).floor() as i32), b);
        }
        p
    }
}

/// What stands in a plot.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Plant {
    Oak,
    GreatOak,
    Birch,
    Pine,
    /// Flat crown on leaning branches, where the plains are dry.
    Umbrella,
    Willow,
    Dead,
    Bush,
    Cactus,
    Boulder,
}

/// Which plant, if any, is at a place with this ground.
fn choose(d: &mut Dice, g: &WorldGen, biome: Biome, h: i32, ground: Block) -> Option<Plant> {
    let [x, z] = d.place;
    let roll = d.upto(1000);
    if ground == STONE {
        return (roll < 60).then_some(Plant::Boulder);
    }
    if h <= SEA_LEVEL + 1 {
        return None;
    }
    // Woods of one kind, a hundred blocks or so each, with soft borders.
    let wood = hash2(
        (x + d.upto(40)) >> 7,
        (z + d.upto(40)) >> 7,
        g.seed ^ 0x3A11,
    ) % 8;
    // Groves in the open.
    let grove = hash2((x + d.upto(12)) >> 5, (z + d.upto(12)) >> 5, g.seed ^ 0x960) % 100 < 14;
    let by_water = h <= SEA_LEVEL + 3;
    Some(match biome {
        Biome::Desert => match roll {
            0..75 => Plant::Cactus,
            75..90 => Plant::Dead,
            90..100 => Plant::Boulder,
            _ => return None,
        },
        Biome::Tundra => match roll {
            0..45 => Plant::Boulder,
            45..65 => Plant::Dead,
            _ if roll < if grove { 620 } else { 140 } => Plant::Pine,
            _ => return None,
        },
        Biome::Forest => match (roll, wood) {
            (0..30, _) => Plant::Boulder,
            (30..120, _) => Plant::Bush,
            (120..135, _) => Plant::Dead,
            (800.., _) => return None,
            (135..260, _) if by_water => Plant::Willow,
            (135..185, _) => Plant::GreatOak,
            (_, 0 | 1) => Plant::Birch,
            (_, 2..=4) => Plant::Pine,
            (_, 5) if roll % 2 == 0 => Plant::Birch,
            _ => Plant::Oak,
        },
        Biome::Plains => match roll {
            0..14 => Plant::Boulder,
            14..60 => Plant::Bush,
            60..66 => Plant::GreatOak,
            _ if by_water && roll < 170 => Plant::Willow,
            _ if roll < if grove { 560 } else { 95 } => match wood {
                0 | 1 => Plant::Birch,
                2 | 3 => Plant::Umbrella,
                _ => Plant::Oak,
            },
            _ => return None,
        },
    })
}

/// Plants everything that reaches into `col`. `heights` and `biomes` are
/// those of its cells.
pub fn grow(g: &WorldGen, col: &mut Column, heights: &[i32], biomes: &[Biome]) {
    let w = CHUNK_W as i32;
    let corner = [col.cx * w, col.cz * w];
    let mut brush = Brush { col, corner };
    let plots = |c: i32| (c - REACH).div_euclid(PLOT)..=(c + w - 1 + REACH).div_euclid(PLOT);
    for pz in plots(corner[1]) {
        for px in plots(corner[0]) {
            let spot = hash2(px, pz, g.seed ^ 0x1234);
            let (x, z) = (
                px * PLOT + (spot % 5) as i32,
                pz * PLOT + (spot >> 8) as i32 % 5,
            );
            let (lx, lz) = (x - corner[0], z - corner[1]);
            if !(-REACH..w + REACH).contains(&lx) || !(-REACH..w + REACH).contains(&lz) {
                continue;
            }
            let mut dice = Dice {
                place: [x, z],
                seed: g.seed ^ 0x77EE,
                thrown: 0,
            };
            // How far the column is from the place (0 inside).
            let away = |l: i32| (-l).max(l - (w - 1)).max(0);
            if !may_reach(&dice, g, away(lx).max(away(lz))) {
                continue;
            }
            let (h, biome) = if (0..w).contains(&lx) && (0..w).contains(&lz) {
                let i = (lz * w + lx) as usize;
                (heights[i], biomes[i])
            } else {
                let (mut h, mut b) = ([0], [Biome::Plains]);
                g.climate((x, z), (1, 1), &mut h, &mut b);
                (h[0], b[0])
            };
            let ground = g.ground(h, biome, x, z).0;
            if let Some(plant) = choose(&mut dice, g, biome, h, ground) {
                draw(&mut brush, &mut dice, plant, biome, h);
            }
        }
    }
}

/// Whether the plant of a place could reach `far` blocks from it, before
/// knowing its ground (which needs the climate). The first die says much:
/// from 800 nothing grows, and beyond 6 blocks only a great oak (rolls 60-65
/// or 135-184) or an umbrella tree (below 560, in woods 2 or 3) reach. The
/// most each kind reaches follows from `draw`: bushes 2, cacti 1, dead trees
/// and boulders 3, birches, pines and willows 4, oaks 6, umbrellas 8, great
/// oaks 9 (`REACH`).
fn may_reach(dice: &Dice, g: &WorldGen, far: i32) -> bool {
    let mut d = Dice { ..*dice };
    let roll = d.upto(1000);
    if roll >= 800 {
        return false;
    }
    if far <= 6 {
        return true;
    }
    let [x, z] = d.place;
    // The same dice `choose` throws for the wood.
    let wood = hash2(
        (x + d.upto(40)) >> 7,
        (z + d.upto(40)) >> 7,
        g.seed ^ 0x3A11,
    ) % 8;
    (60..66).contains(&roll) || (135..185).contains(&roll) || roll < 560 && (2..=3).contains(&wood)
}

fn draw(b: &mut Brush, d: &mut Dice, plant: Plant, biome: Biome, h: i32) {
    let [x, z] = d.place;
    let (fx, fz) = (x as f32, z as f32);
    let seed = d.next();
    // Some woods turn red and gold, and here and there a tree does alone.
    let autumn = hash2(x >> 8, z >> 8, d.seed) % 5 == 0 || d.upto(40) == 0;
    let broad = if autumn { AUTUMN_LEAVES } else { LEAVES };
    match plant {
        Plant::Oak => {
            let top = h + 4 + d.upto(5);
            let ball = d.between(1.9, 2.9);
            b.ball(
                [fx, top as f32 + 0.6, fz],
                ball,
                ball * d.between(0.75, 1.0),
                broad,
                seed,
            );
            let first = d.upto(16);
            for k in 0..2 + d.upto(4) {
                let from = [fx, h as f32 + d.between(0.55, 0.95) * (top - h) as f32, fz];
                let (long, rise) = (d.between(1.6, 3.4), d.between(0.2, 0.8));
                let end = b.branch(from, (first + k * 6 + d.upto(3)) as usize, long, rise, LOG);
                let r = d.between(1.5, 2.3);
                b.ball(end, r, r * 0.8, broad, seed ^ k as u32);
            }
            b.trunk(x, h, z, top, LOG);
        }
        Plant::GreatOak => {
            let top = h + 8 + d.upto(6);
            let first = d.upto(16);
            let n = 5 + d.upto(4);
            for k in 0..n {
                let from = [
                    fx + 0.5,
                    h as f32 + (0.45 + 0.5 * k as f32 / n as f32) * (top - h) as f32,
                    fz + 0.5,
                ];
                let (long, rise) = (d.between(3.0, 5.2), d.between(0.15, 0.6));
                let end = b.branch(from, (first + k * 6 + d.upto(3)) as usize, long, rise, LOG);
                let r = d.between(2.0, 3.0);
                b.ball(end, r, r * 0.75, broad, seed ^ k as u32);
            }
            let r = d.between(2.6, 3.6);
            b.ball(
                [fx + 0.5, top as f32 + 0.5, fz + 0.5],
                r,
                r * 0.8,
                broad,
                seed,
            );
            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                b.trunk(x + dx, h, z + dz, top - (dx ^ dz), LOG);
            }
            // Roots that show.
            for (dx, dz) in [(-1, 0), (2, 1), (1, -1), (0, 2)] {
                if d.upto(3) > 0 {
                    b.trunk(x + dx, h, z + dz, h + 1 + d.upto(2), LOG);
                }
            }
        }
        Plant::Birch => {
            let tall = 7 + d.upto(6);
            let (top, r) = (h + tall, d.between(1.5, 2.2));
            let crown = tall as f32 * d.between(0.28, 0.38);
            let leaves = if autumn { AUTUMN_LEAVES } else { BIRCH_LEAVES };
            b.ball(
                [fx, top as f32 + 1.0 - crown, fz],
                r,
                crown + 0.8,
                leaves,
                seed,
            );
            for k in 0..d.upto(3) {
                let from = [fx, top as f32 - crown * d.between(0.8, 2.0), fz];
                let end = b.branch(
                    from,
                    d.upto(16) as usize,
                    d.between(1.0, 2.0),
                    0.7,
                    BIRCH_LOG,
                );
                b.ball(end, 1.4, 1.2, leaves, seed ^ k as u32);
            }
            b.trunk(x, h, z, top, BIRCH_LOG);
        }
        Plant::Pine => {
            // A young one, or one above the rest.
            let tall = if d.upto(5) == 0 {
                13 + d.upto(7)
            } else {
                6 + d.upto(6)
            };
            let top = h + tall;
            let (bare, slope) = (1 + d.upto(2) + tall / 6, d.between(0.24, 0.40));
            let widest = d.between(1.8, 3.4);
            let leaves = if biome == Biome::Tundra {
                FROST_NEEDLES
            } else {
                NEEDLES
            };
            for y in (h + bare..=top + 1).rev() {
                let below = (top + 1 - y) as f32;
                // Whorls: wide, narrower, wide...
                let whorl = if (top - y) % 2 == 0 { 1.0 } else { 0.62 };
                let r = ((0.5 + below * slope) * whorl).min(widest);
                let reach = r.ceil() as i32;
                for z1 in b.clip(1, z - reach, z + reach) {
                    for x1 in b.clip(0, x - reach, x + reach) {
                        let (dx, dz) = (x1 - x, z1 - z);
                        let ragged = (hash3(x + dx, y, z + dz, seed) & 255) as f32 / 255.0;
                        if ((dx * dx + dz * dz) as f32) < (r + 0.35 - 0.5 * ragged) * (r + 0.35) {
                            b.leaf(x + dx, y, z + dz, leaves);
                        }
                    }
                }
            }
            b.trunk(x, h, z, top, PINE_LOG);
        }
        Plant::Umbrella => {
            let top = h + 4 + d.upto(3);
            let first = d.upto(16);
            b.trunk(x, h, z, top, LOG);
            for k in 0..2 + d.upto(2) {
                let end = b.branch(
                    [fx, top as f32, fz],
                    (first + k * 6) as usize,
                    d.between(2.4, 4.0),
                    d.between(0.5, 0.9),
                    LOG,
                );
                b.ball(
                    [end[0], end[1] + 0.8, end[2]],
                    d.between(2.4, 3.6),
                    1.1,
                    broad,
                    seed ^ k as u32,
                );
            }
        }
        Plant::Willow => {
            let top = h + 4 + d.upto(3);
            let r = d.between(2.8, 3.9);
            b.ball([fx, top as f32, fz], r, r * 0.6, LEAVES, seed);
            // Hanging to the ground, or almost.
            for k in 0..16 {
                let a = AROUND[k];
                let (px, pz) = (
                    (fx + a[0] * r * 0.82 + 0.5).floor() as i32,
                    (fz + a[1] * r * 0.82 + 0.5).floor() as i32,
                );
                let long = 1 + d.upto(5);
                (0..long).for_each(|y| b.leaf(px, (top - y).max(h + 1), pz, LEAVES));
            }
            b.trunk(x, h, z, top, LOG);
        }
        Plant::Dead => {
            let top = h + 3 + d.upto(4);
            let wood = if biome == Biome::Tundra {
                PINE_LOG
            } else {
                LOG
            };
            b.trunk(x, h, z, top, wood);
            for _ in 0..1 + d.upto(3) {
                let from = [fx, h as f32 + d.between(0.5, 1.0) * (top - h) as f32, fz];
                let (dir, long) = (d.upto(16) as usize, d.between(1.0, 2.6));
                b.branch(from, dir, long, d.between(0.3, 1.0), wood);
            }
        }
        Plant::Bush => {
            let r = d.between(1.0, 1.9);
            b.ball(
                [fx, h as f32 + 0.9, fz],
                r,
                d.between(0.9, 1.5),
                broad,
                seed,
            );
        }
        Plant::Cactus => {
            let tall = 2 + d.upto(4);
            b.trunk(x, h, z, h + tall, CACTUS);
            for k in 0..d.upto(3) {
                // An arm: out, and up.
                let (dx, dz) =
                    [(1, 0), (0, 1), (-1, 0), (0, -1)][(seed as usize + k as usize * 2) % 4];
                let from = h + 2 + d.upto((tall - 1).max(1));
                (0..1 + d.upto(3)).for_each(|y| b.wood([x + dx, from + y, z + dz], CACTUS));
            }
        }
        Plant::Boulder => {
            let r = d.between(1.1, 2.6);
            let tall = r * d.between(0.85, 1.25);
            let stone = match biome {
                Biome::Desert => STONE,
                Biome::Tundra => COBBLE,
                _ => MOSSY,
            };
            let reach = r.ceil() as i32;
            for z1 in b.clip(1, z - reach, z + reach) {
                for x1 in b.clip(0, x - reach, x + reach) {
                    let (dx, dz) = (x1 - x, z1 - z);
                    for dy in -2..=reach + 1 {
                        let ragged = (hash3(x + dx, h + dy, z + dz, seed) & 255) as f32 / 255.0;
                        let q = ((dx * dx + dz * dz) as f32) / (r * r)
                            + (dy * dy) as f32 / (tall * tall);
                        if q < 1.15 - 0.3 * ragged {
                            let own = if ragged > 0.75 { STONE } else { stone };
                            b.wood([x + dx, h + dy, z + dz], own);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The trees of a patch of 3 x 3 columns are whole: a column draws the
    /// same part of a tree whoever else is there, so a trunk has its crown on
    /// both sides of a border; and there are all kinds, no two alike.
    #[test]
    fn forests_are_varied_and_have_no_seams() {
        let g = WorldGen::new(1337);
        // A wood.
        let full = |x: i32, z: i32| g.biomes(x, z).iter().all(|&b| b == Biome::Forest);
        let (cx, cz) = (0..10_000)
            .map(|i| (i % 100 - 50, i / 100 - 50))
            .find(|&(x, z)| {
                (0..16).all(|k| {
                    full(x + k % 4, z + k / 4)
                        && g.generate(x + k % 4, z + k / 4).get(8, 46, 8) != AIR
                })
            })
            .expect("a forest");
        let cols: Vec<Column> = (0..16)
            .map(|k| g.generate(cx + k % 4, cz + k / 4))
            .collect();
        let block = |x: usize, y: usize, z: usize| cols[z / 16 * 4 + x / 16].get(x % 16, y, z % 16);
        // Along a border there are as many leaves joined across it as between
        // any other two rows.
        let joined = |x: usize| {
            (40..120)
                .map(|y| {
                    (0..64)
                        .filter(|&z| is_leaves(block(x, y, z)) && is_leaves(block(x + 1, y, z)))
                        .count()
                })
                .sum::<usize>()
        };
        let (borders, inside) = (
            joined(15) + joined(31) + joined(47),
            joined(7) + joined(23) + joined(39),
        );
        assert!(
            borders * 2 > inside && borders > 100,
            "{borders} across borders, {inside} elsewhere"
        );

        // Every kind grows somewhere, and the trees of a kind are different.
        let mut kinds = std::collections::HashMap::<String, usize>::new();
        let mut heights = std::collections::HashSet::new();
        for i in 0..40_000 {
            let (x, z) = ((i % 200) * 37 - 3000, (i / 200) * 41 - 4000);
            let (mut h, mut b) = ([0], [Biome::Plains]);
            g.climate((x, z), (1, 1), &mut h, &mut b);
            let mut d = Dice {
                place: [x, z],
                seed: g.seed ^ 0x77EE,
                thrown: 0,
            };
            if let Some(p) = choose(&mut d, &g, b[0], h[0], g.ground(h[0], b[0], x, z).0) {
                *kinds.entry(format!("{p:?}")).or_default() += 1;
                heights.insert(d.next());
            }
        }
        assert_eq!(kinds.len(), 10, "{kinds:?}");
        assert!(
            kinds.values().all(|&n| n > 20) && heights.len() > 3000,
            "{kinds:?}"
        );
    }
}
