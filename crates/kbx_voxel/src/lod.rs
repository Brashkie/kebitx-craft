//! Level of detail 1: the 3x3-column region downsampled to 2x2x2-block cells.
//!
//! A cell is *drawn* solid if any of its 8 blocks is solid, so a LOD column
//! always covers at least the volume of the real terrain. But a cell only
//! *hides* a neighbouring face if all 8 of its blocks are solid ("cover"):
//! otherwise a full-resolution neighbour with air in that spot would leave a
//! hole. The visible block type is the topmost solid block of the cell.

use crate::block::{AIR, BEDROCK, Block, WATER, is_water};
use crate::chunk::CHUNK_H;
use crate::light::{KIND, RW, Region};
use crate::mesh::Grid;

/// Grid width in cells (3 columns x 8 cells).
pub const LW: usize = RW / 2;
/// Grid height in cells.
pub const LH: usize = CHUNK_H / 2;

/// Ids the kernel needs, taken from the block registry.
const IDS: kbx_native::lod::LodIds = kbx_native::lod::LodIds {
    water: WATER,
    flow_lo: crate::block::FLOW_1,
    flow_hi: crate::block::FLOW_7,
    glass: crate::block::GLASS,
    clear_lo: crate::block::CUSTOM_CLEAR.start,
    clear_hi: crate::block::CUSTOM_CLEAR.end - 1,
    leaves: crate::block::LEAVES,
    leaf_lo: crate::block::OTHER_LEAVES.start,
    leaf_hi: crate::block::OTHER_LEAVES.end - 1,
};

// The kernel assumes: water = WATER or FLOW_1..=FLOW_7, and the blocks
// light can be in are exactly air, water, glass, clear add-on blocks and leaves. If the block
// rules change, this stops the build instead of silently diverging.
const _: () = {
    let mut i = 0;
    while i < 256 {
        let b = i as u8;
        let water = b == WATER || (b >= IDS.flow_lo && b <= IDS.flow_hi);
        let open = b == AIR
            || water
            || b == IDS.glass
            || (b >= IDS.clear_lo && b <= IDS.clear_hi)
            || b == IDS.leaves
            || (b >= IDS.leaf_lo && b <= IDS.leaf_hi);
        assert!(water == is_water(b), "water rule changed: update asm/lod.S");
        assert!(
            open == (KIND[i] != kbx_native::light::OPAQUE),
            "opacity rule changed: update asm/lod.S"
        );
        i += 1;
    }
};

pub struct LodGrid {
    blocks: Vec<Block>,
    /// What the cell looks like to a neighbour's face: AIR (or WATER) unless
    /// all 8 blocks are solid.
    cover: Vec<Block>,
    sky: Vec<u8>,
    blk: Vec<u8>,
}

impl Default for LodGrid {
    fn default() -> Self {
        Self::new()
    }
}

impl LodGrid {
    pub fn new() -> LodGrid {
        let n = LW * LW * LH;
        LodGrid {
            blocks: vec![AIR; n],
            cover: vec![AIR; n],
            sky: vec![0; n],
            blk: vec![0; n],
        }
    }

    #[inline]
    fn idx(x: usize, y: usize, z: usize) -> usize {
        (y * LW + z) * LW + x
    }

    /// Downsamples a region whose light has already been computed: only the
    /// cells the mesher reads (the centre column and a 1-cell border).
    ///
    /// ASM kernel (`kbx_native/asm/lod.S`), round 27 winner: x1.11 over Zig,
    /// which was removed with C, Rust and Fortran.
    pub fn build(&mut self, r: &Region) {
        let (sky, blk) = r.light_arrays();
        kbx_native::lod::build(
            &r.blocks,
            sky,
            blk,
            [
                &mut self.blocks,
                &mut self.cover,
                &mut self.sky,
                &mut self.blk,
            ],
            &IDS,
        );
    }
}
impl Grid for LodGrid {
    #[inline]
    fn block(&self, x: i32, y: i32, z: i32) -> Block {
        if y < 0 {
            BEDROCK
        } else if y >= LH as i32 {
            AIR
        } else {
            self.blocks[Self::idx(x as usize, y as usize, z as usize)]
        }
    }

    #[inline]
    fn cover(&self, x: i32, y: i32, z: i32) -> Block {
        if y < 0 {
            BEDROCK
        } else if y >= LH as i32 {
            AIR
        } else {
            self.cover[Self::idx(x as usize, y as usize, z as usize)]
        }
    }

    #[inline]
    fn light_pair(&self, x: i32, y: i32, z: i32) -> (u8, u8) {
        if y < 0 {
            (0, 0)
        } else if y >= LH as i32 {
            (15, 0)
        } else {
            let i = Self::idx(x as usize, y as usize, z as usize);
            (self.sky[i], self.blk[i])
        }
    }

    fn vertex_light(&self, f: [i32; 3], _ua: usize, _va: usize) -> ([u8; 4], [u8; 4]) {
        crate::mesh::flat_light(self, f)
    }
}
