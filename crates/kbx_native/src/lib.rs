//! Kebitx native code: the parts written in Zig, C and assembly, with safe Rust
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

/// Colour grading of one row (C, round 5 winner).
pub mod post {
    unsafe extern "C" {
        fn kbx_c_grade_row(row: *mut u32, n: usize, lut: *const u32, vig_x: *const u16, vy: u32);
    }

    /// Tone curve (three pre-shifted channel tables) and vignette over one
    /// row: per channel `(lut[c] * v) >> 8` with `v = vig_x[x] * vy >> 8`.
    pub fn grade_row(row: &mut [u32], lut: &[[u32; 256]; 3], vig_x: &[u16], vy: u32) {
        let n = row.len().min(vig_x.len());
        // SAFETY: `row` and `vig_x` hold `n` elements, `lut` 768 contiguous u32.
        unsafe { kbx_c_grade_row(row.as_mut_ptr(), n, lut.as_ptr().cast(), vig_x.as_ptr(), vy) }
    }
}

/// CRC-32 by carry-less multiplication folding (x86-64 assembly, round 5
/// winner: x50 over the byte-table Rust version, x11.6 over C slicing-by-8).
pub mod crc {
    unsafe extern "C" {
        fn kbx_asm_crc32_fold(state: u32, p: *const u8, n: usize) -> u32;
    }

    /// Whether this CPU can run it (PCLMULQDQ + AVX; every x86-64 CPU
    /// since about 2011). Detected once, then cached.
    pub fn available() -> bool {
        use std::sync::OnceLock;
        static OK: OnceLock<bool> = OnceLock::new();
        *OK.get_or_init(|| std::arch::is_x86_feature_detected!("pclmulqdq") && std::arch::is_x86_feature_detected!("avx"))
    }

    /// Standard CRC-32 (IEEE, init / final inversion). The 16-byte multiple
    /// of inputs of 64+ bytes is folded in assembly; the remaining bytes go
    /// through `tail(state, bytes)` (the raw register update). Panics if
    /// `available()` is false.
    pub fn crc32(data: &[u8], tail: impl Fn(u32, &[u8]) -> u32) -> u32 {
        assert!(available(), "CRC-32 folding needs PCLMULQDQ + AVX");
        let mut state = !0u32;
        let mut rest = data;
        if data.len() >= 64 {
            let n = data.len() & !15;
            // SAFETY: `data` holds at least `n` bytes; n >= 64, a multiple of 16.
            state = unsafe { kbx_asm_crc32_fold(state, data.as_ptr(), n) };
            rest = &data[n..];
        }
        !tail(state, rest)
    }
}

/// Smooth per-vertex light + ambient occlusion of one mesher face (Zig,
/// round 7 winner: x1.2 over Rust, which was deleted; C was close behind
/// and was deleted too).
pub mod vlight {
    /// Read-only view of a full-resolution 48 x 128 x 48 region, plus the
    /// mesher's tables (passed in so the results match bit for bit).
    #[repr(C)]
    pub struct VlCtx {
        pub blocks: *const u8,
        pub sky: *const u8,
        pub blk: *const u8,
        pub occludes: *const u8,
        pub light_curve: *const f32,
        pub ao_curve: *const f32,
    }

    unsafe extern "C" {
        fn kbx_zig_vertex_light(g: *const VlCtx, fx: i32, fy: i32, fz: i32, ua: u32, va: u32, sky: *mut [u8; 4], blk: *mut [u8; 4]);
    }

    /// (sky, block) brightness 0..=255 at the 4 corners of the face whose
    /// front cell is `f`, corners ordered (0,0) (1,0) (1,1) (0,1) in (ua, va).
    ///
    /// # Safety
    /// `g` must point at valid arrays of a 48 x 128 x 48 region (tables of
    /// 256 / 16 / 4 entries) and `f` +- 1 must lie inside it horizontally.
    pub unsafe fn vertex_light(g: &VlCtx, f: [i32; 3], ua: usize, va: usize) -> ([u8; 4], [u8; 4]) {
        let (mut s, mut b) = ([0u8; 4], [0u8; 4]);
        unsafe { kbx_zig_vertex_light(g, f[0], f[1], f[2], ua as u32, va as u32, &mut s, &mut b) };
        (s, b)
    }
}

/// Nearest-neighbour scaling of pixel rows (x86-64 assembly, round 8 winner:
/// x1.17 over C and Rust intrinsics, x4.6 over scalar Rust).
pub mod blit {
    unsafe extern "C" {
        fn kbx_asm_scale_row(dst: *mut u32, n: usize, src: *const u32, src_w: usize, step: u32);
    }

    /// `dst[i] = src[(i * step) >> 16]` with `step = src.len() * 65536 /
    /// dst.len()`: fills `dst` with the whole of `src`. Rows up to 32767
    /// pixels. Shrinking, and CPUs without AVX2, use the scalar loop.
    pub fn scale_row(dst: &mut [u32], src: &[u32]) {
        if dst.is_empty() || src.is_empty() {
            return;
        }
        assert!(dst.len() < 32768 && src.len() < 32768);
        let step = ((src.len() << 16) / dst.len()) as u32;
        if dst.len() >= src.len() && std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 is present; every index is below `src.len()`
            // and the kernel checks that its 8-pixel loads fit in `src`.
            unsafe { kbx_asm_scale_row(dst.as_mut_ptr(), dst.len(), src.as_ptr(), src.len(), step) }
        } else {
            scale_row_scalar(dst, src, step);
        }
    }

    fn scale_row_scalar(dst: &mut [u32], src: &[u32], step: u32) {
        for (i, d) in dst.iter_mut().enumerate() {
            *d = src[((i as u64 * step as u64) >> 16) as usize];
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn assembly_scaling_matches_scalar() {
            let src: Vec<u32> = (0..1300u32).map(|i| i.wrapping_mul(2_654_435_761)).collect();
            for sw in [1usize, 7, 8, 9, 31, 320, 960, 1277] {
                for dw in [1, 5, sw, sw + 1, sw + 8, sw + 100, sw * 2, 1920] {
                    let (mut a, mut b) = (vec![0; dw], vec![0; dw]);
                    scale_row(&mut a, &src[..sw]);
                    scale_row_scalar(&mut b, &src[..sw], ((sw << 16) / dw) as u32);
                    assert!(a == b, "{sw} -> {dw}");
                }
            }
        }
    }
}

/// Geometry: compressed quads to screen-space triangles (C, round 9 winner:
/// x2.3 over scalar Rust).
pub mod geom {
    /// Camera, screen and section, as the kernels read them.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct GeomCtx {
        pub pos: [f32; 3],
        pub r: [f32; 3],
        pub u: [f32; 3],
        pub f: [f32; 3],
        pub fpx: f32,
        pub cx: f32,
        pub cy: f32,
        pub tan_x: f32,
        pub tan_y: f32,
        pub w: f32,
        pub h: f32,
        pub mip_scale: f32,
        pub origin: [f32; 3],
        pub scale: f32,
        /// 1 for water blocks, by block id.
        pub water: &'static [u8; 256],
        pub face_shade: [u16; 6],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default, Debug, PartialEq)]
    pub struct Vert {
        pub x: f32,
        pub y: f32,
        pub iw: f32,
        pub uw: f32,
        pub vw: f32,
        pub sw: f32,
        pub bw: f32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Tri {
        pub v: [Vert; 3],
        /// Texels per pixel at view depth 1 (mip selection), 0 = mips off.
        pub lod_k: f32,
        pub tex: u16,
        pub shade: u16,
        /// Inclusive range of pixel rows covered.
        pub y0: i16,
        pub y1: i16,
    }

    unsafe extern "C" {
        fn kbx_geom(c: *const GeomCtx, q: *const [u8; 16], n: usize, o: *mut Tri, on: *mut usize, w: *mut Tri, wn: *mut usize) -> usize;
    }

    /// Appends the triangles of `quads` (16-byte `kbx_voxel::Quad`s) in
    /// order, water to its own list. Returns how many quads were processed:
    /// fewer than all means the next one crosses the near plane, and the
    /// caller must clip it and continue after it.
    ///
    /// # Safety
    /// Every quad's face (byte 5) must be in 0..=5.
    pub unsafe fn setup(c: &GeomCtx, quads: &[[u8; 16]], out: &mut Vec<Tri>, water: &mut Vec<Tri>) -> usize {
        debug_assert!(quads.iter().all(|q| q[5] < 6));
        out.reserve(quads.len() * 2);
        water.reserve(quads.len() * 2);
        let (mut no, mut nw) = (out.len(), water.len());
        // SAFETY: a quad makes at most two triangles and both vectors have
        // room for them; the kernel initialises every triangle it counts.
        unsafe {
            let done = kbx_geom(c, quads.as_ptr(), quads.len(), out.as_mut_ptr(), &mut no, water.as_mut_ptr(), &mut nw);
            out.set_len(no);
            water.set_len(nw);
            done
        }
    }
}
