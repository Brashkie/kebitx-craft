//! Voxel lighting: sky light and block light (0..=15).
//!
//! Light travels at most 15 blocks, so the light of a column depends only on
//! the 3x3 columns around it (any source two columns away is >= 17 blocks
//! from every cell of the centre). The mesher therefore copies that 48x128x48
//! region into a reusable per-thread scratch buffer and computes exact light
//! there: no global light state, no cross-chunk update queues.

use crate::block::{AIR, BEDROCK, Block, emission, is_clear, is_water, opacity};
use crate::chunk::{CHUNK_H, CHUNK_W, COLUMN_VOLUME, Column};

/// Width of the region in blocks (3 columns).
pub const RW: usize = CHUNK_W * 3;
const RVOL: usize = RW * RW * CHUNK_H;
const _: () = assert!(RW == kbx_native::light::RW && CHUNK_H == kbx_native::light::H);
/// Light is worked out only on the rows z the mesher reads: the centre
/// column and a border of one block, or of two in the LOD window.
const _: () = assert!(
    kbx_native::light::ROWS.start <= CHUNK_W - 2 && kbx_native::light::ROWS.end >= 2 * CHUNK_W + 2
);

pub struct Region {
    pub blocks: Box<[Block]>,
    sky: Vec<u8>,
    blk: Vec<u8>,
    scratch: kbx_native::light::Scratch,
}

impl Default for Region {
    fn default() -> Self {
        Self::new()
    }
}

impl Region {
    pub fn new() -> Region {
        Region {
            blocks: new_block_buffer(),
            sky: vec![0; RVOL],
            blk: vec![0; RVOL],
            scratch: Default::default(),
        }
    }

    /// Exchanges the block buffer with `other` (zero-copy hand-over of a
    /// region prepared on another thread).
    pub fn swap_blocks(&mut self, other: &mut Box<[Block]>) {
        assert_eq!(other.len(), RVOL);
        std::mem::swap(&mut self.blocks, other);
    }

    /// True when the 16-high section `sy` of the centre column is all air.
    pub fn center_section_empty(&self, sy: usize) -> bool {
        (sy * 16..sy * 16 + 16).all(|y| {
            (CHUNK_W..2 * CHUNK_W).all(|z| {
                let i = Self::idx(CHUNK_W, y, z);
                self.blocks[i..i + CHUNK_W].iter().all(|&b| b == AIR)
            })
        })
    }

    #[inline]
    pub fn idx(x: usize, y: usize, z: usize) -> usize {
        (y * RW + z) * RW + x
    }

    /// Copies the 3x3 columns; `cols[(dz + 1) * 3 + (dx + 1)]`, centre = 4.
    pub fn load(&mut self, cols: [&Column; 9]) {
        copy_columns(&mut self.blocks, cols);
    }

    /// Block at region coordinates (x, z in 0..48); y may be out of range.
    #[inline]
    pub fn block(&self, x: i32, y: i32, z: i32) -> Block {
        if y < 0 {
            BEDROCK
        } else if y >= CHUNK_H as i32 {
            AIR
        } else {
            self.blocks[Self::idx(x as usize, y as usize, z as usize)]
        }
    }

    /// Combined light max(sky, block) at region coordinates (z in
    /// `kbx_native::light::ROWS`).
    #[inline]
    pub fn light(&self, x: i32, y: i32, z: i32) -> u8 {
        if y < 0 {
            0
        } else if y >= CHUNK_H as i32 {
            15
        } else {
            let i = Self::idx(x as usize, y as usize, z as usize);
            self.sky[i].max(self.blk[i])
        }
    }

    /// The cells of row (y, z) that are air, leaves, water and clear (bit x),
    /// after `compute_light`.
    #[inline]
    pub fn kinds(&self, y: i32, z: usize) -> [u64; 4] {
        self.scratch.row(y, z)
    }

    /// The sky and block light arrays; only rows `kbx_native::light::ROWS`
    /// are lit.
    pub fn light_arrays(&self) -> (&[u8], &[u8]) {
        (&self.sky, &self.blk)
    }

    /// (sky light, block light) at region coordinates (z in
    /// `kbx_native::light::ROWS`).
    #[inline]
    pub fn light_pair(&self, x: i32, y: i32, z: i32) -> (u8, u8) {
        if y < 0 {
            (0, 0)
        } else if y >= CHUNK_H as i32 {
            (15, 0)
        } else {
            let i = Self::idx(x as usize, y as usize, z as usize);
            (self.sky[i], self.blk[i])
        }
    }

    /// Computes sky and block light for the rows the mesher reads.
    pub fn compute_light(&mut self) {
        kbx_native::light::compute(
            &self.blocks,
            &mut self.sky,
            &mut self.blk,
            &LIGHT,
            &mut self.scratch,
        );
    }
}

/// A zeroed block buffer the size of a region.
pub fn new_block_buffer() -> Box<[Block]> {
    vec![AIR; RVOL].into_boxed_slice()
}

/// Copies 3x3 columns into a region-sized block buffer;
/// `cols[(dz + 1) * 3 + (dx + 1)]`, centre = 4.
///
/// The destination in order, a band of 16 rows at a time: each row is a
/// piece of 16 blocks from each of the band's 3 columns. Language-competition
/// round 29: x1.8 over the column-by-column copy it replaced, tied with ASM.
pub fn copy_columns(dst: &mut [Block], cols: [&Column; 9]) {
    const LAYER: usize = CHUNK_W * CHUNK_W;
    let cols: [&[Block; COLUMN_VOLUME]; 9] = cols.map(|c| (&*c.blocks).try_into().unwrap());
    let (pieces, rest) = dst.as_chunks_mut::<CHUNK_W>();
    assert!(rest.is_empty() && pieces.len() == RVOL / CHUNK_W);
    for (y, layer) in pieces.chunks_exact_mut(3 * RW).enumerate() {
        for (band, rows) in layer.chunks_exact_mut(3 * CHUNK_W).enumerate() {
            let src: [&[Block]; 3] =
                std::array::from_fn(|k| &cols[band * 3 + k][y * LAYER..][..LAYER]);
            for (z, row) in rows.chunks_exact_mut(3).enumerate() {
                for (piece, s) in row.iter_mut().zip(src) {
                    piece.copy_from_slice(&s[z * CHUNK_W..][..CHUNK_W]);
                }
            }
        }
    }
}

/// What every block does to light, for the native code.
static LIGHT: kbx_native::light::Blocks = kbx_native::light::Blocks::new(&KIND, &EMISSION);

/// What each block is to light and sight. The build stops if that and its
/// `opacity` do not agree.
pub const KIND: [usize; 256] = {
    use kbx_native::light::{ABSORBS, CLEAR, LEAVES, OPAQUE, WATER};
    let mut t = [OPAQUE; 256];
    let mut i = 0;
    while i < 256 {
        let b = i as u8;
        if b == AIR {
            t[i] = kbx_native::light::AIR;
        } else if crate::block::is_leaves(b) {
            t[i] = LEAVES;
        } else if is_water(b) {
            t[i] = WATER;
        } else if is_clear(b) {
            t[i] = CLEAR;
        }
        assert!(
            opacity(b) == if t[i] == OPAQUE { 15 } else { ABSORBS[t[i]] },
            "opacity changed: update KIND"
        );
        i += 1;
    }
    t
};
const EMISSION: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = emission(i as u8);
        i += 1;
    }
    t
};
#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::{LAMP, STONE};

    fn region_with(f: impl Fn(&mut Column)) -> Region {
        let cols: Vec<Column> = (0..9)
            .map(|n| {
                let mut c = Column::new(n % 3, n / 3);
                f(&mut c);
                c
            })
            .collect();
        let refs: [&Column; 9] = std::array::from_fn(|i| &cols[i]);
        let mut r = Region::new();
        r.load(refs);
        r.compute_light();
        r
    }

    #[test]
    fn open_sky_is_fully_lit() {
        let r = region_with(|_| {});
        assert_eq!(r.light(20, 10, 20), 15);
    }

    #[test]
    fn sealed_room_is_dark_and_lamp_falls_off() {
        // Solid stone everywhere except a pocket of air with a lamp.
        let r = region_with(|c| {
            for v in c.blocks.iter_mut() {
                *v = STONE;
            }
        });
        assert_eq!(r.light(24, 10, 24), 0);

        let mut r = Region::new();
        let mut cols: Vec<Column> = (0..9).map(|n| Column::new(n % 3, n / 3)).collect();
        for c in &mut cols {
            c.blocks.fill(STONE);
        }
        // Tunnel along x in the centre column, lamp at its start.
        for x in 0..16 {
            cols[4].set(x, 10, 8, AIR);
        }
        cols[4].set(0, 10, 8, LAMP);
        let refs: [&Column; 9] = std::array::from_fn(|i| &cols[i]);
        r.load(refs);
        r.compute_light();
        assert_eq!(r.light(16 + 1, 10, 16 + 8), 14);
        assert_eq!(r.light(16 + 5, 10, 16 + 8), 10);
    }
}
