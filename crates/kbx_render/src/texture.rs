//! Procedurally generated 16x16 block textures (original art, made in code).
//!
//! Texel format: 0x00RRGGBB. `TRANSPARENT` marks cut-out texels (alpha test).

use kbx_voxel::block::*;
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

/// Which texture of a block a face uses.
#[derive(Clone, Copy)]
pub enum Slot {
    Top = 0,
    Side = 1,
    Bottom = 2,
}

pub struct Textures {
    /// `BLOCK_COUNT * 3` textures, `TEX_STRIDE` texels each: the full mip
    /// chain starting at 16x16 (see `MIP_OFFSET`).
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
            dst[y * half + x] = if n >= 2 { ((r / n) << 16) | ((g / n) << 8) | (b / n) } else { TRANSPARENT };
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

fn noisy(base: (i32, i32, i32), amount: f32, x: usize, y: usize, salt: i32) -> u32 {
    let n = (rnd(x, y, salt) * amount) as i32;
    rgb(base.0 + n, base.1 + n, base.2 + n)
}

impl Textures {
    pub fn index(block: Block, slot: Slot) -> usize {
        block as usize * 3 + slot as usize
    }

    pub fn generate() -> Textures {
        let mut data = vec![0u32; BLOCK_COUNT * 3 * TEX_STRIDE];
        for block in 0..BLOCK_COUNT as u8 {
            for slot in [Slot::Top, Slot::Side, Slot::Bottom] {
                let t = &mut data[Self::index(block, slot) * TEX_STRIDE..][..TEX_STRIDE];
                for y in 0..TEX_SIZE {
                    for x in 0..TEX_SIZE {
                        t[y * TEX_SIZE + x] = texel(block, slot, x, y);
                    }
                }
                for level in 1..MIP_LEVELS {
                    let size = TEX_SIZE >> (level - 1);
                    let (src, dst) = t.split_at_mut(MIP_OFFSET[level]);
                    downsample(&src[MIP_OFFSET[level - 1]..], size, dst);
                }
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

fn texel(block: Block, slot: Slot, x: usize, y: usize) -> u32 {
    let s = block as i32 * 7 + slot as i32;
    match block {
        STONE => {
            let blotch = rnd(x / 3, y / 2, s + 100) > 0.55;
            noisy(if blotch { (104, 106, 112) } else { (124, 126, 130) }, 14.0, x, y, s)
        }
        DIRT => noisy((121, 85, 58), 18.0, x, y, s),
        GRASS => match slot {
            Slot::Top => noisy((86, 150, 62), 20.0, x, y, s),
            Slot::Bottom => noisy((121, 85, 58), 18.0, x, y, s),
            Slot::Side => {
                let edge = 3 + (rnd(x, 0, s + 9) * 1.5 + 1.0) as usize;
                if y < edge { noisy((86, 150, 62), 18.0, x, y, s) } else { noisy((121, 85, 58), 18.0, x, y, s + 1) }
            }
        },
        SAND => noisy((222, 207, 160), 10.0, x, y, s),
        _ if is_water(block) => {
            let wave = ((x as f32 * 0.8 + y as f32 * 0.4).sin() * 8.0) as i32;
            rgb(40 + wave, 92 + wave, 190 + wave)
        }
        LOG => match slot {
            Slot::Side => {
                let stripe = if (x + (rnd(0, y / 4, s) > 0.0) as usize) % 4 == 0 { -22.0 } else { 0.0 };
                let c = noisy((104, 76, 46), 10.0, x, y, s);
                shade(c, stripe)
            }
            _ => {
                let (dx, dy) = (x as f32 - 7.5, y as f32 - 7.5);
                let r = (dx * dx + dy * dy).sqrt();
                if r > 7.0 {
                    noisy((104, 76, 46), 8.0, x, y, s)
                } else if (r as i32) % 2 == 0 {
                    noisy((176, 140, 92), 6.0, x, y, s)
                } else {
                    noisy((150, 116, 72), 6.0, x, y, s)
                }
            }
        },
        LEAVES => {
            if rnd(x, y, s + 3) > 0.62 {
                TRANSPARENT
            } else {
                noisy((52, 118, 44), 26.0, x, y, s)
            }
        }
        PLANKS => {
            let board = y / 4;
            let seam = y % 4 == 3 || (x + board * 5) % 16 == 0;
            let c = noisy((168, 128, 80), 10.0, x, y, s + board as i32);
            if seam { shade(c, -36.0) } else { c }
        }
        BEDROCK => noisy((60, 60, 64), 40.0, x / 2, y / 2, s),
        COBBLE => {
            let cell = hash3((x / 4) as i32, (y / 4 + (x / 8)) as i32, s, 5) % 3;
            let mortar = x % 4 == 0 || (y + x / 8 * 2) % 4 == 0;
            if mortar { noisy((84, 84, 88), 8.0, x, y, s) } else { noisy((128 + cell as i32 * 10, 128 + cell as i32 * 10, 132), 12.0, x, y, s) }
        }
        SNOW => noisy((240, 244, 250), 6.0, x, y, s),
        GLASS => {
            let border = x == 0 || y == 0 || x == 15 || y == 15;
            let glint = (x + y == 6 || x + y == 8) && x > 1 && y > 1;
            if border { rgb(210, 230, 235) } else if glint { rgb(235, 245, 250) } else { TRANSPARENT }
        }
        BRICK => {
            let row = y / 4;
            let mortar = y % 4 == 3 || (x + (row % 2) * 4) % 8 == 7;
            if mortar { noisy((190, 184, 172), 8.0, x, y, s) } else { noisy((150, 70, 52), 16.0, x, y, s) }
        }
        LAMP => {
            let frame = x == 0 || y == 0 || x == 15 || y == 15;
            let (dx, dy) = (x as f32 - 7.5, y as f32 - 7.5);
            let glow = (1.0 - (dx * dx + dy * dy).sqrt() / 10.0).max(0.0);
            if frame {
                noisy((110, 84, 50), 8.0, x, y, s)
            } else {
                noisy((230 + (glow * 25.0) as i32, 190 + (glow * 50.0) as i32, 110 + (glow * 60.0) as i32), 10.0, x, y, s)
            }
        }
        CACTUS => match slot {
            Slot::Side => {
                let rib = x % 4 == 1;
                let spine = rnd(x, y, s + 4) > 0.85 && !rib;
                if spine { rgb(210, 220, 170) } else if rib { noisy((40, 104, 40), 8.0, x, y, s) } else { noisy((60, 140, 56), 10.0, x, y, s) }
            }
            _ => {
                let ring = x == 0 || y == 0 || x == 15 || y == 15;
                if ring { noisy((40, 104, 40), 8.0, x, y, s) } else { noisy((120, 170, 90), 10.0, x, y, s) }
            }
        },
        _ => rgb(255, 0, 255),
    }
}

fn shade(c: u32, amount: f32) -> u32 {
    let a = amount as i32;
    rgb(((c >> 16) & 255) as i32 + a, ((c >> 8) & 255) as i32 + a, (c & 255) as i32 + a)
}
