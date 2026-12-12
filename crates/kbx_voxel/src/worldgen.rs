//! Procedural terrain generation: height field, biomes, caves, vegetation.

use crate::block::*;
use crate::chunk::{CHUNK_H, CHUNK_W, Column};
use crate::noise::hash2;

pub const SEA_LEVEL: i32 = 40;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Biome {
    Plains,
    Forest,
    Desert,
    Tundra,
}

impl Biome {
    pub fn name(self) -> &'static str {
        match self {
            Biome::Plains => "plains",
            Biome::Forest => "forest",
            Biome::Desert => "desert",
            Biome::Tundra => "tundra",
        }
    }
}


pub struct WorldGen {
    pub seed: u32,
}

impl WorldGen {
    pub fn new(seed: u32) -> WorldGen {
        WorldGen { seed }
    }

    /// Terrain height (top solid block, before caves) and biome for all
    /// 16 x 16 cells of a column. Every noise field is evaluated for the 256
    /// cells in one batch call.
    ///
    /// Biome borders are softened twice: medium-scale noise makes them organic
    /// instead of smooth contour lines, and a per-block random jitter turns
    /// the hard cut into a dithered blend a few blocks wide.
    fn climate(&self, cx: i32, cz: i32, heights: &mut [i32; 256], biomes: &mut [Biome; 256]) {
        const N: usize = CHUNK_W * CHUNK_W;
        let s = self.seed;
        let wxi: [i32; N] = std::array::from_fn(|i| cx * CHUNK_W as i32 + (i % CHUNK_W) as i32);
        let wzi: [i32; N] = std::array::from_fn(|i| cz * CHUNK_W as i32 + (i / CHUNK_W) as i32);
        let field = |div: f32, seed: u32, octaves: u32| {
            let xs: [f32; N] = std::array::from_fn(|i| wxi[i] as f32 / div);
            let zs: [f32; N] = std::array::from_fn(|i| wzi[i] as f32 / div);
            let mut out = [0.0f32; N];
            // Zig SIMD fBm: beat Rust x3.48 (x1.30 on whole-column generation).
            kbx_native::noise::fbm2(&xs, &zs, seed, octaves, &mut out);
            out
        };
        let continent = field(420.0, s, 4);
        let hills = field(90.0, s ^ 0xA5A5, 4);
        let ridge_raw = field(200.0, s ^ 0x5151, 3);
        let temp_raw = field(700.0, s ^ 0x0B10, 3);
        let wet_raw = field(520.0, s ^ 0x04E7, 3);
        let wob_t = field(40.0, s ^ 0x51, 2);
        let wob_w = field(40.0, s ^ 0x61, 2);

        for i in 0..N {
            let ridge = 1.0 - (ridge_raw[i] * 2.0).abs();
            let mountain = (continent[i] * 1.6 + 0.15).clamp(0.0, 1.0) * ridge.max(0.0).powi(2);
            let h = SEA_LEVEL as f32 + 2.0 + continent[i] * 22.0 + hills[i] * 9.0 + mountain * 48.0;
            heights[i] = (h as i32).clamp(4, CHUNK_H as i32 - 12);

            let dither = |salt: u32| ((hash2(wxi[i], wzi[i], s ^ salt) & 0xFFFF) as f32 / 65535.0 - 0.5) * 0.07;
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

    /// Biome of every cell of a column, x fastest.
    pub fn biomes(&self, cx: i32, cz: i32) -> [Biome; CHUNK_W * CHUNK_W] {
        let (mut heights, mut biomes) = ([0; CHUNK_W * CHUNK_W], [Biome::Plains; CHUNK_W * CHUNK_W]);
        self.climate(cx, cz, &mut heights, &mut biomes);
        biomes
    }

    /// Cave carving for one (x, z) line, y in `4..=cave_top`: "spaghetti"
    /// tunnels where two 3D noise fields are both near zero, plus deep
    /// caverns that widen with depth. Computed entirely by the Zig SIMD
    /// kernel `kbx_cave_line` (8 heights per step, second tunnel field only
    /// where the first one allows a tunnel).
    fn cave_line(&self, wx: i32, wz: i32, cave_top: i32, mask: &mut [u8; CHUNK_H]) {
        mask.fill(0);
        if cave_top < 4 {
            return;
        }
        let n = (cave_top - 3) as usize;
        let (x, z) = (wx as f32, wz as f32);
        kbx_native::noise::cave_line(x / 34.0, z / 34.0, x / 56.0, z / 56.0, self.seed, &mut mask[4..4 + n]);
    }

    pub fn generate(&self, cx: i32, cz: i32) -> Column {
        let mut col = Column::new(cx, cz);
        let mut heights = [0i32; CHUNK_W * CHUNK_W];
        let mut biomes = [Biome::Plains; CHUNK_W * CHUNK_W];
        let mut cave_mask = [0u8; CHUNK_H];
        self.climate(cx, cz, &mut heights, &mut biomes);

        for z in 0..CHUNK_W {
            for x in 0..CHUNK_W {
                let wx = cx * CHUNK_W as i32 + x as i32;
                let wz = cz * CHUNK_W as i32 + z as i32;
                let h = heights[z * CHUNK_W + x];
                let biome = biomes[z * CHUNK_W + x];

                let beach = h <= SEA_LEVEL + 1;
                let peak = h >= 92;
                let rocky = h >= 80 && hash2(wx, wz, self.seed ^ 77) % 3 != 0;
                let (top, filler) = if beach {
                    (SAND, SAND)
                } else if peak {
                    (SNOW, STONE)
                } else if rocky {
                    (STONE, STONE)
                } else {
                    match biome {
                        Biome::Desert => (SAND, SAND),
                        Biome::Tundra => (SNOW, DIRT),
                        _ => (GRASS, DIRT),
                    }
                };
                // Under water and beaches, keep caves away from the floor so
                // the ocean never hangs over an open hole.
                let cave_top = if h <= SEA_LEVEL + 2 { h - 6 } else { h };
                self.cave_line(wx, wz, cave_top, &mut cave_mask);

                for y in 0..CHUNK_H as i32 {
                    let b = if y == 0 {
                        BEDROCK
                    } else if y <= h {
                        if y > 3 && y <= cave_top && cave_mask[y as usize] != 0 {
                            AIR
                        } else if y < h - 4 {
                            STONE
                        } else if y < h {
                            filler
                        } else {
                            top
                        }
                    } else if y <= SEA_LEVEL {
                        WATER
                    } else {
                        break;
                    };
                    col.set(x, y as usize, z, b);
                }
            }
        }

        self.plant(&mut col, &heights, &biomes);
        col
    }

    /// Trees and cacti. They stay 2 blocks away from the column border so
    /// they never need to write into a neighbouring column.
    fn plant(&self, col: &mut Column, heights: &[i32], biomes: &[Biome]) {
        let (cx, cz) = (col.cx, col.cz);
        for z in 2..CHUNK_W - 2 {
            for x in 2..CHUNK_W - 2 {
                let h = heights[z * CHUNK_W + x];
                let ground = col.get(x, h as usize, z);
                let wx = cx * CHUNK_W as i32 + x as i32;
                let wz = cz * CHUNK_W as i32 + z as i32;
                let r = hash2(wx, wz, self.seed ^ 0x1234);
                let biome = biomes[z * CHUNK_W + x];

                if biome == Biome::Desert && ground == SAND && h > SEA_LEVEL + 1 {
                    if r % 1000 < 6 {
                        let tall = 1 + (r >> 12) as i32 % 3;
                        for y in h + 1..=h + tall {
                            col.set(x, y as usize, z, CACTUS);
                        }
                    }
                    continue;
                }

                let on_soil = ground == GRASS || (ground == SNOW && biome == Biome::Tundra);
                if !on_soil {
                    continue;
                }
                let chance = match biome {
                    Biome::Forest => 34,
                    Biome::Tundra => 4,
                    _ => 3,
                }; // per 1000
                if r % 1000 >= chance {
                    continue;
                }
                // Conifers: all tundra trees and half of the forest ones.
                let pine = biome == Biome::Tundra || (biome == Biome::Forest && (r >> 16) & 1 == 0);
                if pine {
                    let trunk = 6 + (r >> 10) as i32 % 3;
                    let top = h + trunk;
                    if top + 2 >= CHUNK_H as i32 {
                        continue;
                    }
                    // Layers from the tip down: narrow, wide, narrow, wide...
                    const RADII: [i32; 7] = [0, 1, 1, 2, 1, 2, 2];
                    for (k, &radius) in RADII.iter().enumerate() {
                        let ly = top + 1 - k as i32;
                        if ly <= h + 2 {
                            break;
                        }
                        for dz in -radius..=radius {
                            for dx in -radius..=radius {
                                if dx.abs() + dz.abs() > radius + radius / 2 {
                                    continue; // rounded layers
                                }
                                let (lx, lz) = ((x as i32 + dx) as usize, (z as i32 + dz) as usize);
                                if col.get(lx, ly as usize, lz) == AIR {
                                    col.set(lx, ly as usize, lz, LEAVES);
                                }
                            }
                        }
                    }
                    for y in h + 1..=top {
                        col.set(x, y as usize, z, LOG);
                    }
                    col.set(x, h as usize, z, DIRT);
                    continue;
                }

                let trunk = 4 + (r >> 10) as i32 % 3;
                let top = h + trunk;
                if top + 3 >= CHUNK_H as i32 {
                    continue;
                }
                for dy in -2..=1i32 {
                    let radius: i32 = if dy >= 0 { 1 } else { 2 };
                    for dz in -radius..=radius {
                        for dx in -radius..=radius {
                            if dx.abs() == radius && dz.abs() == radius && (r >> (dy + 3)) & 1 == 0 {
                                continue; // trim some corners
                            }
                            let (lx, ly, lz) =
                                ((x as i32 + dx) as usize, (top + dy) as usize, (z as i32 + dz) as usize);
                            if col.get(lx, ly, lz) == AIR {
                                col.set(lx, ly, lz, LEAVES);
                            }
                        }
                    }
                }
                col.set(x, (top + 2) as usize, z, LEAVES);
                for y in h + 1..=top {
                    col.set(x, y as usize, z, LOG);
                }
                col.set(x, h as usize, z, DIRT);
            }
        }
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
        assert_eq!(crate::persist::crc32(&all), 3_699_280_064);
    }
}