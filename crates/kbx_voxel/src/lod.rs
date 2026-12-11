//! Level of detail 1: the 3x3-column region downsampled to 2x2x2-block cells.
//!
//! A cell is *drawn* solid if any of its 8 blocks is solid, so a LOD column
//! always covers at least the volume of the real terrain. But a cell only
//! *hides* a neighbouring face if all 8 of its blocks are solid ("cover"):
//! otherwise a full-resolution neighbour with air in that spot would leave a
//! hole. The visible block type is the topmost solid block of the cell.

use crate::block::{AIR, BEDROCK, Block, WATER, is_water};
use crate::chunk::CHUNK_H;
use crate::light::{OPACITY, RW, Region};
use crate::mesh::Grid;

/// Grid width in cells (3 columns x 8 cells).
pub const LW: usize = RW / 2;
/// Grid height in cells.
pub const LH: usize = CHUNK_H / 2;

const CLASS_WATER: u8 = 1;
const CLASS_AIR: u8 = 2;
/// Light can be inside (opacity < 15).
const CLASS_OPEN: u8 = 4;
/// Per block id: water / air / open bits, derived from the block rules.
/// Only used to check, at compile time, that the Zig kernel's assumptions
/// still hold.
const CLASS: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let b = i as u8;
        t[i] = (if is_water(b) { CLASS_WATER } else { 0 })
            | (if b == AIR { CLASS_AIR } else { 0 })
            | (if OPACITY[i] < 15 { CLASS_OPEN } else { 0 });
        i += 1;
    }
    t
};


/// Ids the Zig kernel needs, taken from the block registry.
const ZIG_IDS: kbx_native::lod::LodIds = kbx_native::lod::LodIds {
    water: WATER,
    flow_lo: crate::block::FLOW_1,
    flow_hi: crate::block::FLOW_7,
    glass: crate::block::GLASS,
    clear_lo: crate::block::CUSTOM_CLEAR.start,
    clear_hi: crate::block::CUSTOM_CLEAR.end - 1,
    leaves: crate::block::LEAVES,
};

// The Zig kernel assumes: water = WATER or FLOW_1..=FLOW_7, and the blocks
// light can be in are exactly air, water, glass, clear add-on blocks and leaves. If the block
// rules change, this stops the build instead of silently diverging.
const _: () = {
    let mut i = 0;
    while i < 256 {
        let b = i as u8;
        let water = b == WATER || (b >= ZIG_IDS.flow_lo && b <= ZIG_IDS.flow_hi);
        let open = b == AIR || water || b == ZIG_IDS.glass || (b >= ZIG_IDS.clear_lo && b <= ZIG_IDS.clear_hi) || b == ZIG_IDS.leaves;
        assert!(water == ((CLASS[i] & CLASS_WATER) != 0), "water rule changed: update zig/lod.zig");
        assert!(open == ((CLASS[i] & CLASS_OPEN) != 0), "opacity rule changed: update zig/lod.zig");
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
        LodGrid { blocks: vec![AIR; n], cover: vec![AIR; n], sky: vec![0; n], blk: vec![0; n] }
    }

    #[inline]
    fn idx(x: usize, y: usize, z: usize) -> usize {
        (y * LW + z) * LW + x
    }

    /// Downsamples a region whose light has already been computed.
    ///
    /// Zig kernel (`kbx_native/zig/lod.zig`), 24 cells per step with
    /// @Vector: it beat the Rust version x10.6 with identical meshes, so the
    /// Rust version was removed.
    pub fn build(&mut self, r: &Region) {
        let (sky, blk) = r.light_arrays();
        kbx_native::lod::build(
            &r.blocks,
            sky,
            blk,
            [&mut self.blocks, &mut self.cover, &mut self.sky, &mut self.blk],
            &ZIG_IDS,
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
