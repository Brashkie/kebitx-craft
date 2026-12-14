//! Procedurally generated 16x16 block textures (original art, made in code).
//!
//! Texel format: 0x00RRGGBB. `TRANSPARENT` marks cut-out texels (alpha test).

use kbx_voxel::block::*;
use kbx_voxel::custom;
use kbx_voxel::noise::hash3;

pub const TEX_SIZE: usize = 16;
pub const TEX_TEXELS: usize = TEX_SIZE * TEX_SIZE;
pub const TRANSPARENT: u32 = 0xFF00_0000;

/// Mip levels: 16x16, 8x8, 4x4, 2x2, 1x1.
pub const MIP_LEVELS: usize = 5;
/// Start of each mip level inside a texture's block of texels.
pub const MIP_OFFSET: [usize; MIP_LEVELS] = [0, 256, 320, 336, 340];
/// Texels reserved per texture (341 used, padded to a power of two).
pub const TEX_STRIDE: usize = 512;
/// Textures of blocks: 3 for each of the 256 ids. Those of the avatars come
/// after them (see `Avatar`).
pub const BLOCK_TEXTURES: usize = 256 * 3;

/// Which texture of a block a face uses.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Top = 0,
    Side = 1,
    Bottom = 2,
}

pub struct Textures {
    /// `256 * 3` textures (every possible block: no id read from a file or
    /// the network can be out of range), then those of the avatars;
    /// `TEX_STRIDE` texels each: the full mip chain starting at 16x16 (see
    /// `MIP_OFFSET`).
    pub data: Vec<u32>,
}

/// Halves a square texture. Cut-out texels: a destination texel is opaque
/// if at least 2 of its 4 sources are, with the average of those.
fn downsample(src: &[u32], size: usize, dst: &mut [u32]) {
    let half = size / 2;
    for y in 0..half {
        for x in 0..half {
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let t = src[(y * 2 + dy) * size + x * 2 + dx];
                if t != TRANSPARENT {
                    r += (t >> 16) & 255;
                    g += (t >> 8) & 255;
                    b += t & 255;
                    n += 1;
                }
            }
            dst[y * half + x] = if n >= 2 {
                ((r / n) << 16) | ((g / n) << 8) | (b / n)
            } else {
                TRANSPARENT
            };
        }
    }
}

#[inline]
fn rgb(r: i32, g: i32, b: i32) -> u32 {
    let c = |v: i32| v.clamp(0, 255) as u32;
    (c(r) << 16) | (c(g) << 8) | c(b)
}

/// Per-texel random value in [-1, 1].
#[inline]
fn rnd(x: usize, y: usize, salt: i32) -> f32 {
    (hash3(x as i32, y as i32, salt, 0xC0FFEE) & 0xFFFF) as f32 / 32767.5 - 1.0
}

impl Textures {
    pub fn index(block: Block, slot: Slot) -> usize {
        block as usize * 3 + slot as usize
    }

    pub fn generate() -> Textures {
        let mut data = vec![0u32; (BLOCK_TEXTURES + Avatar::COUNT) * TEX_STRIDE];
        let missing = custom::missing_face();
        for block in 0..=255u8 {
            let added = custom::get(block);
            for slot in [Slot::Top, Slot::Side, Slot::Bottom] {
                let t = &mut data[Self::index(block, slot) * TEX_STRIDE..][..TEX_STRIDE];
                for y in 0..TEX_SIZE {
                    for x in 0..TEX_SIZE {
                        t[y * TEX_SIZE + x] = match added {
                            _ if (block as usize) < BLOCK_COUNT => texel(block, slot, x, y),
                            Some(c) => c.faces[slot as usize][y * TEX_SIZE + x],
                            None if custom::texture(block).is_some() => {
                                custom::texture(block).unwrap()[slot as usize][y * TEX_SIZE + x]
                            }
                            None => missing[y * TEX_SIZE + x],
                        };
                    }
                }
                for level in 1..MIP_LEVELS {
                    let size = TEX_SIZE >> (level - 1);
                    let (src, dst) = t.split_at_mut(MIP_OFFSET[level]);
                    downsample(&src[MIP_OFFSET[level - 1]..], size, dst);
                }
            }
        }
        for (k, part) in Avatar::all().enumerate() {
            let t = &mut data[(BLOCK_TEXTURES + k) * TEX_STRIDE..][..TEX_STRIDE];
            for y in 0..TEX_SIZE {
                for x in 0..TEX_SIZE {
                    t[y * TEX_SIZE + x] = avatar_texel(part, x, y);
                }
            }
            for level in 1..MIP_LEVELS {
                let size = TEX_SIZE >> (level - 1);
                let (src, dst) = t.split_at_mut(MIP_OFFSET[level]);
                downsample(&src[MIP_OFFSET[level - 1]..], size, dst);
            }
        }
        Textures { data }
    }

    /// Full-resolution (16x16) level of a texture.
    #[inline]
    pub fn get(&self, tex: usize) -> &[u32] {
        &self.data[tex * TEX_STRIDE..][..TEX_TEXELS]
    }

    /// All mip levels of a texture.
    #[inline]
    pub fn mips(&self, tex: usize) -> &[u32] {
        &self.data[tex * TEX_STRIDE..][..TEX_STRIDE]
    }
}

/// The patterns an add-on may ask for by name, and how many colours each
/// takes.
pub const PATTERNS: [(&str, usize); 9] = [
    ("plain", 1),
    ("stone", 1),
    ("bricks", 2),
    ("tiles", 2),
    ("planks", 1),
    ("stripes", 2),
    ("checker", 2),
    ("ore", 2),
    ("crystal", 2),
];

/// A texture from a pattern and its colours (0xRRGGBB).
pub fn pattern(name: &str, colors: &[u32], seed: i32) -> Option<[u32; TEX_TEXELS]> {
    let &(_, count) = PATTERNS.iter().find(|p| p.0 == name)?;
    if colors.len() != count {
        return None;
    }
    let rgb3 = |c: u32| {
        (
            (c >> 16 & 255) as i32,
            (c >> 8 & 255) as i32,
            (c & 255) as i32,
        )
    };
    let (a, b) = (rgb3(colors[0]), rgb3(*colors.last()?));
    Some(std::array::from_fn(|i| {
        let (x, y) = (i % TEX_SIZE, i / TEX_SIZE);
        let g = (grain(x, y, seed) * 7.0) as i32;
        let soft = ((vnoise(x, y, 4, seed) - 0.5) * 26.0) as i32;
        col(match name {
            "plain" => add(a, g / 2),
            "stone" => {
                let (d1, d2, id) = cells(x, y, 7, seed);
                add(
                    a,
                    if d2 - d1 < 0.9 {
                        -26
                    } else {
                        (id as i32 % 3 - 1) * 9
                    } + g,
                )
            }
            "bricks" => {
                let shift = if y / 4 % 2 == 0 { 0 } else { 4 };
                if y % 4 == 3 || (x + shift) % 8 == 7 {
                    add(b, g)
                } else {
                    add(a, g + ((x + shift) / 8 + y / 4 * 3) as i32 % 3 * 6)
                }
            }
            "tiles" => {
                if x % 8 == 7 || y % 8 == 7 {
                    add(b, g)
                } else if x % 8 == 0 || y % 8 == 0 {
                    add(a, 18 + g)
                } else {
                    add(a, g)
                }
            }
            "planks" => add(
                a,
                if y % 4 == 3 {
                    -34
                } else {
                    g + ((x as f32 * 0.7 + (y / 4) as f32 * 5.0).sin() * 9.0) as i32
                },
            ),
            "stripes" => {
                if x / 4 % 2 == 0 {
                    add(a, g)
                } else {
                    add(b, g)
                }
            }
            "checker" => {
                if (x / 4 + y / 4) % 2 == 0 {
                    add(a, g)
                } else {
                    add(b, g)
                }
            }
            "ore" => {
                let (d1, _, id) = cells(x, y, 9, seed + 5);
                if id % 2 == 0 && d1 < 2.1 {
                    add(b, if d1 < 1.0 { 40 } else { g })
                } else {
                    add(a, soft + g)
                }
            }
            _ => {
                // Facets: each a little lighter or darker, with bright edges.
                let (d1, d2, id) = cells(x, y, 8, seed + 9);
                if d2 - d1 < 0.8 {
                    add(b, 30)
                } else {
                    mix(a, b, (id % 4) as f32 * 0.22 + (1.0 - d1 / 8.0) * 0.2)
                }
            }
        })
    }))
}

// ---- Kebitx art helpers ------------------------------------------------------

type C = (i32, i32, i32);

fn col(c: C) -> u32 {
    rgb(c.0, c.1, c.2)
}

fn add(c: C, d: i32) -> C {
    (c.0 + d, c.1 + d, c.2 + d)
}

fn mix(a: C, b: C, t: f32) -> C {
    let t = t.clamp(0.0, 1.0);
    let m = |p: i32, q: i32| (p as f32 + (q - p) as f32 * t) as i32;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// Smooth value noise in 0..1 that tiles over the 16x16 texture
/// (`cells` grid cells per side), so blocks join without seams.
fn vnoise(x: usize, y: usize, cells: usize, salt: i32) -> f32 {
    let size = TEX_SIZE as f32 / cells as f32;
    let fx = (x as f32 + 0.5) / size - 0.5;
    let fy = (y as f32 + 0.5) / size - 0.5;
    let (x0, y0) = (fx.floor(), fy.floor());
    let (tx, ty) = (fx - x0, fy - y0);
    let (tx, ty) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let h = |i: f32, j: f32| {
        let (i, j) = (
            (i as i32).rem_euclid(cells as i32),
            (j as i32).rem_euclid(cells as i32),
        );
        (hash3(i, j, salt, 0x7E11) & 0xFFFF) as f32 / 65535.0
    };
    let a = h(x0, y0) + (h(x0 + 1.0, y0) - h(x0, y0)) * tx;
    let b = h(x0, y0 + 1.0) + (h(x0 + 1.0, y0 + 1.0) - h(x0, y0 + 1.0)) * tx;
    a + (b - a) * ty
}

/// Fine grain in -1..1.
fn grain(x: usize, y: usize, salt: i32) -> f32 {
    rnd(x, y, salt)
}

/// Distances to the nearest and second-nearest of `n` feature points that
/// tile over the texture (cellular / Voronoi pattern), plus the nearest id.
fn cells(x: usize, y: usize, n: usize, salt: i32) -> (f32, f32, usize) {
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let (mut d1, mut d2, mut id) = (f32::MAX, f32::MAX, 0);
    for k in 0..n {
        let h = hash3(k as i32, 0, salt, 0xCE11);
        let (fx, fy) = (
            (h & 0xFF) as f32 / 255.0 * 16.0,
            ((h >> 8) & 0xFF) as f32 / 255.0 * 16.0,
        );
        for (ox, oy) in [
            (-16.0, -16.0),
            (0.0, -16.0),
            (16.0, -16.0),
            (-16.0, 0.0),
            (0.0, 0.0),
            (16.0, 0.0),
            (-16.0, 16.0),
            (0.0, 16.0),
            (16.0, 16.0),
        ] {
            let d = ((px - fx - ox).powi(2) + (py - fy - oy).powi(2)).sqrt();
            if d < d1 {
                d2 = d1;
                d1 = d;
                id = k;
            } else if d < d2 {
                d2 = d;
            }
        }
    }
    (d1, d2, id)
}

const SOIL: C = (128, 84, 58);
const MOSS: C = (86, 146, 66);

fn soil(x: usize, y: usize, s: i32) -> C {
    let base = add(
        SOIL,
        ((vnoise(x, y, 4, s) - 0.5) * 22.0) as i32 + (grain(x, y, s) * 5.0) as i32,
    );
    // Small round pebbles.
    let (d1, _, id) = cells(x, y, 6, s + 3);
    if d1 < 1.1 && id % 2 == 0 {
        add(base, 22)
    } else {
        base
    }
}

fn texel(block: Block, slot: Slot, x: usize, y: usize) -> u32 {
    let s = block as i32 * 7 + slot as i32;
    let (fx, fy) = (x as f32, y as f32);
    match block {
        STONE => {
            // Cool, layered rock: wavy horizontal strata plus soft blotches.
            let wave = (vnoise(x, 0, 2, s) * 3.0) as usize;
            let layer = ((y + wave) / 4) % 3;
            let base = [(116, 114, 128), (128, 126, 140), (108, 106, 120)][layer];
            let mut c = add(
                base,
                ((vnoise(x, y, 4, s + 1) - 0.5) * 18.0) as i32 + (grain(x, y, s) * 4.0) as i32,
            );
            if ((y + wave) % 4) == 0 {
                c = add(c, -14); // strata seam
            }
            col(c)
        }
        DIRT => col(soil(x, y, s)),
        GRASS => match slot {
            Slot::Top => {
                // Soft two-tone meadow with rare tiny flowers.
                let c = mix((84, 148, 70), (124, 172, 72), vnoise(x, y, 4, s));
                let c = add(c, (grain(x, y, s) * 6.0) as i32);
                let f = hash3(x as i32, y as i32, s, 0xF10) % 100;
                if f < 1 { rgb(196, 202, 108) } else { col(c) }
            }
            Slot::Bottom => col(soil(x, y, s)),
            Slot::Side => {
                // Moss fading into soil in a soft, irregular gradient.
                let edge = 4.0 + vnoise(x, 0, 4, s) * 4.0;
                let m = ((edge - fy) / 3.5 + grain(x, y, s) * 0.15).clamp(0.0, 1.0);
                col(mix(
                    soil(x, y, s + 1),
                    add(MOSS, (grain(x, y, s + 2) * 5.0) as i32),
                    m,
                ))
            }
        },
        SAND => {
            let ripple = ((fx + fy * 2.0) / 4.5 + vnoise(x, y, 2, s) * 3.0).sin();
            col(add(
                (226, 206, 164),
                (ripple * 7.0) as i32 + (grain(x, y, s) * 4.0) as i32,
            ))
        }
        _ if is_water(block) => {
            let c = (fx * 0.8 + vnoise(x, y, 2, s) * 5.0).sin()
                + (fy * 0.7 + vnoise(x, y, 4, s + 1) * 4.0).sin();
            let caustic = if c > 1.45 { 46 } else { 0 };
            col(add(
                (38, 118, 168),
                caustic + (vnoise(x, y, 4, s + 2) * 14.0) as i32,
            ))
        }
        BIRCH_LOG | PINE_LOG if slot == Slot::Side => {
            let g = (grain(x, y, s) * 5.0) as i32;
            if block == BIRCH_LOG {
                // White bark that peels in short dark dashes.
                let dash =
                    hash3((x / 5) as i32, y as i32, s, 0xB1C) % 7 == 0 && (x + y * 3) % 5 < 3;
                let curl = hash3((x / 4) as i32, (y / 2) as i32, s, 0xB1D) % 13 == 0;
                col(if dash {
                    add((62, 56, 52), g)
                } else if curl {
                    add((186, 176, 160), g)
                } else {
                    add(mix((226, 222, 212), (206, 198, 184), vnoise(x, y, 4, s)), g)
                })
            } else {
                // Reddish plates between dark cracks.
                let (d1, d2, id) = cells(x, y, 9, s);
                col(if d2 - d1 < 0.9 {
                    add((52, 34, 26), g)
                } else {
                    add(
                        (112 + (id % 3) as i32 * 8, 72 + (id % 3) as i32 * 4, 50),
                        g * 2,
                    )
                })
            }
        }
        LOG | BIRCH_LOG | PINE_LOG => match slot {
            Slot::Side => {
                let wob = (vnoise(0, y, 4, s) * 3.0) as usize;
                let groove = (x + wob) % 4 == 0;
                let c = add(
                    (104, 72, 46),
                    (grain(x, y, s) * 6.0) as i32 + ((vnoise(x, y, 2, s + 1) - 0.5) * 12.0) as i32,
                );
                col(if groove { add(c, -30) } else { c })
            }
            _ => {
                let r = ((fx - 7.5).powi(2) + (fy - 7.5).powi(2)).sqrt() + vnoise(x, y, 4, s) * 1.2;
                if r > 7.2 {
                    col((96, 66, 42))
                } else if r < 1.6 {
                    col((132, 92, 56))
                } else if (r as i32) % 3 == 0 {
                    col((150, 110, 70))
                } else {
                    col(add((186, 146, 98), (grain(x, y, s) * 5.0) as i32))
                }
            }
        },
        NEEDLES | FROST_NEEDLES => {
            // Short strokes that lean both ways.
            let v = vnoise(x, y, 8, s) * 0.6 + vnoise(x, y, 4, s + 1) * 0.4;
            if v < 0.30 {
                return TRANSPARENT;
            }
            let stroke = if (x + y * 2) % 5 == 0 || (x * 2 + 16 - y) % 7 == 0 {
                16
            } else {
                -6
            };
            let c = add(
                mix((24, 70, 52), (52, 108, 70), (v - 0.3) / 0.5),
                stroke + (grain(x, y, s) * 6.0) as i32,
            );
            // Snow lies on top and hangs a little over the sides.
            let snow = match slot {
                Slot::Top => 0.78,
                Slot::Side => (0.75 - fy / 9.0).max(0.12),
                Slot::Bottom => 0.0,
            };
            let lies = block == FROST_NEEDLES && vnoise(x, y, 8, s + 4) < snow;
            col(if lies {
                add((228, 236, 246), (grain(x, y, s) * 6.0) as i32)
            } else {
                c
            })
        }
        BIRCH_LEAVES | AUTUMN_LEAVES => {
            let v = vnoise(x, y, 4, s) * 0.55 + vnoise(x, y, 8, s + 1) * 0.45;
            if v < 0.29 {
                return TRANSPARENT;
            }
            let t = (v - 0.29) / 0.5;
            let c = if block == BIRCH_LEAVES {
                mix((98, 146, 58), (166, 192, 84), t)
            } else {
                // Each little cluster has turned a different colour.
                let (_, _, id) = cells(x, y, 8, s + 2);
                mix(
                    [(156, 58, 32), (196, 92, 34), (206, 138, 44), (150, 72, 38)][id % 4],
                    [
                        (206, 92, 44),
                        (226, 140, 52),
                        (232, 182, 74),
                        (190, 112, 52),
                    ][id % 4],
                    t,
                )
            };
            col(add(c, (grain(x, y, s) * 8.0) as i32))
        }
        MOSSY => {
            // Rock, with moss where it is damp.
            let (d1, d2, id) = cells(x, y, 5, s);
            let rock = if d2 - d1 < 0.9 {
                (82, 82, 88)
            } else {
                add((124, 124, 130), (id as i32 % 3 - 1) * 8)
            };
            let damp = vnoise(x, y, 4, s + 3) + if slot == Slot::Top { 0.22 } else { -fy * 0.012 };
            let g = (grain(x, y, s) * 6.0) as i32;
            col(if damp > 0.52 {
                add(
                    mix((70, 112, 52), (104, 146, 66), vnoise(x, y, 8, s + 4)),
                    g,
                )
            } else {
                add(rock, g)
            })
        }
        LEAVES => {
            // Rounded leaf clusters with gaps.
            let v = vnoise(x, y, 4, s) * 0.7 + vnoise(x, y, 8, s + 1) * 0.3;
            if v < 0.27 {
                TRANSPARENT
            } else {
                let c = mix((44, 112, 60), (96, 166, 72), (v - 0.27) / 0.55);
                col(add(c, (grain(x, y, s) * 7.0) as i32))
            }
        }
        PLANKS => {
            let board = y / 4;
            let tone = (hash3(board as i32, 0, s, 0xB0A) % 25) as i32 - 12;
            let gr =
                ((fx * 0.9 + board as f32 * 3.0 + vnoise(x, y, 2, s) * 3.0).sin() * 7.0) as i32;
            let joint = (x + board * 5 + 3) % 16 == 0;
            let c = add((182, 136, 84), tone + gr);
            col(if y % 4 == 3 || joint { add(c, -36) } else { c })
        }
        BEDROCK => {
            let c = add((46, 42, 56), ((vnoise(x, y, 4, s) - 0.5) * 30.0) as i32);
            let speck = hash3(x as i32, y as i32, s, 9) % 17 == 0;
            col(if speck { (96, 78, 124) } else { c })
        }
        COBBLE => {
            // Rounded cobbles (cellular pattern) with dark mortar and a soft
            // highlight in the middle of each stone.
            let (d1, d2, id) = cells(x, y, 6, s);
            if d2 - d1 < 1.1 {
                col((74, 72, 84))
            } else {
                let tone = (hash3(id as i32, 1, s, 0xC0B) % 21) as i32 - 10;
                col(add(
                    (136, 134, 146),
                    tone - (d1 * 5.0) as i32 + (grain(x, y, s) * 4.0) as i32,
                ))
            }
        }
        SNOW => {
            let sparkle = hash3(x as i32, y as i32, s, 3) % 41 == 0;
            if sparkle {
                rgb(255, 255, 255)
            } else {
                col(add(
                    (234, 240, 250),
                    ((vnoise(x, y, 4, s) - 0.5) * 12.0) as i32,
                ))
            }
        }
        GLASS => {
            let frame = x == 0 || y == 0 || x == 15 || y == 15;
            let corner = (x <= 1 || x >= 14) && (y <= 1 || y >= 14);
            let streak = (8..=10).contains(&(x + y)) && (3..13).contains(&x);
            if corner {
                rgb(150, 176, 188)
            } else if frame {
                rgb(196, 222, 232)
            } else if streak {
                rgb(232, 246, 252)
            } else {
                TRANSPARENT
            }
        }
        BRICK => {
            // Terracotta tiles in offset rows.
            let row = y / 4;
            let tile = (x + (row % 2) * 4) / 8;
            let grout = y % 4 == 3 || (x + (row % 2) * 4) % 8 == 7;
            if grout {
                col(add((206, 192, 172), (grain(x, y, s) * 4.0) as i32))
            } else {
                let tone = (hash3(tile as i32, row as i32, s, 0x7E7) % 25) as i32 - 12;
                let lift = if y % 4 == 0 { 10 } else { 0 };
                col(add(
                    (178, 94, 64),
                    tone + lift + (grain(x, y, s) * 5.0) as i32,
                ))
            }
        }
        LAMP => {
            // Faceted amber crystal in a dark frame, bright at the core.
            if x == 0 || y == 0 || x == 15 || y == 15 {
                return rgb(84, 58, 38);
            }
            let d = (fx - 7.5).abs() + (fy - 7.5).abs();
            let facet = (d / 2.5) as i32;
            let c = match facet {
                0 => (255, 236, 170),
                1 => (255, 210, 120),
                2 => (246, 176, 80),
                3 => (232, 152, 62),
                _ => (214, 130, 52),
            };
            col(add(c, (grain(x, y, s) * 5.0) as i32))
        }
        CACTUS => match slot {
            Slot::Side => {
                let rib = x % 4 == 1;
                let spine = !rib && x % 4 == 2 && hash3(x as i32, y as i32, s, 4) % 5 == 0;
                if spine {
                    rgb(234, 238, 204)
                } else if rib {
                    col(add((50, 112, 60), (grain(x, y, s) * 5.0) as i32))
                } else {
                    col(add((72, 146, 78), (grain(x, y, s) * 6.0) as i32))
                }
            }
            _ => {
                let r = ((fx - 7.5).powi(2) + (fy - 7.5).powi(2)).sqrt();
                col(if r > 6.5 {
                    (50, 112, 60)
                } else {
                    add((126, 176, 96), (grain(x, y, s) * 6.0) as i32)
                })
            }
        },
        // Player avatar textures (texture-only ids).
        SKIN => match slot {
            Slot::Top => col(add((74, 48, 28), (grain(x, y, s) * 12.0) as i32)), // hair
            Slot::Side if y < 4 => col(add((74, 48, 28), (grain(x, y, s) * 12.0) as i32)),
            _ => col(add((226, 184, 146), (grain(x, y, s) * 5.0) as i32)),
        },
        FACE => {
            let eye = (6..8).contains(&y) && ((3..6).contains(&x) || (10..13).contains(&x));
            let pupil = eye && (x == 4 || x == 11);
            let mouth = (11..13).contains(&y) && (6..10).contains(&x);
            if y < 3 {
                col(add((74, 48, 28), (grain(x, y, s) * 12.0) as i32))
            } else if pupil {
                rgb(40, 50, 90)
            } else if eye {
                rgb(240, 240, 240)
            } else if mouth {
                rgb(150, 82, 74)
            } else {
                col(add((226, 184, 146), (grain(x, y, s) * 5.0) as i32))
            }
        }
        SHIRT => {
            let collar = slot == Slot::Side && y < 2;
            col(add(
                if collar {
                    (36, 80, 150)
                } else {
                    (52, 112, 200)
                },
                (grain(x, y, s) * 8.0) as i32,
            ))
        }
        PANTS => col(add((40, 48, 86), (grain(x, y, s) * 8.0) as i32)),
        // Mossling: mossy back with darker tufts, cream belly.
        MOSS_FUR => {
            let moss = |x: usize, y: usize| {
                let tuft = cells(x, y, 5, s ^ 0x77).0 < 1.6;
                add(
                    if tuft { (62, 112, 52) } else { (96, 150, 70) },
                    (grain(x, y, s) * 14.0) as i32,
                )
            };
            match slot {
                Slot::Top => col(moss(x, y)),
                Slot::Bottom => col(add((222, 206, 162), (grain(x, y, s) * 6.0) as i32)),
                // Sides: moss above a soft wavy line, cream belly below.
                Slot::Side => {
                    let edge = 9.0 + ((x as f32) * 0.9).sin() * 1.2;
                    if (y as f32) < edge {
                        col(moss(x, y))
                    } else {
                        col(add((222, 206, 162), (grain(x, y, s) * 6.0) as i32))
                    }
                }
            }
        }
        MOSS_FACE => {
            // Big round eyes with a highlight, rosy cheeks, tiny mouth.
            let d = |cx: f32, cy: f32| {
                ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt()
            };
            let (l, r) = (d(4.5, 7.0), d(11.5, 7.0));
            if y < 3 {
                col(add((96, 150, 70), (grain(x, y, s) * 14.0) as i32))
            } else if l < 1.0 && x < 5 || r < 1.0 && x < 12 {
                rgb(250, 250, 245)
            } else if l < 2.3 || r < 2.3 {
                rgb(30, 34, 40)
            } else if d(2.5, 11.0) < 1.6 || d(13.5, 11.0) < 1.6 {
                rgb(232, 150, 140)
            } else if y == 11 && (7..9).contains(&x) {
                rgb(120, 70, 60)
            } else {
                col(add((230, 214, 170), (grain(x, y, s) * 5.0) as i32))
            }
        }
        // Dunehopper: warm sand with a darker back, pale belly.
        HOPPER_FUR => {
            let g = (grain(x, y, s) * 9.0) as i32;
            match slot {
                Slot::Top => col(add(
                    mix((176, 118, 66), (214, 164, 104), vnoise(x, y, 4, s)),
                    g,
                )),
                Slot::Bottom => col(add((246, 230, 200), g / 2)),
                Slot::Side => {
                    let t = (y as f32 / 11.0).powi(2);
                    col(add(
                        if y > 11 {
                            (246, 230, 200)
                        } else {
                            mix((188, 130, 76), (226, 182, 122), t)
                        },
                        g,
                    ))
                }
            }
        }
        HOPPER_FACE => {
            // Wide dark eyes low on the head, pale muzzle, small dark nose.
            let d = |cx: f32, cy: f32| {
                ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt()
            };
            if d(3.2, 6.4) < 0.9 || d(12.2, 6.4) < 0.9 {
                rgb(252, 248, 238)
            } else if d(3.5, 7.5) < 2.5 || d(12.5, 7.5) < 2.5 {
                rgb(38, 24, 22)
            } else if d(8.0, 10.5) < 1.3 {
                rgb(92, 48, 44)
            } else if d(8.0, 12.5) < 4.0 {
                col(add((246, 230, 200), (grain(x, y, s) * 5.0) as i32))
            } else {
                col(add((214, 164, 104), (grain(x, y, s) * 9.0) as i32))
            }
        }
        // Frosthorn: long blue-grey wool in hanging locks, frosted on top.
        HORN_WOOL => {
            let lock = ((x as f32 * 1.3 + (y as f32 * 0.5).sin()).sin() * 11.0) as i32;
            let g = lock + (grain(x, y, s) * 10.0) as i32;
            match slot {
                Slot::Top => col(add(
                    mix((214, 226, 238), (150, 168, 190), vnoise(x, y, 4, s)),
                    g / 2,
                )),
                Slot::Bottom => col(add((74, 86, 108), g / 2)),
                Slot::Side => col(add(
                    mix((176, 194, 214), (92, 108, 134), y as f32 / 15.0),
                    g,
                )),
            }
        }
        HORN_FACE => {
            // Small calm eyes, a broad muzzle with nostrils, frosty brow.
            let eye = (6..8).contains(&y) && ((2..4).contains(&x) || (12..14).contains(&x));
            let nostril = y == 12 && (x == 6 || x == 9);
            if eye {
                if y == 6 {
                    rgb(230, 236, 244)
                } else {
                    rgb(26, 30, 44)
                }
            } else if nostril {
                rgb(52, 44, 52)
            } else if y >= 9 && (4..12).contains(&x) {
                col(add((128, 112, 116), (grain(x, y, s) * 6.0) as i32))
            } else {
                col(add(
                    mix((206, 220, 234), (120, 138, 164), y as f32 / 12.0),
                    (grain(x, y, s) * 12.0) as i32,
                ))
            }
        }
        HORN => {
            let ring = if (x + y) % 5 == 0 { -34 } else { 0 };
            col(add(
                mix((236, 226, 200), (176, 160, 134), y as f32 / 15.0),
                ring + (grain(x, y, s) * 6.0) as i32,
            ))
        }
        // Glimmer: an amber lantern with a bright core; veined wings.
        GLIMMER => {
            let d = ((x as f32 - 7.5).powi(2) + (y as f32 - 7.5).powi(2)).sqrt();
            match slot {
                Slot::Side => col(mix((255, 250, 214), (250, 176, 78), d / 9.0)),
                _ => col(add((122, 84, 60), (grain(x, y, s) * 10.0) as i32)),
            }
        }
        GLIMMER_WING => {
            let d = ((x as f32 - 7.5).powi(2) + (y as f32 - 7.5).powi(2)).sqrt();
            let vein = x == y || x + y == 15 || (6.0..7.2).contains(&d);
            if d > 7.8 || !vein && (x + y) % 2 == 0 {
                TRANSPARENT
            } else if vein {
                rgb(255, 222, 160)
            } else {
                rgb(196, 224, 232)
            }
        }
        _ => creature_texel(block, slot, x, y, s),
    }
}

/// Skins and faces of the creatures that came later.
fn creature_texel(block: Block, slot: Slot, x: usize, y: usize, s: i32) -> u32 {
    let g = (grain(x, y, s) * 9.0) as i32;
    let d =
        |cx: f32, cy: f32| ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
    // A face with two round eyes, `apart` from the middle, with a glint.
    let face = |base: C, apart: f32, cy: f32, r: f32| {
        let nearest =
            |dx: f32, dy: f32| d(8.0 - apart + dx, cy + dy).min(d(8.0 + apart + dx, cy + dy));
        let glint = nearest(-r * 0.35, -r * 0.35) < r * 0.4;
        col(if nearest(0.0, 0.0) >= r {
            base
        } else if glint {
            (246, 244, 238)
        } else {
            (28, 24, 28)
        })
    };
    let fy = y as f32;
    match block {
        STAG_FUR => {
            // Russet, pale below, with a fawn's spots on the back.
            let spot = cells(x, y, 7, s + 1).0 < 1.2 && y < 8;
            let c = mix(
                (150, 98, 60),
                (190, 146, 100),
                if slot == Slot::Side {
                    fy / 15.0
                } else {
                    vnoise(x, y, 4, s) * 0.5
                },
            );
            col(if slot == Slot::Bottom {
                add((216, 196, 164), g / 2)
            } else if spot {
                add((228, 208, 176), g / 2)
            } else {
                add(c, g)
            })
        }
        STAG_FACE => {
            let muzzle = y > 8 && (5..11).contains(&x);
            face(
                if d(8.0, 13.0) < 1.8 {
                    (46, 34, 32)
                } else if muzzle {
                    add((212, 186, 150), g / 2)
                } else {
                    add((162, 110, 70), g)
                },
                5.2,
                7.0,
                1.6,
            )
        }
        PEBBLE => {
            let (d1, d2, id) = cells(x, y, 5, s);
            col(if d2 - d1 < 0.8 {
                (78, 78, 86)
            } else {
                add((132, 130, 138), (id as i32 % 3 - 1) * 10 + g / 2)
            })
        }
        PEBBLE_FACE => face(
            if y == 12 && (6..10).contains(&x) {
                (64, 60, 66)
            } else {
                add((138, 136, 144), g / 2)
            },
            3.4,
            7.5,
            2.1,
        ),
        FEATHER => {
            let row = (y + (x / 3) % 2 * 2) % 4 == 3;
            let c = match slot {
                Slot::Top => mix((92, 112, 150), (124, 146, 182), vnoise(x, y, 4, s)),
                Slot::Side => mix((132, 148, 178), (238, 230, 212), fy / 13.0),
                Slot::Bottom => (240, 234, 220),
            };
            col(add(c, g / 2 - if row { 14 } else { 0 }))
        }
        LARK_FACE => face(
            if y > 9 {
                add((240, 232, 214), g / 2)
            } else {
                add((112, 132, 168), g / 2)
            },
            4.6,
            6.5,
            1.9,
        ),
        SCALES => {
            let arc = ((x % 4) as f32 - 1.5).powi(2) + ((y + x / 4 % 2 * 2) % 4) as f32 * 1.4 > 4.6;
            let c = match slot {
                Slot::Top => (46, 116, 138),
                Slot::Side => mix((64, 150, 168), (236, 178, 108), (fy - 4.0) / 11.0),
                Slot::Bottom => (240, 214, 170),
            };
            col(add(c, g / 2 - if arc { 18 } else { 0 }))
        }
        FIN_FACE => {
            let mouth = y == 11 && (6..10).contains(&x);
            face(
                if mouth {
                    (110, 60, 56)
                } else {
                    add(mix((70, 154, 172), (236, 186, 120), fy / 15.0), g / 2)
                },
                5.5,
                6.0,
                2.2,
            )
        }
        SHELL => {
            let (d1, d2, id) = cells(x, y, 7, s);
            col(if d2 - d1 < 1.0 {
                add((64, 48, 34), g / 2)
            } else {
                add(
                    mix((126, 98, 56), (158, 134, 74), (id % 3) as f32 / 2.0),
                    10 - (d1 * 5.0) as i32 + g / 2,
                )
            })
        }
        TURTLE_SKIN => {
            let plate = cells(x, y, 10, s).0 < 1.3;
            col(add(if plate { (86, 104, 62) } else { (116, 132, 82) }, g))
        }
        TURTLE_FACE => face(
            if y == 11 && (5..11).contains(&x) {
                (72, 78, 48)
            } else {
                add((124, 140, 88), g / 2)
            },
            4.6,
            6.5,
            1.7,
        ),
        FOX_FUR => {
            let c = match slot {
                Slot::Top => mix((176, 84, 46), (206, 112, 60), vnoise(x, y, 4, s)),
                Slot::Side => {
                    if y > 11 {
                        (238, 226, 208)
                    } else {
                        mix((186, 92, 50), (216, 128, 72), fy / 12.0)
                    }
                }
                Slot::Bottom => (240, 228, 210),
            };
            col(add(c, g))
        }
        FOX_FACE => {
            // White cheeks that meet at the muzzle.
            let cheek = fy > 7.0 + (x as f32 - 7.5).abs() * 0.25;
            face(
                add(
                    if cheek {
                        (240, 230, 214)
                    } else {
                        (202, 106, 58)
                    },
                    g / 2,
                ),
                4.4,
                6.8,
                1.5,
            )
        }
        // Hushwing: tawny, barred, pale below.
        OWL_FEATHER => {
            let bar = (y + x / 4) % 4 == 0;
            let c = match slot {
                Slot::Top => mix((124, 90, 58), (96, 68, 44), vnoise(x, y, 4, s)),
                Slot::Side => mix((160, 122, 80), (206, 178, 132), fy / 15.0),
                Slot::Bottom => (226, 210, 180),
            };
            col(add(c, if bar && slot != Slot::Bottom { -30 } else { g }))
        }
        OWL_FACE => {
            // A pale disc, amber rings round big eyes, a small hooked beak.
            let eye = d(4.6, 7.0).min(d(11.4, 7.0));
            let beak = (9..12).contains(&y) && (x as f32 - 7.5).abs() < (12 - y) as f32 * 0.55;
            face(
                if beak {
                    (200, 150, 64)
                } else if eye < 3.1 {
                    (236, 172, 58)
                } else if d(8.0, 8.0) < 7.6 {
                    add((236, 222, 196), g / 2)
                } else {
                    add((150, 112, 72), g)
                },
                3.4,
                7.0,
                2.1,
            )
        }
        // Snowpuff: white with a blue-grey breath, whiter below.
        HARE_FUR => col(match slot {
            Slot::Bottom => (246, 248, 250),
            _ => add(
                mix((238, 242, 248), (206, 214, 228), vnoise(x, y, 4, s)),
                g / 2,
            ),
        }),
        HARE_FACE => face(
            if d(8.0, 10.6) < 1.3 {
                (230, 150, 162)
            } else {
                add((240, 243, 248), g / 2)
            },
            4.0,
            6.6,
            1.4,
        ),
        // Bramblebeetle: a shell that turns from green to violet, split
        // down the middle, with a shine.
        BEETLE_SHELL => {
            let c = mix((38, 150, 96), (88, 70, 178), vnoise(x, y, 3, s));
            col(match slot {
                Slot::Bottom => (34, 30, 36),
                _ if slot == Slot::Top && (x == 7 || x == 8) => (22, 34, 36),
                _ if slot == Slot::Top && d(5.0, 4.5) < 2.0 => add(c, 70),
                Slot::Side => add(c, g - 30),
                _ => add(c, g),
            })
        }
        BEETLE_FACE => face(add((62, 56, 70), g / 2), 3.6, 6.8, 1.4),
        BEETLE_LEG => col(add((36, 32, 40), g / 2)),
        _ => rgb(255, 0, 255),
    }
}

// ---- avatars ----------------------------------------------------------------

/// The colours a player can choose for each part of their avatar.
pub mod look {
    pub type C = (i32, i32, i32);
    pub const SKINS: [C; 6] = [
        (246, 212, 182),
        (228, 186, 148),
        (200, 152, 112),
        (164, 114, 78),
        (124, 86, 58),
        (90, 60, 42),
    ];
    pub const HAIRS: [C; 7] = [
        (42, 32, 28),
        (94, 60, 34),
        (170, 114, 60),
        (222, 186, 112),
        (178, 72, 42),
        (152, 152, 160),
        (64, 96, 168),
    ];
    pub const JACKETS: [C; 8] = [
        (38, 128, 128),
        (204, 152, 42),
        (172, 52, 62),
        (62, 112, 62),
        (52, 72, 134),
        (124, 72, 144),
        (222, 112, 42),
        (72, 74, 82),
    ];
    pub const SCARVES: [C; 8] = [
        (200, 52, 48),
        (236, 222, 190),
        (96, 170, 222),
        (82, 166, 92),
        (232, 132, 168),
        (240, 200, 60),
        (140, 90, 190),
        (60, 60, 70),
    ];
    pub const TROUSERS: [C; 4] = [(56, 72, 112), (152, 132, 92), (44, 44, 50), (82, 92, 58)];
    /// How many of each: skin, hair, jacket, scarf, trousers.
    pub const COUNTS: [u8; 5] = [
        SKINS.len() as u8,
        HAIRS.len() as u8,
        JACKETS.len() as u8,
        SCARVES.len() as u8,
        TROUSERS.len() as u8,
    ];
}

/// A texture of an avatar, with the colour it comes in.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Avatar {
    Skin(u8),
    Face(u8),
    Hair(u8),
    Jacket(u8),
    /// The front of the jacket: zip and pockets.
    JacketFront(u8),
    Sleeve(u8),
    Scarf(u8),
    Trousers(u8),
    Boots,
    Pack,
    /// The flap of the backpack, outwards.
    PackFlap,
    Belt,
}

impl Avatar {
    pub const COUNT: usize = 6 + 6 + 7 + 8 * 3 + 8 + 4 + 4;

    /// Every texture, in the order they are stored.
    pub fn all() -> impl Iterator<Item = Avatar> {
        use look::*;
        let n = |c: usize, f: fn(u8) -> Avatar| (0..c as u8).map(f);
        n(SKINS.len(), Avatar::Skin)
            .chain(n(SKINS.len(), Avatar::Face))
            .chain(n(HAIRS.len(), Avatar::Hair))
            .chain(n(JACKETS.len(), Avatar::Jacket))
            .chain(n(JACKETS.len(), Avatar::JacketFront))
            .chain(n(JACKETS.len(), Avatar::Sleeve))
            .chain(n(SCARVES.len(), Avatar::Scarf))
            .chain(n(TROUSERS.len(), Avatar::Trousers))
            .chain([Avatar::Boots, Avatar::Pack, Avatar::PackFlap, Avatar::Belt])
    }

    /// Its index among all textures (as a quad takes it).
    pub fn index(self) -> u16 {
        use look::*;
        let at = |base: usize, n: u8, of: usize| base + (n as usize).min(of - 1);
        let (s, h, j) = (SKINS.len(), HAIRS.len(), JACKETS.len());
        let k = match self {
            Avatar::Skin(n) => at(0, n, s),
            Avatar::Face(n) => at(s, n, s),
            Avatar::Hair(n) => at(2 * s, n, h),
            Avatar::Jacket(n) => at(2 * s + h, n, j),
            Avatar::JacketFront(n) => at(2 * s + h + j, n, j),
            Avatar::Sleeve(n) => at(2 * s + h + 2 * j, n, j),
            Avatar::Scarf(n) => at(2 * s + h + 3 * j, n, SCARVES.len()),
            Avatar::Trousers(n) => at(2 * s + h + 3 * j + SCARVES.len(), n, TROUSERS.len()),
            Avatar::Boots => Self::COUNT - 4,
            Avatar::Pack => Self::COUNT - 3,
            Avatar::PackFlap => Self::COUNT - 2,
            Avatar::Belt => Self::COUNT - 1,
        };
        (BLOCK_TEXTURES + k) as u16
    }
}

fn shade(c: C, k: f32) -> C {
    (
        (c.0 as f32 * k) as i32,
        (c.1 as f32 * k) as i32,
        (c.2 as f32 * k) as i32,
    )
}

fn avatar_texel(part: Avatar, x: usize, y: usize) -> u32 {
    use look::*;
    let s = 0xA7A7 + part.index() as i32;
    let (fx, fy) = (x as f32, y as f32);
    let cloth = |c: C, amount: f32| {
        col(add(
            c,
            (grain(x, y, s) * amount) as i32 + ((x + y) % 2) as i32 * 3,
        ))
    };
    match part {
        Avatar::Skin(n) => col(add(SKINS[n as usize], (grain(x, y, s) * 4.0) as i32)),
        Avatar::Face(n) => {
            let skin = SKINS[n as usize];
            let white = (7..10).contains(&y) && ((3..6).contains(&x) || (10..13).contains(&x));
            let iris = (7..10).contains(&y) && (x == 4 || x == 5 || x == 10 || x == 11);
            let spark = y == 7 && (x == 4 || x == 10);
            let brow = y == 5 && ((3..6).contains(&x) || (10..13).contains(&x));
            let cheek = (10..12).contains(&y) && (x == 2 || x == 3 || x == 12 || x == 13);
            let mouth = y == 12 && (6..10).contains(&x) || y == 11 && (x == 5 || x == 10);
            if spark {
                rgb(250, 250, 250)
            } else if iris {
                rgb(52, 40, 34)
            } else if white {
                rgb(244, 244, 240)
            } else if brow {
                col(shade(skin, 0.55))
            } else if mouth {
                col(mix(shade(skin, 0.6), (150, 60, 60), 0.5))
            } else if cheek {
                col(mix(skin, (232, 120, 120), 0.35))
            } else {
                // A little darker towards the edges: the head looks round.
                let edge = (fx - 7.5).abs().max((fy - 7.5).abs()) / 7.5;
                col(add(
                    shade(skin, 1.0 - 0.08 * edge * edge),
                    (grain(x, y, s) * 3.0) as i32,
                ))
            }
        }
        Avatar::Hair(n) => {
            let streak = vnoise(x, 0, 8, s) * 0.7 + vnoise(x, y, 4, s ^ 9) * 0.3;
            col(add(
                shade(HAIRS[n as usize], 0.8 + 0.4 * streak),
                (grain(x, y, s) * 6.0) as i32,
            ))
        }
        Avatar::Jacket(n) => {
            let c = JACKETS[n as usize];
            if y >= 14 {
                cloth(shade(c, 0.78), 4.0) // hem
            } else if x == 0 || x == 15 {
                cloth(shade(c, 0.86), 4.0) // seam
            } else {
                cloth(c, 6.0)
            }
        }
        Avatar::JacketFront(n) => {
            let c = JACKETS[n as usize];
            let zip = x == 7 || x == 8;
            let pocket = (9..13).contains(&y) && ((2..6).contains(&x) || (10..14).contains(&x));
            let flap = y == 9 && ((2..6).contains(&x) || (10..14).contains(&x));
            if zip {
                if y % 2 == 0 {
                    rgb(206, 206, 196)
                } else {
                    rgb(150, 150, 142)
                }
            } else if y < 2 {
                cloth(shade(c, 0.75), 4.0) // collar
            } else if flap {
                cloth(shade(c, 0.7), 3.0)
            } else if pocket {
                cloth(shade(c, 0.88), 4.0)
            } else if y >= 14 {
                cloth(shade(c, 0.78), 4.0)
            } else {
                cloth(c, 6.0)
            }
        }
        Avatar::Sleeve(n) => {
            let c = shade(JACKETS[n as usize], 0.86);
            if y >= 13 {
                cloth(shade(c, 0.72), 3.0)
            } else {
                cloth(c, 6.0)
            }
        }
        Avatar::Scarf(n) => {
            let c = SCARVES[n as usize];
            let band = (y / 3) % 2 == 1;
            // Knit: little Vs.
            let knit = (x as i32 + if y % 2 == 0 { 0 } else { 1 }) % 2 == 0;
            let base = if band { shade(c, 0.78) } else { c };
            col(add(
                base,
                if knit { 8 } else { -6 } + (grain(x, y, s) * 4.0) as i32,
            ))
        }
        Avatar::Trousers(n) => {
            let c = TROUSERS[n as usize];
            let weave = (x + 2 * y) % 4 < 2;
            if x == 0 || x == 15 {
                cloth(shade(c, 0.8), 3.0)
            } else {
                col(add(
                    c,
                    if weave { 6 } else { -4 } + (grain(x, y, s) * 4.0) as i32,
                ))
            }
        }
        Avatar::Boots => {
            let leather: C = (110, 72, 44);
            if y >= 12 {
                col(add((46, 36, 32), (grain(x, y, s) * 4.0) as i32)) // sole
            } else if (2..10).contains(&y) && (x == 7 || x == 8) && y % 2 == 0 {
                rgb(220, 206, 170) // laces
            } else {
                col(add(
                    shade(leather, 0.9 + 0.2 * vnoise(x, y, 4, s)),
                    (grain(x, y, s) * 5.0) as i32,
                ))
            }
        }
        Avatar::Pack | Avatar::PackFlap => {
            let canvas: C = (150, 128, 86);
            let strap = x == 3 || x == 12;
            if part == Avatar::PackFlap && y < 7 {
                if y == 6 {
                    col(shade(canvas, 0.6))
                } else {
                    cloth(shade(canvas, 0.85), 5.0)
                }
            } else if part == Avatar::PackFlap && (7..10).contains(&y) && (7..9).contains(&x) {
                rgb(196, 172, 96) // buckle
            } else if strap {
                cloth((92, 70, 48), 4.0)
            } else {
                cloth(canvas, 7.0)
            }
        }
        Avatar::Belt => {
            if (6..10).contains(&x) && (4..12).contains(&y) {
                if (7..9).contains(&x) && (6..10).contains(&y) {
                    rgb(70, 54, 40)
                } else {
                    rgb(204, 176, 98)
                }
            } else {
                col(add((70, 50, 36), (grain(x, y, s) * 4.0) as i32))
            }
        }
    }
}
