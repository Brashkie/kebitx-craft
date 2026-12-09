//! Chunk column storage: 16 x 128 x 16 blocks, 1 byte each (32 KiB).
//! Memory layout is x-fastest, then z, then y, so a horizontal slice of a
//! section is contiguous (good cache locality for meshing).

use crate::block::{AIR, Block};
use crate::mesh::Quad;

pub const CHUNK_W: usize = 16;
pub const CHUNK_H: usize = 128;
pub const SECTIONS: usize = CHUNK_H / 16;
pub const COLUMN_VOLUME: usize = CHUNK_W * CHUNK_W * CHUNK_H;

pub struct Column {
    pub cx: i32,
    pub cz: i32,
    pub blocks: Box<[Block]>,
    /// One quad list per 16-high section, for per-section frustum culling.
    pub sections: Vec<Vec<Quad>>,
    /// Per section: which pairs of faces are connected through open space
    /// (bit `a * 6 + b`). Used for cave/occlusion culling.
    pub connectivity: [u64; SECTIONS],
    pub needs_mesh: bool,
    /// Bumped on every change that invalidates the mesh; a mesh computed
    /// from an older version is shown but re-requested.
    pub version: u32,
    /// Changed by the player: its remesh jumps the streaming queue.
    pub edited: bool,
    /// True once a mesh (even a stale one) has been received.
    pub has_mesh: bool,
    /// Level of detail of the current mesh (0 = full, 1 = half resolution).
    pub mesh_lod: u8,
    /// Blocks differ from what is on disk / what the generator produces.
    pub modified: bool,
    /// Blocks differ from what the seed generates (edited, or loaded from a
    /// save). A server sends such columns to clients; the rest they generate.
    pub custom: bool,
}

/// Connectivity value meaning "every face sees every other face".
pub const ALL_CONNECTED: u64 = (1 << 36) - 1;

#[inline]
pub fn faces_connected(connectivity: u64, a: usize, b: usize) -> bool {
    connectivity & (1 << (a * 6 + b)) != 0
}

impl Column {
    pub fn new(cx: i32, cz: i32) -> Column {
        Column {
            cx,
            cz,
            blocks: vec![AIR; COLUMN_VOLUME].into_boxed_slice(),
            sections: Vec::new(),
            connectivity: [ALL_CONNECTED; SECTIONS],
            needs_mesh: true,
            version: 0,
            edited: false,
            has_mesh: false,
            mesh_lod: 0,
            modified: false,
            custom: false,
        }
    }

    #[inline]
    pub fn index(x: usize, y: usize, z: usize) -> usize {
        (y * CHUNK_W + z) * CHUNK_W + x
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> Block {
        self.blocks[Self::index(x, y, z)]
    }

    #[inline]
    pub fn set(&mut self, x: usize, y: usize, z: usize, b: Block) {
        self.blocks[Self::index(x, y, z)] = b;
    }

    /// True when the 16-high section `sy` contains only air.
    pub fn section_empty(&self, sy: usize) -> bool {
        let start = Self::index(0, sy * 16, 0);
        self.blocks[start..start + 16 * 16 * 16].iter().all(|&b| b == AIR)
    }

    pub fn quad_count(&self) -> usize {
        self.sections.iter().map(Vec::len).sum()
    }
}
