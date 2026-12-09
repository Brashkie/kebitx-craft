//! Kebitx native code: the parts written in Zig and C, with safe Rust
//! wrappers. Each lives here because it beat the Rust version clearly in a
//! head-to-head benchmark with bit-identical output (see README, "Language
//! competition"); the losing implementations were deleted.

/// 2D fBm and 3D gradient noise (Zig, `@Vector` SIMD).
pub mod noise {
    unsafe extern "C" {
        fn kbx_cave_line(x34: f32, z34: f32, x56: f32, z56: f32, n: usize, seed: u32, mask: *mut u8);
        fn kbx_fbm2(xs: *const f32, ys: *const f32, n: usize, seed: u32, octaves: u32, out: *mut f32);
    }

    /// `out[i] = fbm2(xs[i], ys[i], seed, octaves)` for independent points.
    pub fn fbm2(xs: &[f32], ys: &[f32], seed: u32, octaves: u32, out: &mut [f32]) {
        assert!(ys.len() == xs.len() && out.len() >= xs.len());
        // SAFETY: all slices are valid for `xs.len()` elements.
        unsafe { kbx_fbm2(xs.as_ptr(), ys.as_ptr(), xs.len(), seed, octaves, out.as_mut_ptr()) }
    }

    /// Cave mask of one (x, z) line for heights `4 .. 4 + mask.len()`:
    /// `mask[i] = 1` if y = 4 + i is carved (tunnels + deep caverns).
    /// `x34`, `z34`, `x56`, `z56`: world x / z divided by 34 and by 56.
    pub fn cave_line(x34: f32, z34: f32, x56: f32, z56: f32, seed: u32, mask: &mut [u8]) {
        // SAFETY: `mask` is valid for `mask.len()` bytes.
        unsafe { kbx_cave_line(x34, z34, x56, z56, mask.len(), seed, mask.as_mut_ptr()) }
    }
}

/// LOD downsampling of a 48 x 128 x 48 region into 24 x 64 x 24 cells (Zig).
pub mod lod {
    /// Block ids the downsampling rules use (layout shared with `zig/lod.zig`).
    #[repr(C)]
    pub struct LodIds {
        pub water: u8,
        pub flow_lo: u8,
        pub flow_hi: u8,
        pub glass: u8,
        pub leaves: u8,
    }

    pub const REGION: usize = 48 * 48 * 128;
    pub const GRID: usize = 24 * 24 * 64;

    unsafe extern "C" {
        fn kbx_lod_build(
            blocks: *const u8,
            sky: *const u8,
            blk: *const u8,
            out_blocks: *mut u8,
            out_cover: *mut u8,
            out_sky: *mut u8,
            out_blk: *mut u8,
            ids: *const LodIds,
        );
    }

    /// `out` = (blocks, cover, sky, block light) of the grid.
    pub fn build(blocks: &[u8], sky: &[u8], blk: &[u8], out: [&mut [u8]; 4], ids: &LodIds) {
        assert!(blocks.len() == REGION && sky.len() == REGION && blk.len() == REGION);
        let [ob, oc, os, ol] = out;
        assert!(ob.len() == GRID && oc.len() == GRID && os.len() == GRID && ol.len() == GRID);
        // SAFETY: sizes checked above.
        unsafe {
            kbx_lod_build(
                blocks.as_ptr(),
                sky.as_ptr(),
                blk.as_ptr(),
                ob.as_mut_ptr(),
                oc.as_mut_ptr(),
                os.as_mut_ptr(),
                ol.as_mut_ptr(),
                ids,
            )
        }
    }
}

/// Voxel light propagation over a 48 x 128 x 48 region (C).
pub mod light {
    pub const RW: usize = 48;
    pub const H: usize = 128;
    pub const RVOL: usize = RW * RW * H;

    unsafe extern "C" {
        fn kbx_light_c(
            blocks: *const u8,
            sky: *mut u8,
            blk: *mut u8,
            queue: *mut u32,
            inq: *mut u8,
            opacity: *const u8,
            emission: *const u8,
        );
    }

    /// Computes sky and block light. `queue` and `inq` are scratch space.
    pub fn compute(
        blocks: &[u8],
        sky: &mut [u8],
        blk: &mut [u8],
        queue: &mut [u32],
        inq: &mut [u8],
        opacity: &[u8; 256],
        emission: &[u8; 256],
    ) {
        for len in [blocks.len(), sky.len(), blk.len(), queue.len(), inq.len()] {
            assert_eq!(len, RVOL);
        }
        // SAFETY: every buffer holds RVOL elements; tables hold 256.
        unsafe {
            kbx_light_c(
                blocks.as_ptr(),
                sky.as_mut_ptr(),
                blk.as_mut_ptr(),
                queue.as_mut_ptr(),
                inq.as_mut_ptr(),
                opacity.as_ptr(),
                emission.as_ptr(),
            )
        }
    }
}
