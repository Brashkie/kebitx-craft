//! Procedural terrain generation: height field, biomes, caves, vegetation.

use crate::block::*;
use crate::chunk::{CHUNK_H, CHUNK_W, Column};
use crate::noise::hash2;

pub const SEA_LEVEL: i32 = 40;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Biome {
    Plains = 0,
    Forest,
    Desert,
    Tundra,
}

impl Biome {
    pub const ALL: [Biome; 4] = [Biome::Plains, Biome::Forest, Biome::Desert, Biome::Tundra];

    pub fn name(self) -> &'static str {
        ["plains", "forest", "desert", "tundra"][self as usize]
    }
}

pub struct WorldGen {
    pub seed: u32,
}

impl WorldGen {
    pub fn new(seed: u32) -> WorldGen {
        WorldGen { seed }
    }

    /// Terrain height (top solid block, before caves) and biome of the `nx *
    /// nz` points from (x0, z0), x fastest. A point has the same whatever
    /// grid it is asked in: columns agree on the trees between them.
    ///
    /// Biome borders are softened twice: medium-scale noise makes them organic
    /// instead of smooth contour lines, and a per-block random jitter turns
    /// the hard cut into a dithered blend a few blocks wide.
    pub(crate) fn climate(
        &self,
        (x0, z0): (i32, i32),
        (nx, nz): (usize, usize),
        heights: &mut [i32],
        biomes: &mut [Biome],
    ) {
        let s = self.seed;
        let mut fields = [[0.0f32; CHUNK_W * CHUNK_W]; 7];
        let n = nx * nz;
        let kinds = [
            (420.0, s, 4),
            (90.0, s ^ 0xA5A5, 4),
            (200.0, s ^ 0x5151, 3),
            (700.0, s ^ 0x0B10, 3),
            (520.0, s ^ 0x04E7, 3),
            (40.0, s ^ 0x51, 2),
            (40.0, s ^ 0x61, 2),
        ];
        for (f, (div, seed, octaves)) in fields.iter_mut().zip(kinds) {
            kbx_native::noise::fbm((x0, z0), (nx, nz), div, seed, octaves, &mut f[..n]);
        }
        let [continent, hills, ridge_raw, temp_raw, wet_raw, wob_t, wob_w] = &fields;
        for i in 0..n {
            let ridge = 1.0 - (ridge_raw[i] * 2.0).abs();
            let mountain = (continent[i] * 1.6 + 0.15).clamp(0.0, 1.0) * ridge.max(0.0).powi(2);
            let h = SEA_LEVEL as f32 + 2.0 + continent[i] * 22.0 + hills[i] * 9.0 + mountain * 48.0;
            heights[i] = (h as i32).clamp(4, CHUNK_H as i32 - 12);

            let (wx, wz) = (x0 + (i % nx) as i32, z0 + (i / nx) as i32);
            let dither =
                |salt: u32| ((hash2(wx, wz, s ^ salt) & 0xFFFF) as f32 / 65535.0 - 0.5) * 0.07;
            let temp = temp_raw[i] + wob_t[i] * 0.06 + dither(0x52);
            let wet = wet_raw[i] + wob_w[i] * 0.06 + dither(0x62);
            biomes[i] = if temp > 0.18 && wet < 0.0 {
                Biome::Desert
            } else if temp < -0.22 {
                Biome::Tundra
            } else if wet > 0.08 {
                Biome::Forest
            } else {
                Biome::Plains
            };
        }
    }

    /// What the ground is made of where it is `h` high: its top, and the few
    /// blocks under it.
    pub(crate) fn ground(&self, h: i32, biome: Biome, wx: i32, wz: i32) -> (Block, Block) {
        if h <= SEA_LEVEL + 1 {
            (SAND, SAND)
        } else if h >= 92 {
            (SNOW, STONE)
        } else if h >= 80 && hash2(wx, wz, self.seed ^ 77) % 3 != 0 {
            (STONE, STONE)
        } else {
            match biome {
                Biome::Desert => (SAND, SAND),
                Biome::Tundra => (SNOW, DIRT),
                _ => (GRASS, DIRT),
            }
        }
    }

    /// Biome of one place.
    pub fn biome(&self, x: i32, z: i32) -> Biome {
        let (mut h, mut b) = ([0], [Biome::Plains]);
        self.climate((x, z), (1, 1), &mut h, &mut b);
        b[0]
    }

    /// Biome of every cell of a column, x fastest.
    pub fn biomes(&self, cx: i32, cz: i32) -> [Biome; CHUNK_W * CHUNK_W] {
        let (mut heights, mut biomes) =
            ([0; CHUNK_W * CHUNK_W], [Biome::Plains; CHUNK_W * CHUNK_W]);
        self.climate(
            (cx * CHUNK_W as i32, cz * CHUNK_W as i32),
            (CHUNK_W, CHUNK_W),
            &mut heights,
            &mut biomes,
        );
        biomes
    }

    pub fn generate(&self, cx: i32, cz: i32) -> Column {
        const N: usize = CHUNK_W * CHUNK_W;
        let mut col = Column::new(cx, cz);
        let (mut heights, mut biomes) = ([0i32; N], [Biome::Plains; N]);
        let corner = (cx * CHUNK_W as i32, cz * CHUNK_W as i32);
        self.climate(corner, (CHUNK_W, CHUNK_W), &mut heights, &mut biomes);
        // Under water and beaches, keep caves away from the floor so the
        // ocean never hangs over an open hole.
        let roof = heights.map(|h| if h <= SEA_LEVEL + 2 { h - 6 } else { h });
        let mut caves = vec![0u8; N * CHUNK_H];
        kbx_native::noise::caves(
            corner,
            self.seed,
            roof.iter().copied().max().unwrap().max(4),
            &mut caves,
        );
        let ground: [(Block, Block); N] = std::array::from_fn(|i| {
            self.ground(
                heights[i],
                biomes[i],
                corner.0 + (i % CHUNK_W) as i32,
                corner.1 + (i / CHUNK_W) as i32,
            )
        });
        let highest = heights.iter().copied().max().unwrap().max(SEA_LEVEL);
        for (y, (layer, caves)) in col
            .blocks
            .chunks_exact_mut(N)
            .zip(caves.chunks_exact(N))
            .enumerate()
            .take(highest as usize + 1)
        {
            let y = y as i32;
            for i in 0..N {
                let h = heights[i];
                layer[i] = if y == 0 {
                    BEDROCK
                } else if y > h {
                    if y <= SEA_LEVEL { WATER } else { AIR }
                } else if y > 3 && y <= roof[i] && caves[i] != 0 {
                    AIR
                } else if y == h {
                    ground[i].0
                } else if y >= h - 4 {
                    ground[i].1
                } else {
                    STONE
                };
            }
        }
        crate::flora::grow(self, &mut col, &heights, &biomes);
        col
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Golden test: the generator (and the Zig noise inside it) must keep
    /// producing exactly the same worlds. If a change to terrain generation
    /// is intended, update the expected value.
    #[test]
    fn generated_world_is_stable() {
        let g = WorldGen::new(1337);
        let mut all = Vec::new();
        for (x, z) in [(0, 0), (5, -3), (-20, 14), (40, 40)] {
            all.extend_from_slice(&g.generate(x, z).blocks);
        }
        assert_eq!(crate::persist::crc32(&all), 3_196_502_394);
    }
}
