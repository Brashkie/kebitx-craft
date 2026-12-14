//! Kebitx native code: the parts written in Zig, C and assembly, with safe Rust
//! wrappers. Each lives here because it beat the Rust version clearly in a
//! head-to-head benchmark with bit-identical output (see README, "Language
//! competition"); the losing implementations were deleted.
//!
//! On x86-64 most kernels come in two builds, for CPUs with AVX2 and with
//! SSE4.1. Those the game needs on any CPU have a third, `_port` (ARM64; on
//! x86-64 the tests check it gives the same). Those that are x86-64 only
//! (assembly, and the AVX2 parts of Vivid) have, elsewhere, stand-ins that
//! are never called: their wrappers ask the CPU first.

/// Whether the CPU has an x86-64 feature (never, on other CPUs).
#[macro_export]
macro_rules! has {
    ($f:tt) => {{
        #[cfg(target_arch = "x86_64")]
        let yes = std::arch::is_x86_feature_detected!($f);
        #[cfg(not(target_arch = "x86_64"))]
        let yes = false;
        yes
    }};
}

/// Kernels that exist on x86-64 only; elsewhere, stand-ins never called.
macro_rules! x86_only {
    ($( $(#[$m:meta])* fn $f:ident($($a:ident: $t:ty),* $(,)?) $(-> $r:ty)?; )*) => {
        #[cfg(target_arch = "x86_64")]
        unsafe extern "C" { $( $(#[$m])* fn $f($($a: $t),*) $(-> $r)?; )* }
        $(
            #[cfg(not(target_arch = "x86_64"))]
            #[allow(unused_variables, clippy::too_many_arguments)]
            unsafe extern "C" fn $f($($a: $t),*) $(-> $r)? {
                unreachable!(concat!(stringify!($f), " is for x86-64 only"))
            }
        )*
    };
}

/// Of the three builds of a kernel, the one for `build`.
macro_rules! pick {
    ($build:expr, $avx2:ident, $sse41:ident, $port:ident) => {
        match $build {
            $crate::Build::Avx2 => $avx2,
            $crate::Build::Sse41 => $sse41,
            $crate::Build::Port => $port,
        }
    };
}

/// The build of a kernel that this CPU runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Build {
    Avx2,
    Sse41,
    Port,
}

impl Build {
    pub fn of_this_cpu() -> Build {
        if has!("avx2") {
            Build::Avx2
        } else if has!("sse4.1") {
            Build::Sse41
        } else {
            Build::Port
        }
    }
}

/// 2D fBm and 3D gradient noise (Zig, `@Vector` SIMD).
pub mod noise {
    x86_only! {
        fn kbx_fbm_avx2(
            x0: i32,
            z0: i32,
            nx: i32,
            nz: i32,
            div: f32,
            seed: u32,
            octaves: i32,
            out: *mut f32,
        );
        fn kbx_fbm_sse41(
            x0: i32,
            z0: i32,
            nx: i32,
            nz: i32,
            div: f32,
            seed: u32,
            octaves: i32,
            out: *mut f32,
        );
        fn kbx_caves_avx2(x0: i32, z0: i32, seed: u32, top: i32, mask: *mut u8);
        fn kbx_caves_sse41(x0: i32, z0: i32, seed: u32, top: i32, mask: *mut u8);
    }
    unsafe extern "C" {
        fn kbx_fbm_port(
            x0: i32,
            z0: i32,
            nx: i32,
            nz: i32,
            div: f32,
            seed: u32,
            octaves: i32,
            out: *mut f32,
        );
        fn kbx_caves_port(x0: i32, z0: i32, seed: u32, top: i32, mask: *mut u8);
    }

    /// Fractal noise of `octaves` at the `nx * nz` points (x0 + i, z0 + j) /
    /// `div`, x fastest. A point has the same value whatever grid it is in.
    pub fn fbm(
        (x0, z0): (i32, i32),
        (nx, nz): (usize, usize),
        div: f32,
        seed: u32,
        octaves: u32,
        out: &mut [f32],
    ) {
        assert!(
            (1..=256).contains(&nx)
                && nz < 1 << 20
                && out.len() == nx * nz
                && div >= 8.0
                && octaves <= 4
        );
        let f = pick!(
            crate::Build::of_this_cpu(),
            kbx_fbm_avx2,
            kbx_fbm_sse41,
            kbx_fbm_port
        );
        // SAFETY: `out` has all the points; 256 of them at least 1 / 8 of a
        // cell apart, 8 times finer in the last octave, fit in its tables.
        unsafe {
            f(
                x0,
                z0,
                nx as i32,
                nz as i32,
                div,
                seed,
                octaves as i32,
                out.as_mut_ptr(),
            )
        }
    }

    /// Caves of the column whose corner is (x0, z0): 1 for the cells carved,
    /// for y = 4 ..= `top`; x fastest, then z, then y.
    pub fn caves((x0, z0): (i32, i32), seed: u32, top: i32, mask: &mut [u8]) {
        assert!((0..128).contains(&top) && mask.len() == 16 * 16 * 128);
        let f = pick!(
            crate::Build::of_this_cpu(),
            kbx_caves_avx2,
            kbx_caves_sse41,
            kbx_caves_port
        );
        // SAFETY: `mask` has the 128 layers.
        unsafe { f(x0, z0, seed, top, mask.as_mut_ptr()) }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn noise_is_the_same_in_any_grid_and_on_any_cpu() {
            if !has!("avx2") {
                return;
            }
            let (x0, z0) = (-300, 77);
            for (div, octaves) in [(420.0, 4), (40.0, 2), (22.0, 4)] {
                let (mut a, mut b) = (vec![0f32; 48 * 20], vec![0f32; 48 * 20]);
                fbm((x0, z0), (48, 20), div, 9, octaves, &mut a);
                // SAFETY: as above; every CPU with AVX2 has SSE4.1.
                unsafe { kbx_fbm_sse41(x0, z0, 48, 20, div, 9, octaves as i32, b.as_mut_ptr()) };
                assert!(
                    a == b && a.iter().any(|v| v.abs() > 0.05) && a.iter().all(|v| v.abs() < 1.5)
                );
                for i in (0..48 * 20).step_by(37) {
                    let mut one = [0f32];
                    fbm(
                        (x0 + i as i32 % 48, z0 + i as i32 / 48),
                        (1, 1),
                        div,
                        9,
                        octaves,
                        &mut one,
                    );
                    assert_eq!(one[0].to_bits(), a[i].to_bits());
                }
            }
            let (mut a, mut b) = (vec![0u8; 32768], vec![0u8; 32768]);
            caves((160, -32), 5, 110, &mut a);
            unsafe { kbx_caves_sse41(160, -32, 5, 110, b.as_mut_ptr()) };
            assert!(a == b && (100..8000).contains(&a.iter().map(|&v| v as u32).sum::<u32>()));
        }

        /// The build for other CPUs (ARM64) gives the same bits.
        #[test]
        fn the_portable_noise_is_the_same() {
            for (div, octaves) in [(420.0, 4), (40.0, 2), (22.0, 4), (9.0, 1)] {
                let (mut a, mut b) = (vec![0f32; 48 * 20], vec![0f32; 48 * 20]);
                fbm((-300, 77), (48, 20), div, 9, octaves, &mut a);
                // SAFETY: `b` has every point.
                unsafe { kbx_fbm_port(-300, 77, 48, 20, div, 9, octaves as i32, b.as_mut_ptr()) };
                assert!(a.iter().zip(&b).all(|(p, q)| p.to_bits() == q.to_bits()));
            }
            for (x, z, seed, top) in [(160, -32, 5, 110), (-4096, 800, 77, 127), (0, 0, 1, 40)] {
                let (mut a, mut b) = (vec![0u8; 32768], vec![0u8; 32768]);
                caves((x, z), seed, top, &mut a);
                // SAFETY: `b` has the 128 layers.
                unsafe { kbx_caves_port(x, z, seed, top, b.as_mut_ptr()) };
                assert!(a == b);
            }
        }
    }
}

/// LOD downsampling of a 48 x 128 x 48 region into 24 x 64 x 24 cells
/// (ASM `asm/lod.S`, round 27): only those the mesher reads, the centre
/// column and a 1-cell border; the others are left as they were.
pub mod lod {
    /// Block ids the downsampling rules use (layout shared with `asm/lod.S`).
    #[repr(C)]
    pub struct LodIds {
        pub water: u8,
        pub flow_lo: u8,
        pub flow_hi: u8,
        pub glass: u8,
        pub clear_lo: u8,
        pub clear_hi: u8,
        pub leaves: u8,
        /// Leaves of other trees.
        pub leaf_lo: u8,
        pub leaf_hi: u8,
    }

    pub const REGION: usize = 48 * 48 * 128;
    pub const GRID: usize = 24 * 24 * 64;

    x86_only! {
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
    unsafe extern "C" {
        /// Other CPUs: `zig/lod.zig`, the runner-up of round 27.
        fn kbx_lod_port(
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
        build_with(cfg!(target_arch = "x86_64"), blocks, sky, blk, out, ids)
    }

    fn build_with(
        asm: bool,
        blocks: &[u8],
        sky: &[u8],
        blk: &[u8],
        out: [&mut [u8]; 4],
        ids: &LodIds,
    ) {
        assert!(blocks.len() == REGION && sky.len() == REGION && blk.len() == REGION);
        let [ob, oc, os, ol] = out;
        assert!(ob.len() == GRID && oc.len() == GRID && os.len() == GRID && ol.len() == GRID);
        let f = if asm { kbx_lod_build } else { kbx_lod_port };
        // SAFETY: sizes checked above; the assembly only on x86-64 (SSE4.1,
        // which the game asks for there).
        unsafe {
            f(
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

    #[cfg(all(test, target_arch = "x86_64"))]
    mod tests {
        use super::*;

        /// The build for other CPUs gives the cells the mesher reads as the
        /// assembly does.
        #[test]
        fn the_portable_lod_is_the_same() {
            let ids = LodIds {
                water: 9,
                flow_lo: 20,
                flow_hi: 27,
                glass: 18,
                clear_lo: 192,
                clear_hi: 207,
                leaves: 5,
                leaf_lo: 36,
                leaf_hi: 39,
            };
            let pool = [0u8, 0, 0, 1, 2, 3, 5, 9, 9, 18, 20, 24, 36, 39, 64, 195, 7];
            let mut r = kbx_math::Rng::new(5);
            for case in 0..4 {
                let mut pick = |n: usize| (r.unit() * n as f32) as usize % n;
                let blocks: Vec<u8> = (0..REGION)
                    .map(|i| {
                        if i / 2304 > 30 + case * 25 {
                            0
                        } else {
                            pool[pick(pool.len())]
                        }
                    })
                    .collect();
                let sky: Vec<u8> = (0..REGION).map(|_| pick(16) as u8).collect();
                let blk: Vec<u8> = (0..REGION).map(|_| pick(16) as u8).collect();
                let mut out: Vec<Vec<u8>> = (0..8).map(|_| vec![0u8; GRID]).collect();
                let (a, b) = out.split_at_mut(4);
                let [a0, a1, a2, a3] = a else { unreachable!() };
                let [b0, b1, b2, b3] = b else { unreachable!() };
                build_with(true, &blocks, &sky, &blk, [a0, a1, a2, a3], &ids);
                build_with(false, &blocks, &sky, &blk, [b0, b1, b2, b3], &ids);
                for k in 0..4 {
                    for y in 0..64 {
                        for z in 7..17 {
                            for x in 7..17 {
                                let i = (y * 24 + z) * 24 + x;
                                assert_eq!(
                                    out[k][i],
                                    out[k + 4][i],
                                    "case {case}, grid {k}, {x} {y} {z}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Light of a region of 3 x 3 columns (Fortran `fortran/flood.F90`, between
/// two steps in C, `c/bits.c`; round 23).
pub mod light {
    pub const RW: usize = 48;
    pub const H: usize = 128;
    pub const RVOL: usize = RW * RW * H;
    const LAYER: usize = RW * RW;
    /// The rows (z) `compute` lights, every x and y: the centre column, its
    /// border and the LOD window. The flood only works out the cells that can
    /// reach them (round 30), so the other rows of the output are left as
    /// they were. Fixed in `fortran/flood.F90` and `c/bits.c`.
    pub const ROWS: std::ops::Range<usize> = 14..34;

    // Planes: a word per row of cells along x, with a margin of one row.
    const STRIDE: usize = RW + 2;
    const PLANE: usize = STRIDE * (H + 2);

    // The three builds of each step (see `Build`).
    macro_rules! three {
        ($($f:ident $g:ident $p:ident ($($a:ident: $t:ty),*) $(-> $r:ty)?;)*) => {
            x86_only! { $(fn $f($($a: $t),*) $(-> $r)?; fn $g($($a: $t),*) $(-> $r)?;)* }
            unsafe extern "C" { $(fn $p($($a: $t),*) $(-> $r)?;)* }
        };
    }
    three! {
        kbx_bits_rows_avx2 kbx_bits_rows_sse41 kbx_bits_rows_port (blocks: *const u8, layers: i32, sets: *const u8, out: *mut u64) -> i32;
        kbx_bits_bytes_avx2 kbx_bits_bytes_sse41 kbx_bits_bytes_port (planes: *const u64, layers: i32, out: *mut u8);
        kbx_flood_avx2 kbx_flood_sse41 kbx_flood_port (absorbs: *const u64, top: i32, sun: i32, lamps: *const u32, n: i32, level: *mut u64, work: *mut u64);
    }

    /// Kinds of blocks light gets into, and how much of it they absorb.
    pub const AIR: usize = 0;
    pub const LEAVES: usize = 1;
    pub const WATER: usize = 2;
    pub const CLEAR: usize = 3;
    pub const ABSORBS: [u8; 4] = [0, 1, 2, 0];
    /// All the others.
    pub const OPAQUE: usize = 4;

    /// The blocks, as the kernels look them up: the sets that absorb 0 (air
    /// and clear), 1 and 2, the clear ones, and those that shine.
    pub struct Blocks {
        sets: [[[u8; 32]; 2]; 5],
        emission: [u8; 256],
    }

    impl Blocks {
        pub const fn new(kind: &[usize; 256], emission: &[u8; 256]) -> Blocks {
            let mut sets = [[[0u8; 32]; 2]; 5];
            let mut b = 0;
            while b < 256 {
                let member = [
                    kind[b] == AIR || kind[b] == CLEAR,
                    kind[b] == LEAVES,
                    kind[b] == WATER,
                    kind[b] == CLEAR,
                    emission[b] > 0,
                ];
                let mut s = 0;
                while s < 5 {
                    if member[s] {
                        sets[s][b >> 7][b & 15] |= 1 << (b >> 4 & 7);
                        sets[s][b >> 7][(b & 15) + 16] |= 1 << (b >> 4 & 7);
                    }
                    s += 1;
                }
                b += 1;
            }
            Blocks {
                sets,
                emission: *emission,
            }
        }
    }

    /// Scratch memory of `compute`, to be kept.
    pub struct Scratch {
        /// Planes: the first four of `Blocks::sets`, for the first `layers`
        /// layers. Over them there is only air.
        open: Box<[u64]>,
        layers: usize,
        level: Box<[u64]>,
        work: Box<[u64]>,
        lamps: Vec<u32>,
    }

    impl Default for Scratch {
        fn default() -> Scratch {
            let planes = |n| vec![0; n * PLANE].into_boxed_slice();
            Scratch {
                open: planes(4),
                layers: 0,
                level: planes(4),
                work: planes(7),
                lamps: Vec::new(),
            }
        }
    }

    impl Scratch {
        /// After `compute`: the cells of row (y, z) that are of each kind (by
        /// `AIR`, `LEAVES`...), x = 0 in the lowest bit.
        #[inline]
        pub fn row(&self, y: i32, z: usize) -> [u64; 4] {
            if y < 0 {
                return [0; 4];
            }
            if y as usize >= self.layers {
                return [(1 << RW) - 1, 0, 0, 0];
            }
            let i = (y as usize + 1) * STRIDE + z + 1;
            let [air, leaves, water, clear]: [u64; 4] =
                std::array::from_fn(|k| self.open[k * PLANE + i]);
            [air & !clear, leaves, water, clear]
        }
    }

    /// Sky and lamp light (0..=15) of the cells of rows `ROWS`; x fastest,
    /// then z, then y.
    pub fn compute(blocks: &[u8], sky: &mut [u8], blk: &mut [u8], of: &Blocks, s: &mut Scratch) {
        compute_with(crate::Build::of_this_cpu(), blocks, sky, blk, of, s);
    }

    fn compute_with(
        build: crate::Build,
        blocks: &[u8],
        sky: &mut [u8],
        blk: &mut [u8],
        of: &Blocks,
        s: &mut Scratch,
    ) {
        assert!(blocks.len() == RVOL && sky.len() == RVOL && blk.len() == RVOL);
        assert!(
            build != crate::Build::Avx2 || has!("avx2"),
            "this CPU has no AVX2"
        );
        // One layer of sky over the highest block: all is lit from there on.
        let layers = blocks
            .chunks_exact(LAYER)
            .rposition(|l| l.iter().fold(0, |a, b| a | b) != 0)
            .map_or(0, |y| y + 1);
        let sunny = (layers + 1).min(H);
        s.layers = sunny;
        // SAFETY: `open`, `level` and `work` have the planes the kernels
        // use, `layers` is at most `H`, and the CPU has the instructions.
        unsafe {
            let rows = pick!(
                build,
                kbx_bits_rows_avx2,
                kbx_bits_rows_sse41,
                kbx_bits_rows_port
            );
            let shines = rows(
                blocks.as_ptr(),
                sunny as i32,
                of.sets.as_ptr().cast(),
                s.open.as_mut_ptr(),
            ) != 0;
            let light = |layers: usize, sun: bool, s: &mut Scratch, out: &mut [u8]| {
                let flood = pick!(build, kbx_flood_avx2, kbx_flood_sse41, kbx_flood_port);
                let bytes = pick!(
                    build,
                    kbx_bits_bytes_avx2,
                    kbx_bits_bytes_sse41,
                    kbx_bits_bytes_port
                );
                let n = if sun { 0 } else { s.lamps.len() };
                flood(
                    s.open.as_ptr(),
                    layers as i32 - 1,
                    sun as i32,
                    s.lamps.as_ptr(),
                    n as i32,
                    s.level.as_mut_ptr(),
                    s.work.as_mut_ptr(),
                );
                bytes(s.level.as_ptr(), layers as i32, out.as_mut_ptr());
                out[layers * LAYER..].fill(if sun { 15 } else { 0 });
            };
            light(sunny, true, s, sky);
            if !shines {
                return blk.fill(0);
            }
            // Lamps are few. Their light climbs up to 14 cells, through air.
            s.lamps.clear();
            let found = blocks[..layers * LAYER]
                .iter()
                .enumerate()
                .filter(|(_, b)| of.emission[**b as usize] > 0);
            s.lamps
                .extend(found.map(|(i, &b)| i as u32 | (of.emission[b as usize] as u32) << 24));
            let high = (layers + 14).min(H);
            for y in sunny..high {
                for (k, plane) in s.open.chunks_exact_mut(PLANE).enumerate() {
                    plane[(y + 1) * STRIDE + 1..][..RW].fill(if k == 0 {
                        (1 << RW) - 1
                    } else {
                        0
                    });
                }
            }
            light(high, false, s, blk);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The definition, with a queue: light spreads from cell to cell.
        fn spread(blocks: &[u8], opacity: &[u8; 256], light: &mut [u8], mut queue: Vec<usize>) {
            while let Some(i) = queue.pop() {
                let (x, z, y) = (i % RW, i / RW % RW, i / LAYER);
                let next = [
                    (x > 0, i.wrapping_sub(1)),
                    (x + 1 < RW, i + 1),
                    (z > 0, i.wrapping_sub(RW)),
                    (z + 1 < RW, i + RW),
                    (y > 0, i.wrapping_sub(LAYER)),
                    (y + 1 < H, i + LAYER),
                ];
                for (_, n) in next.into_iter().filter(|n| n.0) {
                    let l = (light[i]).saturating_sub(1 + opacity[blocks[n] as usize]);
                    if l > light[n] {
                        light[n] = l;
                        queue.push(n);
                    }
                }
            }
        }

        #[test]
        fn light_is_that_of_a_flood() {
            // Blocks: of every kind, and two lamps.
            let (mut kind, mut emission) = ([OPAQUE; 256], [0u8; 256]);
            for (b, k) in [
                (0, AIR),
                (200, CLEAR),
                (7, LEAVES),
                (16, WATER),
                (130, WATER),
            ] {
                kind[b] = k;
            }
            (emission[14], emission[255]) = (15, 6);
            let of = Blocks::new(&kind, &emission);
            let opacity: [u8; 256] = kind.map(|k| ABSORBS.get(k).copied().unwrap_or(15));
            let ids = [0u8, 0, 0, 0, 200, 7, 16, 130, 1, 99, 14, 255];
            let mut r = kbx_math::Rng::new(1);
            let mut rnd = |n: usize| r.below(n as u32) as usize;
            let (mut sky, mut blk, mut s) = (vec![7u8; RVOL], vec![7u8; RVOL], Scratch::default());
            for case in 0..10 {
                // Empty, full to the top, and in between; with more or fewer walls.
                let height = [0, 128, 127, 50, 1, 120, 64, 30, 128, 90][case];
                let kinds = if case % 3 == 0 { 10 } else { 12 };
                let blocks: Vec<u8> = (0..RVOL)
                    .map(|i| {
                        if i / LAYER >= height {
                            0
                        } else if rnd(100) < 30 + case * 5 {
                            ids[8 + rnd(2)]
                        } else if rnd(40) == 0 {
                            ids[rnd(kinds)]
                        } else {
                            ids[rnd(8)]
                        }
                    })
                    .collect();
                let (mut want_sky, mut want_blk) = (vec![0u8; RVOL], vec![0u8; RVOL]);
                for c in 0..LAYER {
                    let mut l = 15u8;
                    for y in (0..H).rev() {
                        l = l.saturating_sub(opacity[blocks[y * LAYER + c] as usize]);
                        want_sky[y * LAYER + c] = l;
                    }
                }
                let all: Vec<usize> = (0..RVOL).collect();
                spread(&blocks, &opacity, &mut want_sky, all.clone());
                (0..RVOL).for_each(|i| want_blk[i] = emission[blocks[i] as usize]);
                spread(&blocks, &opacity, &mut want_blk, all);
                use crate::Build::*;
                for build in [Port, Sse41, Avx2] {
                    let here = match build {
                        Port => true,
                        Sse41 => has!("sse4.1"),
                        Avx2 => has!("avx2"),
                    };
                    if !here {
                        continue;
                    }
                    compute_with(build, &blocks, &mut sky, &mut blk, &of, &mut s);
                    let wrong = |a: &[u8], b: &[u8]| {
                        (a.iter().zip(b).enumerate())
                            .position(|(i, (x, y))| ROWS.contains(&(i / RW % RW)) && x != y)
                    };
                    assert_eq!(
                        (wrong(&sky, &want_sky), wrong(&blk, &want_blk)),
                        (None, None),
                        "case {case}, {build:?}"
                    );
                }
            }
        }
    }
}

/// Colour grading of one row (C, round 5 winner).
pub mod post {
    unsafe extern "C" {
        fn kbx_c_grade_row(row: *mut u32, n: usize, lut: *const u32, vig_x: *const u16, vy: u32);
        #[allow(clippy::too_many_arguments)]
        fn kbx_c_clouds_row(
            row: *mut u32,
            depth: *const f32,
            n: usize,
            cov: *const u8,
            size: usize,
            u: i32,
            w: i32,
            du: i32,
            dw: i32,
            k: u32,
            color: u32,
        );
    }

    /// Clouds over the sky pixels (depth 0) of one row. `(u, w)` are the
    /// 16.16 fixed-point texel coordinates of the first pixel and `(du, dw)`
    /// the step per pixel; `k` the row strength (0..=256); `cov` the `size *
    /// size` coverage map, `size` a power of two.
    #[allow(clippy::too_many_arguments)]
    pub fn clouds_row(
        row: &mut [u32],
        depth: &[f32],
        cov: &[u8],
        size: usize,
        (u, w): (i32, i32),
        (du, dw): (i32, i32),
        k: u32,
        color: u32,
    ) {
        assert!(size.is_power_of_two() && cov.len() >= size * size);
        let n = row.len().min(depth.len());
        // SAFETY: lengths checked; every coverage index is masked into the map.
        unsafe {
            kbx_c_clouds_row(
                row.as_mut_ptr(),
                depth.as_ptr(),
                n,
                cov.as_ptr(),
                size,
                u,
                w,
                du,
                dw,
                k,
                color,
            )
        }
    }

    /// Tone curve (three pre-shifted channel tables) and vignette over one
    /// row: per channel `(lut[c] * v) >> 8` with `v = vig_x[x] * vy >> 8`.
    pub fn grade_row(row: &mut [u32], lut: &[[u32; 256]; 3], vig_x: &[u16], vy: u32) {
        let n = row.len().min(vig_x.len());
        // SAFETY: `row` and `vig_x` hold `n` elements, `lut` 768 contiguous u32.
        unsafe { kbx_c_grade_row(row.as_mut_ptr(), n, lut.as_ptr().cast(), vig_x.as_ptr(), vy) }
    }

    #[cfg(test)]
    mod tests {
        /// The clouds, pixel by pixel as their formula says: bilinear
        /// coverage in 8-bit steps, blended over the sky pixels only.
        #[test]
        fn clouds_follow_their_formula() {
            let size = 64usize;
            let cov: Vec<u8> = (0..size * size)
                .map(|i| ((i * 2_654_435_761) >> 24) as u8 & if i % 3 == 0 { 0 } else { 255 })
                .collect();
            let depth: Vec<f32> = (0..500)
                .map(|i| if i % 7 < 4 { 0.0 } else { 1.0 })
                .collect();
            for (u, w, du, dw) in [
                (0, 0, 23_000, -9_000),
                (-3 << 20, 5 << 18, -70_001, 40_000),
                (i32::MAX - 1_000_000, 0, 1_000_003, 3),
            ] {
                let mut row: Vec<u32> = (0..500u32)
                    .map(|i| i.wrapping_mul(0x9E37_79B9) & 0xFF_FFFF)
                    .collect();
                let before = row.clone();
                super::clouds_row(
                    &mut row,
                    &depth,
                    &cov,
                    size,
                    (u, w),
                    (du, dw),
                    200,
                    0xF4E8FF,
                );
                let (mut u, mut w) = (u, w);
                for i in 0..500 {
                    let at = |a: i32, b: i32| {
                        cov[((b as usize) & (size - 1)) * size + ((a as usize) & (size - 1))] as u32
                    };
                    let (iu, iw) = (u >> 16, w >> 16);
                    let (tu, tw) = ((u >> 8 & 255) as u32, (w >> 8 & 255) as u32);
                    let top = at(iu, iw) * (256 - tu) + at(iu + 1, iw) * tu;
                    let bot = at(iu, iw + 1) * (256 - tu) + at(iu + 1, iw + 1) * tu;
                    let a = (((top * (256 - tw) + bot * tw) >> 16) * 200) >> 8;
                    let mix =
                        |s: u32, to: u32| (((before[i] >> s & 255) * (256 - a) + to * a) >> 8) << s;
                    let want = if depth[i] == 0.0 {
                        mix(16, 0xF4) | mix(8, 0xE8) | mix(0, 0xFF)
                    } else {
                        before[i]
                    };
                    assert_eq!(row[i], want, "pixel {i}");
                    (u, w) = (u.wrapping_add(du), w.wrapping_add(dw));
                }
            }
        }
    }
}

/// CRC-32 by carry-less multiplication folding (x86-64 assembly, round 5
/// winner: x50 over the byte-table Rust version, x11.6 over C slicing-by-8).
pub mod crc {
    x86_only! {
        fn kbx_asm_crc32_fold(state: u32, p: *const u8, n: usize) -> u32;
    }

    /// Whether this CPU can run it (PCLMULQDQ + AVX; every x86-64 CPU
    /// since about 2011). Detected once, then cached.
    pub fn available() -> bool {
        use std::sync::OnceLock;
        static OK: OnceLock<bool> = OnceLock::new();
        *OK.get_or_init(|| has!("pclmulqdq") && has!("avx"))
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

/// Smooth per-vertex light + ambient occlusion of one mesher face (Fortran,
/// round 26 winner, tied with Rust; with its formula x5 over the Zig of
/// round 7).
pub mod vlight {
    /// Read-only view of a full-resolution 48 x 128 x 48 region, plus the
    /// mesher's tables.
    #[repr(C)]
    pub struct VlCtx {
        pub blocks: *const u8,
        pub sky: *const u8,
        pub blk: *const u8,
        /// 256 entries: 1 if the block darkens corners, else 0.
        pub occludes: *const u8,
        /// 244 entries: brightness of n * 61 + light summed over the front
        /// cell and the n others that count (0..=3); n is also the AO level.
        pub table: *const u8,
    }

    unsafe extern "C" {
        fn kbx_vertex_light(
            g: *const VlCtx,
            fx: i32,
            fy: i32,
            fz: i32,
            ua: u32,
            va: u32,
            out: *mut [u8; 8],
        );
    }

    /// (sky, block) brightness 0..=255 at the 4 corners of the face whose
    /// front cell is `f`, corners ordered (0,0) (1,0) (1,1) (0,1) in (ua, va).
    ///
    /// # Safety
    /// `g` must point at valid arrays of a 48 x 128 x 48 region and its
    /// tables, and `f` +- 1 must lie inside it horizontally.
    pub unsafe fn vertex_light(g: &VlCtx, f: [i32; 3], ua: usize, va: usize) -> ([u8; 4], [u8; 4]) {
        let mut out = [0u8; 8];
        unsafe { kbx_vertex_light(g, f[0], f[1], f[2], ua as u32, va as u32, &mut out) };
        (
            [out[0], out[1], out[2], out[3]],
            [out[4], out[5], out[6], out[7]],
        )
    }
}

/// Nearest-neighbour scaling of pixel rows (x86-64 assembly, round 8 winner:
/// x1.17 over C and Rust intrinsics, x4.6 over scalar Rust).
pub mod blit {
    x86_only! {
        fn kbx_asm_scale_row(dst: *mut u32, n: usize, src: *const u32, src_w: usize, step: u32);
        fn kbx_asm_pack_row(dst: *mut u8, src: *const u32, n: usize, p: *const Pack);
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
        if dst.len() >= src.len() && has!("avx2") {
            // SAFETY: AVX2 is present; every index is below `src.len()`
            // and the kernel checks that its 8-pixel loads fit in `src`.
            unsafe { kbx_asm_scale_row(dst.as_mut_ptr(), dst.len(), src.as_ptr(), src.len(), step) }
        } else {
            scale_row_scalar(dst, src, step);
        }
    }

    /// How a screen stores its pixels (layout shared with `asm/pack.S`).
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Pack {
        /// Each channel goes right, then left, then under its mask.
        pub right: [u32; 3],
        pub left: [u32; 3],
        pub mask: [u32; 3],
        /// Added to every 8 pixels (saturating, by channel).
        pub dither: [u32; 8],
        /// Of a pixel, 1 to 4, lowest first.
        pub bytes: u32,
    }

    /// A row of 0x00RRGGBB pixels as `p` says.
    pub fn pack_row(dst: &mut [u8], src: &[u32], p: &Pack) {
        assert!((1..=4).contains(&p.bytes) && dst.len() >= src.len() * p.bytes as usize);
        assert!(p.right.iter().chain(&p.left).all(|&s| s < 32));
        if has!("avx2") {
            // SAFETY: AVX2 is present and the lengths are checked.
            unsafe { kbx_asm_pack_row(dst.as_mut_ptr(), src.as_ptr(), src.len(), p) }
        } else {
            pack_row_scalar(dst, src, p);
        }
    }

    fn pack_row_scalar(dst: &mut [u8], src: &[u32], p: &Pack) {
        for (i, (d, &s)) in dst.chunks_exact_mut(p.bytes as usize).zip(src).enumerate() {
            let (a, b) = (s.to_le_bytes(), p.dither[i % 8].to_le_bytes());
            let v = u32::from_le_bytes(std::array::from_fn(|k| a[k].saturating_add(b[k])));
            let out = (0..3).fold(0, |o, c| o | v >> p.right[c] << p.left[c] & p.mask[c]);
            d.copy_from_slice(&out.to_le_bytes()[..p.bytes as usize]);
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
        fn assembly_packing_matches_scalar() {
            let src: Vec<u32> = (0..300u32)
                .map(|i| i.wrapping_mul(2_654_435_761) & 0xFF_FFFF)
                .collect();
            let dither = |k: u32| std::array::from_fn(|i| (i as u32 * 5 % 8) * k);
            let formats = [
                Pack {
                    right: [8, 5, 3],
                    left: [0; 3],
                    mask: [0xF800, 0x7E0, 0x1F],
                    dither: dither(0x01_0001),
                    bytes: 2,
                },
                Pack {
                    right: [16, 8, 0],
                    left: [22, 12, 2],
                    mask: [0x3FC0_0000, 0xF_F000, 0x3FC],
                    dither: [0; 8],
                    bytes: 4,
                },
                Pack {
                    right: [0; 3],
                    left: [0; 3],
                    mask: [0xFF_0000, 0xFF00, 0xFF],
                    dither: [0; 8],
                    bytes: 3,
                },
                Pack {
                    right: [16, 11, 6],
                    left: [0; 3],
                    mask: [0xE0, 0x1C, 3],
                    dither: dither(0x03_0303),
                    bytes: 1,
                },
            ];
            for p in &formats {
                for n in [0, 1, 7, 8, 9, 15, 16, 17, 33, 300] {
                    let (mut a, mut b) = (
                        vec![7u8; n * p.bytes as usize + 5],
                        vec![7u8; n * p.bytes as usize + 5],
                    );
                    pack_row(&mut a, &src[..n], p);
                    pack_row_scalar(&mut b, &src[..n], p);
                    assert!(a == b, "{n} pixels of {} bytes", p.bytes);
                }
            }
        }

        #[test]
        fn assembly_scaling_matches_scalar() {
            let src: Vec<u32> = (0..1300u32)
                .map(|i| i.wrapping_mul(2_654_435_761))
                .collect();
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
        /// Nothing below this height is drawn (the mirror image of water).
        pub clip: f32,
        /// By block id: 1 water, 2 shines (its triangles get `GLOW`).
        pub kind: &'static [u8; 256],
        pub face_shade: [u16; 6],
    }

    /// The `shade` of a triangle that shines: its texture, unlit.
    pub const GLOW: u16 = 0xFFFF;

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
        fn kbx_geom(
            c: *const GeomCtx,
            q: *const [u8; 16],
            n: usize,
            o: *mut Tri,
            on: *mut usize,
            w: *mut Tri,
            wn: *mut usize,
        ) -> usize;
    }

    /// Appends the triangles of `quads` (16-byte `kbx_voxel::Quad`s) in
    /// order, water to its own list. Returns how many quads were processed:
    /// fewer than all means the next one crosses the near plane, and the
    /// caller must clip it and continue after it.
    ///
    /// # Safety
    /// Every quad's face (byte 5) must be in 0..=5.
    pub unsafe fn setup(
        c: &GeomCtx,
        quads: &[[u8; 16]],
        out: &mut Vec<Tri>,
        water: &mut Vec<Tri>,
    ) -> usize {
        debug_assert!(quads.iter().all(|q| q[5] < 6));
        out.reserve(quads.len() * 2);
        water.reserve(quads.len() * 2);
        let (mut no, mut nw) = (out.len(), water.len());
        // SAFETY: a quad makes at most two triangles and both vectors have
        // room for them; the kernel initialises every triangle it counts.
        unsafe {
            let done = kbx_geom(
                c,
                quads.as_ptr(),
                quads.len(),
                out.as_mut_ptr(),
                &mut no,
                water.as_mut_ptr(),
                &mut nw,
            );
            out.set_len(no);
            water.set_len(nw);
            done
        }
    }
}

/// Which sections can be seen: a breadth-first walk through open space
/// (x86-64 assembly, round 12 winner: x1.17 over the best Rust).
pub mod walk {
    /// Marks the node the walk starts from: entered through no face.
    pub const START: u8 = 7;

    /// A section reached by the walk.
    #[repr(C, align(8))]
    #[derive(Clone, Copy, Default, Debug, PartialEq)]
    pub struct Node {
        /// `(z * side + x) * 16 + y + 1`.
        pub at: u32,
        pub x: u8,
        pub z: u8,
        /// Face it was entered through (+X, -X, +Y, -Y, +Z, -Z), or `START`.
        pub entered: u8,
        /// Bit per direction moved in so far.
        pub dirs: u8,
    }

    /// The grid: `side * side` columns of 8 sections. Its outer ring of
    /// columns must be marked in `visited`.
    pub struct Grid {
        pub side: usize,
        /// Signed distance to the five frustum planes, split by axis (lanes
        /// 5-7 stay 0): a section is out if `px[x] + py[y + 1] + pz[z]` is
        /// negative for any.
        pub px: Vec<[f32; 8]>,
        pub py: [[f32; 8]; 16],
        pub pz: Vec<[f32; 8]>,
        /// Per section: bit `a * 6 + b` if open space joins faces a and b.
        pub conn: Vec<u64>,
        /// Per column: bit per section worth returning.
        pub filled: Vec<u8>,
        /// Per cell (16 per column, sections at 1..=8): not to be entered.
        pub visited: Vec<u8>,
    }

    #[repr(C)]
    struct Raw {
        px: *const [f32; 8],
        py: *const [f32; 8],
        pz: *const [f32; 8],
        conn: *const u64,
        filled: *const u8,
        visited: *mut u8,
        queue: *mut Node,
        out: *mut Node,
        side: u32,
        count: u32,
    }

    x86_only! {
        fn kbx_asm_walk(w: *const Raw) -> usize;
    }

    /// Walks from `seeds` (already marked in `visited`) and returns the
    /// filled sections reached, in the order they were.
    pub fn walk(g: &mut Grid, seeds: &[Node]) -> Vec<Node> {
        let simd = has!("avx") && has!("bmi1") && has!("bmi2");
        walk_with(g, seeds, simd)
    }

    fn walk_with(g: &mut Grid, seeds: &[Node], simd: bool) -> Vec<Node> {
        let (s, cols) = (g.side, g.side * g.side);
        assert!((3..=256).contains(&s) && g.px.len() == s && g.pz.len() == s);
        assert!(g.conn.len() == cols * 8 && g.filled.len() == cols && g.visited.len() == cols * 16);
        // The walk cannot leave the grid: its border is closed on every side.
        for c in 0..cols {
            let (x, z) = (c % s, c / s);
            let v = &mut g.visited[c * 16..][..16];
            if x == 0 || z == 0 || x == s - 1 || z == s - 1 {
                v.fill(1);
            }
            (v[0], v[9]) = (1, 1);
        }
        for n in seeds {
            let (x, z, y) = (n.x as usize, n.z as usize, n.at as usize & 15);
            assert!((1..s - 1).contains(&x) && (1..s - 1).contains(&z) && (1..=8).contains(&y));
            assert!(n.at as usize >> 4 == z * s + x && n.entered < 8 && n.entered != 6);
        }
        // Each section enters the queue once, plus one slot of scratch.
        let room = seeds.len() + cols * 8 + 1;
        let (mut queue, mut out) = (Vec::with_capacity(room), Vec::with_capacity(room));
        queue.extend_from_slice(seeds);
        if !simd {
            walk_scalar(g, &mut queue, &mut out);
            return out;
        }
        let raw = Raw {
            px: g.px.as_ptr(),
            py: g.py.as_ptr(),
            pz: g.pz.as_ptr(),
            conn: g.conn.as_ptr(),
            filled: g.filled.as_ptr(),
            visited: g.visited.as_mut_ptr(),
            queue: queue.as_mut_ptr(),
            out: out.as_mut_ptr(),
            side: s as u32,
            count: seeds.len() as u32,
        };
        // SAFETY: the sizes were checked above, the closed border keeps every
        // index inside the arrays, and the queue and `out` have room for all.
        unsafe {
            let n = kbx_asm_walk(&raw);
            out.set_len(n);
        }
        out
    }

    /// The same walk for CPUs without AVX or BMI.
    fn walk_scalar(g: &mut Grid, queue: &mut Vec<Node>, out: &mut Vec<Node>) {
        let s = g.side as i32;
        let mut head = 0;
        while let Some(&n) = queue.get(head) {
            head += 1;
            let (col, y) = (n.at as usize >> 4, (n.at as usize & 15) - 1);
            if g.filled[col] >> y & 1 != 0 {
                out.push(n);
            }
            for (f, (dx, dy, dz)) in [
                (1, 0, 0),
                (-1, 0, 0),
                (0, 1, 0),
                (0, -1, 0),
                (0, 0, 1),
                (0, 0, -1),
            ]
            .into_iter()
            .enumerate()
            {
                let back = n.dirs >> (f ^ 1) & 1 != 0;
                let joined = n.entered == START
                    || g.conn[col * 8 + y] >> (n.entered as usize * 6 + f) & 1 != 0;
                if back || !joined {
                    continue;
                }
                let at = (n.at as i32 + ((dz * s + dx) * 16 + dy)) as u32;
                if std::mem::replace(&mut g.visited[at as usize], 1) != 0 {
                    continue;
                }
                let (x, z) = ((n.x as i32 + dx) as u8, (n.z as i32 + dz) as u8);
                let (a, b, c) = (
                    &g.px[x as usize],
                    &g.py[at as usize & 15],
                    &g.pz[z as usize],
                );
                if (0..5).all(|p| a[p] + b[p] + c[p] >= 0.0) {
                    queue.push(Node {
                        at,
                        x,
                        z,
                        entered: f as u8 ^ 1,
                        dirs: n.dirs | 1 << f,
                    });
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn assembly_walk_matches_scalar() {
            let mut r = kbx_math::Rng::new(0x9ABC_DEF1);
            let mut rand = move || (r.next() as u64) << 32 | r.next() as u64;
            let mut reached = 0;
            for side in [3usize, 4, 19, 67] {
                for k in 0..30 {
                    let mut lanes = |scale: f32| -> [f32; 8] {
                        std::array::from_fn(|p| {
                            if p < 5 {
                                (rand() % 1000) as f32 * scale - 60.0
                            } else {
                                0.0
                            }
                        })
                    };
                    let mut g = Grid {
                        side,
                        px: (0..side).map(|_| lanes(0.5)).collect(),
                        py: std::array::from_fn(|_| lanes(0.5)),
                        pz: (0..side).map(|_| lanes(0.5)).collect(),
                        conn: Vec::new(),
                        filled: Vec::new(),
                        visited: Vec::new(),
                    };
                    g.conn = (0..side * side * 8).map(|_| rand() | rand()).collect();
                    g.filled = (0..side * side).map(|_| rand() as u8).collect();
                    g.visited = (0..side * side * 16)
                        .map(|_| (rand() % 9 == 0) as u8)
                        .collect();
                    let c = side / 2;
                    let seeds: Vec<Node> = (1..=1 + k % 3)
                        .map(|y| Node {
                            at: ((c * side + c) * 16 + y) as u32,
                            x: c as u8,
                            z: c as u8,
                            entered: [START, 2, 5][k % 3],
                            dirs: 0,
                        })
                        .collect();
                    seeds.iter().for_each(|n| g.visited[n.at as usize] = 1);
                    let before = g.visited.clone();
                    let a = walk(&mut g, &seeds);
                    let after = std::mem::replace(&mut g.visited, before);
                    let b = walk_with(&mut g, &seeds, false);
                    assert!(a == b && after == g.visited, "side {side}, case {k}");
                    reached += a.len();
                }
            }
            assert!(reached > 1000, "not exercised: {reached}");
        }
    }
}

/// Vivid mode (C, AVX2): deferred lighting, water and glow. C won
/// language-competition round 15; the shadow map (round 14) is Rust's.
pub mod vivid {
    /// A light that moves: position relative to the camera.
    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    pub struct Light {
        pub pos: [f32; 3],
        pub radius: f32,
        pub color: [f32; 3],
        /// Corner of its cube of cells, and where its light arrives there
        /// (see `lightvol`), or null: everywhere.
        pub corner: [f32; 3],
        /// Columns of the image it may reach.
        pub x: [f32; 2],
        pub cells: *const u16,
    }

    /// The world seen from under the water, for what it mirrors.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Mirror {
        /// Camera of the mirror image.
        pub r: [f32; 3],
        pub u: [f32; 3],
        pub f: [f32; 3],
        pub fpx: f32,
        pub cx: f32,
        pub cy: f32,
        /// Height of the water, relative to the real camera.
        pub plane: f32,
        pub width: i32,
        pub height: i32,
        pub color: *const u32,
    }

    /// The frame, as the lighting kernels read it (see `c/vivid.c`).
    #[repr(C)]
    #[derive(Clone)]
    pub struct Frame {
        pub r: [f32; 3],
        pub u: [f32; 3],
        pub f: [f32; 3],
        pub fpx: f32,
        pub cx: f32,
        pub cy: f32,
        pub fog_start: f32,
        pub fog_scale: f32,
        pub sun_dir: [f32; 3],
        pub sun: [f32; 3],
        pub sky: [f32; 3],
        pub ground: [f32; 3],
        pub lamp: [f32; 3],
        pub horizon: [f32; 3],
        pub zenith: [f32; 3],
        pub glow: [f32; 3],
        pub exposure: f32,
        pub su: [f32; 4],
        pub sv: [f32; 4],
        pub sh: [f32; 4],
        /// `shadow_n * shadow_n` heights, or null.
        pub shadow: *const f32,
        pub shadow_n: i32,
        pub lights_n: u32,
        pub lights: *const Light,
        /// 256 entries each, by face tag; `normals` has 3 per tag.
        pub lambert: *const f32,
        pub bias: *const f32,
        pub up: *const f32,
        pub normals: *const f32,
        pub pos: [f32; 3],
        pub time: f32,
        pub width: u32,
        pub height: u32,
        /// First row with terrain, per 8 columns (water only).
        pub top: *const f32,
        /// Null if there is none (water only).
        pub mirror: *const Mirror,
    }
    // SAFETY: the kernels only read through these pointers.
    unsafe impl Send for Light {}
    unsafe impl Sync for Light {}
    unsafe impl Sync for Frame {}

    x86_only! {
        fn kbx_vivid_row(
            c: *const Frame,
            color: *mut u32,
            mat: *const u32,
            depth: *const f32,
            y: u32,
            bloom: *mut f32,
            solids: *mut u8,
        );
        #[allow(clippy::too_many_arguments)]
        fn kbx_vivid_water_row(
            c: *const Frame,
            color: *mut u32,
            depth: *const f32,
            water: *const f32,
            wmat: *const u32,
            all: *const u32,
            all_depth: *const f32,
            all_water: *const f32,
            stride: u32,
            y: u32,
            bloom: *mut f32,
        ) -> i32;
        fn kbx_vivid_glow_row(color: *mut u32, w: usize, glow: *const f32);
        #[allow(clippy::too_many_arguments)]
        fn kbx_vivid_shafts_row(
            open: *const f32,
            out: *mut f32,
            w: i32,
            h: i32,
            y: i32,
            sx: f32,
            sy: f32,
            strength: f32,
            glow: *const f32,
        );
    }

    /// Lights row `y` in place; bright light is added to `bloom` (3 per 8
    /// pixels), and `solids` is set where there is terrain (1 per 8).
    ///
    /// # Safety
    /// AVX2; `c` with valid tables; row lengths a multiple of 8, at least
    /// `c.width`.
    pub unsafe fn row(
        c: &Frame,
        color: &mut [u32],
        mat: &[u32],
        depth: &[f32],
        y: u32,
        bloom: &mut [f32],
        solids: &mut [u8],
    ) {
        let w = c.width as usize;
        assert!(solids.len() >= w / 8);
        assert!(
            w % 8 == 0
                && color.len() >= w
                && mat.len() >= w
                && depth.len() >= w
                && bloom.len() >= w / 8 * 3
        );
        unsafe {
            kbx_vivid_row(
                c,
                color.as_mut_ptr(),
                mat.as_ptr(),
                depth.as_ptr(),
                y,
                bloom.as_mut_ptr(),
                solids.as_mut_ptr(),
            )
        }
    }

    /// The whole image a water row may mirror.
    #[derive(Clone, Copy)]
    pub struct Image {
        pub color: *const u32,
        pub depth: *const f32,
        pub water: *const f32,
        pub stride: u32,
    }

    /// Draws the water of row `y` over the lit image. Returns how many
    /// groups of 8 pixels have the surface of some water.
    ///
    /// # Safety
    /// As `row`; `all` must hold `c.height` rows of `stride` pixels, and no
    /// one may be writing its pixels without water.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn water_row(
        c: &Frame,
        color: *mut u32,
        depth: &[f32],
        water: &[f32],
        wmat: &[u32],
        all: Image,
        y: u32,
        bloom: &mut [f32],
    ) -> i32 {
        let w = c.width as usize;
        assert!(
            w % 8 == 0
                && depth.len() >= w
                && water.len() >= w
                && wmat.len() >= w
                && bloom.len() >= w / 8 * 3
        );
        unsafe {
            kbx_vivid_water_row(
                c,
                color,
                depth.as_ptr(),
                water.as_ptr(),
                wmat.as_ptr(),
                all.color,
                all.depth,
                all.water,
                all.stride,
                y,
                bloom.as_mut_ptr(),
            )
        }
    }

    /// Adds to `row` (3 per tile, row `y` of `open`'s `w * h` tiles) the light
    /// of the sun at tile (sx, sy) that reaches it past the tiles that are not
    /// open sky.
    pub fn shafts_row(
        open: &[f32],
        row: &mut [f32],
        (w, h, y): (usize, usize, usize),
        sun: (f32, f32),
        strength: f32,
        glow: [f32; 3],
    ) {
        assert!(open.len() == w * h && row.len() == w * 3 && y < h && h < 1 << 20 && w < 1 << 20);
        // SAFETY: sizes checked; the kernel reads only inside `open`.
        unsafe {
            kbx_vivid_shafts_row(
                open.as_ptr(),
                row.as_mut_ptr(),
                w as i32,
                h as i32,
                y as i32,
                sun.0,
                sun.1,
                strength,
                glow.as_ptr(),
            )
        }
    }

    /// Adds `glow` (3 per 8 pixels, one more at each end) to a row.
    ///
    /// # Safety
    /// AVX2.
    pub unsafe fn glow_row(color: &mut [u32], glow: &[f32]) {
        assert!(color.len() % 8 == 0 && glow.len() >= (color.len() / 8 + 2) * 3);
        unsafe { kbx_vivid_glow_row(color.as_mut_ptr(), color.len(), glow.as_ptr()) }
    }
}

/// Where the light of a moving lamp arrives: not behind walls.
pub mod lightvol {
    /// Cells along a side of the cube; the light is in cell `CENTRE`^3.
    pub const SIDE: usize = 32;
    pub const CENTRE: usize = 15;
    pub const CELLS: usize = SIDE * SIDE * SIDE;

    x86_only! {
        fn kbx_asm_light_sweep(vis: *mut u8, air: *const u8, frac: *const f32, reach: i32);
        fn kbx_asm_light_merge(
            out: *mut u16,
            y: *const u8,
            z: *const u8,
            x: *const u8,
            air: *const u8,
        );
    }

    /// The cells around a light that let it through (255) or not (0), in the
    /// three orders the sweep wants: slabs of y (rows z), of z (rows y) and
    /// of x (rows y, then z along them).
    pub struct Cells {
        air: Box<[[u8; CELLS]; 3]>,
        vis: Box<[[u8; CELLS]; 3]>,
    }

    impl Default for Cells {
        fn default() -> Cells {
            Cells {
                air: Box::new([[0; CELLS]; 3]),
                vis: Box::new([[0; CELLS]; 3]),
            }
        }
    }

    impl Cells {
        /// Sets every cell: `row(y, z, out)` writes the 32 cells along x.
        pub fn fill(&mut self, mut row: impl FnMut(usize, usize, &mut [u8])) {
            for y in 0..SIDE {
                for z in 0..SIDE {
                    let at = (y * SIDE + z) * SIDE;
                    row(y, z, &mut self.air[0][at..at + SIDE]);
                    let line: [u8; SIDE] = self.air[0][at..at + SIDE].try_into().unwrap();
                    self.air[1][(z * SIDE + y) * SIDE..][..SIDE].copy_from_slice(&line);
                    for (x, &a) in line.iter().enumerate() {
                        self.air[2][(x * SIDE + y) * SIDE + z] = a;
                    }
                }
            }
        }

        /// For every cell (x fastest, then z, then y) how much light gets
        /// there in the low byte, and in the high one whether it is open.
        /// The light is at `frac` (x, y, z) inside its cell.
        ///
        /// # Safety
        /// AVX2.
        pub unsafe fn light(&mut self, frac: [f32; 3], reach: i32, out: &mut [u16]) {
            assert!(out.len() == CELLS && (1..=16).contains(&reach));
            let [x, y, z] = frac.map(|f| f.clamp(0.0, 0.999));
            for (k, f) in [[y, z, x], [z, y, x], [x, y, z]].iter().enumerate() {
                self.vis[k].fill(0);
                // SAFETY: both arrays have 32^3 cells; AVX2 by contract.
                unsafe {
                    kbx_asm_light_sweep(
                        self.vis[k].as_mut_ptr(),
                        self.air[k].as_ptr(),
                        f.as_ptr(),
                        reach,
                    )
                };
            }
            // The cell of the light itself belongs to no sweep.
            self.vis[0][(CENTRE * SIDE + CENTRE) * SIDE + CENTRE] = 255;
            unsafe {
                kbx_asm_light_merge(
                    out.as_mut_ptr(),
                    self.vis[0].as_ptr(),
                    self.vis[1].as_ptr(),
                    self.vis[2].as_ptr(),
                    self.air[0].as_ptr(),
                )
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The formula, cell by cell: a blend of the four cells the ray to
        /// the light crosses one slab before.
        fn by_hand(air: &dyn Fn([i32; 3]) -> bool, frac: [f32; 3], reach: i32) -> Vec<u16> {
            let c0 = CENTRE as i32;
            let mut vis = vec![0u32; CELLS];
            let at = |p: [i32; 3]| ((p[1] * 32 + p[2]) * 32 + p[0]) as usize;
            for axis in [0usize, 2, 1] {
                // x first and y last: on ties y wins, then z.
                let (b, c) = match axis {
                    1 => (2, 0),
                    2 => (1, 0),
                    _ => (1, 2),
                };
                let mut mine = vec![0u32; CELLS];
                for i in 0..CELLS as i32 {
                    let p = [i % 32, i / 1024, i / 32 % 32];
                    if p[axis] == c0 && air(p) {
                        mine[at(p)] = 255;
                    }
                }
                // The slab of the light counts as lit: rays start there.
                mine[at([c0; 3])] = 255;
                for dir in [1i32, -1] {
                    for s in 1..=reach.min(if dir > 0 { 16 } else { 15 }) {
                        let inv = 256.0
                            / (s as f32
                                + if dir > 0 {
                                    0.5 - frac[axis]
                                } else {
                                    frac[axis] - 0.5
                                });
                        let side = |j: i32, a: usize| {
                            let far = if frac[a] < 0.5 { 15 } else { 16 };
                            let w =
                                (((j - 15) as f32 + 0.5 - frac[a]).abs() * inv).min(256.0) as u32;
                            (if j >= far { j - 1 } else { j + 1 }, w)
                        };
                        for i in 0..1024 {
                            let mut p = [0; 3];
                            (p[axis], p[b], p[c]) = (c0 + dir * s, i / 32, i % 32);
                            let ((nb, wb), (nc, wc)) = (side(p[b], b), side(p[c], c));
                            let old = |jb: i32, jc: i32| {
                                let mut q = p;
                                (q[axis], q[b], q[c]) = (p[axis] - dir, jb, jc);
                                mine[at(q)]
                            };
                            let row = |jb: i32| {
                                (old(jb, p[c]) * (256 - wc) + old(jb, nc) * wc + 128) >> 8
                            };
                            let v = (row(p[b]) * (256 - wb) + row(nb) * wb + 128) >> 8;
                            mine[at(p)] = if air(p) { v } else { 0 };
                        }
                    }
                }
                for i in 0..CELLS as i32 {
                    let p = [i % 32, i / 1024, i / 32 % 32];
                    let d = p.map(|v| (v - c0).abs());
                    if d[axis] >= d[b].max(d[c]) {
                        vis[at(p)] = if d[axis] == 0 { 255 } else { mine[at(p)] };
                    }
                }
            }
            (0..CELLS as i32)
                .map(|i| {
                    vis[i as usize] as u16
                        | if air([i % 32, i / 1024, i / 32 % 32]) {
                            0xFF00
                        } else {
                            0
                        }
                })
                .collect()
        }

        #[test]
        fn light_follows_the_formula_and_stops_at_walls() {
            if !has!("avx2") {
                return;
            }
            let mut cells = Cells::default();
            let mut out = vec![0u16; CELLS];
            // A wall at x = 20 with a hole, and some scattered blocks.
            let walls: [&dyn Fn([i32; 3]) -> bool; 2] = [
                &|[x, y, z]| x != 20 || ((13..17).contains(&y) && (14..18).contains(&z)),
                &|[x, y, z]| (x * 7 + y * 13 + z * 5) % 11 != 0,
            ];
            for (air, frac, reach) in [
                (walls[0], [0.3, 0.7, 0.2], 16),
                (walls[1], [0.5, 0.0, 0.99], 16),
                (walls[0], [0.0, 0.5, 0.5], 9),
            ] {
                cells.fill(|y, z, row| {
                    row.iter_mut().enumerate().for_each(|(x, c)| {
                        *c = if air([x as i32, y as i32, z as i32]) {
                            255
                        } else {
                            0
                        }
                    })
                });
                // SAFETY: AVX2 was checked.
                unsafe { cells.light(frac, reach, &mut out) };
                let want = by_hand(air, frac, reach);
                let wrong = out.iter().zip(&want).position(|(a, b)| a != b);
                assert!(wrong.is_none(), "cell {wrong:?}");
                if frac[0] == 0.3 {
                    let at = |x: usize, y: usize, z: usize| out[(y * 32 + z) * 32 + x] & 255;
                    assert!(
                        at(19, 25, 15) == 255 && at(25, 15, 16) == 255,
                        "in the room, through the hole"
                    );
                    assert!(
                        at(22, 25, 15) == 0 && at(24, 15, 25) == 0,
                        "behind the wall"
                    );
                }
            }
        }
    }
}

/// Rain and snow (C, `c/fall.c`).
pub mod fall {
    /// Cells along a side of `top`; drops are drawn inside them only.
    pub const GRID: usize = 32;

    /// One kind of drop, as the kernel reads it. Positions are relative to
    /// the camera.
    #[repr(C)]
    #[derive(Clone)]
    pub struct Fall {
        pub r: [f32; 3],
        pub u: [f32; 3],
        pub f: [f32; 3],
        pub fpx: f32,
        pub cx: f32,
        pub cy: f32,
        /// Where the pattern is (in boxes), the size of the box, and the way
        /// from one end of a streak to the other.
        pub shift: [f32; 3],
        pub size: [f32; 3],
        pub step: [f32; 3],
        /// Sideways swing (blocks) and its phase (turns).
        pub sway: f32,
        pub phase: f32,
        /// Width of a drop, in blocks.
        pub width: f32,
        /// Corner of the `GRID * GRID` heights.
        pub org: [f32; 2],
        pub w: i32,
        pub h: i32,
        /// Rows of the image to draw: `y0..y1`.
        pub y0: i32,
        pub y1: i32,
        pub color: u32,
        /// 0 to 256.
        pub alpha: f32,
        /// Filled in by `draw`.
        pub top: *const f32,
    }
    // SAFETY: `top` is only followed inside `draw`, which sets it.
    unsafe impl Sync for Fall {}

    impl Default for Fall {
        fn default() -> Fall {
            Fall {
                r: [0.0; 3],
                u: [0.0; 3],
                f: [0.0; 3],
                fpx: 1.0,
                cx: 0.0,
                cy: 0.0,
                shift: [0.0; 3],
                size: [1.0; 3],
                step: [0.0; 3],
                sway: 0.0,
                phase: 0.0,
                width: 0.0,
                org: [0.0; 2],
                w: 1,
                h: 1,
                y0: 0,
                y1: 1,
                color: 0,
                alpha: 0.0,
                top: std::ptr::null(),
            }
        }
    }

    x86_only! {
        fn kbx_fall_avx2(
            q: *const Fall,
            color: *mut u32,
            depth: *const f32,
            seed: *const f32,
            n: i32,
        );
        fn kbx_fall_sse41(
            q: *const Fall,
            color: *mut u32,
            depth: *const f32,
            seed: *const f32,
            n: i32,
        );
    }
    unsafe extern "C" {
        fn kbx_fall_port(
            q: *const Fall,
            color: *mut u32,
            depth: *const f32,
            seed: *const f32,
            n: i32,
        );
    }

    /// Draws the drops of `seed` (three runs of numbers in 0..1: x, y, z)
    /// over rows `y0..y1` of an image with its depths (1 / distance, 0 =
    /// sky).
    ///
    /// # Safety
    /// `color` and `depth` hold `w * h` values, and nobody else touches those
    /// rows of `color` or writes those of `depth`.
    pub unsafe fn draw(q: &Fall, top: &[f32], color: *mut u32, depth: *const f32, seed: &[f32]) {
        let n = seed.len() / 3 / 8 * 8;
        assert!(top.len() >= GRID * GRID && q.w > 0 && q.h > 0 && seed.len() == 3 * n);
        assert!(0 <= q.y0 && q.y0 <= q.y1 && q.y1 <= q.h);
        assert!((0.0..=256.0).contains(&q.alpha) && q.w < 32_000);
        let q = Fall {
            top: top.as_ptr(),
            ..q.clone()
        };
        // SAFETY: sizes checked; pixels are clipped to the image and columns
        // to the grid; the CPU has what each version needs.
        unsafe {
            let f = pick!(
                crate::Build::of_this_cpu(),
                kbx_fall_avx2,
                kbx_fall_sse41,
                kbx_fall_port
            );
            f(&q, color, depth, seed.as_ptr(), n as i32);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_portable_drops_are_the_same() {
            if !has!("sse4.1") {
                return;
            }
            let (w, h) = (256usize, 160usize);
            let mut r = kbx_math::Rng::new(3);
            let seed: Vec<f32> = (0..3 * 4096).map(|_| r.unit()).collect();
            let top: Vec<f32> = (0..GRID * GRID)
                .map(|i| (i % 7) as f32 * 3.0 - 6.0)
                .collect();
            let depth: Vec<f32> = (0..w * h).map(|i| (i % 13) as f32 * 0.02).collect();
            for (sway, step) in [(0.0, [0.05, -0.8, 0.0]), (0.4, [0.01, -0.1, 0.02])] {
                let q = Fall {
                    r: [0.8, 0.0, -0.6],
                    u: [0.0, 1.0, 0.0],
                    f: [0.6, 0.0, 0.8],
                    fpx: 128.0,
                    cx: 128.0,
                    cy: 80.0,
                    shift: [0.3, 0.7, 0.1],
                    size: [30.0, 20.0, 30.0],
                    step,
                    sway,
                    phase: 0.25,
                    width: 0.03,
                    org: [-16.0, -16.0],
                    w: w as i32,
                    h: h as i32,
                    y0: 0,
                    y1: h as i32,
                    color: 0xC8D8FF,
                    alpha: 180.0,
                    top: top.as_ptr(),
                };
                let n = (seed.len() / 3) as i32;
                let (mut a, mut b) = (vec![0x30_4050u32; w * h], vec![0x30_4050u32; w * h]);
                // SAFETY: the image, its depths and the heights are whole.
                unsafe {
                    kbx_fall_sse41(&q, a.as_mut_ptr(), depth.as_ptr(), seed.as_ptr(), n);
                    kbx_fall_port(&q, b.as_mut_ptr(), depth.as_ptr(), seed.as_ptr(), n);
                }
                assert!(a == b && a.iter().any(|&p| p != 0x30_4050));
            }
        }

        #[test]
        fn drops_fall_in_front_of_what_is_far_and_not_under_roofs() {
            let (w, h) = (320usize, 200usize);
            let mut r = kbx_math::Rng::new(7);
            let seed: Vec<f32> = (0..3 * 2048).map(|_| r.unit()).collect();
            let q = Fall {
                r: [1.0, 0.0, 0.0],
                u: [0.0, 1.0, 0.0],
                f: [0.0, 0.0, 1.0],
                fpx: 160.0,
                cx: 160.0,
                cy: 100.0,
                shift: [0.1, 0.2, 0.3],
                size: [30.0, 20.0, 30.0],
                step: [0.05, -0.8, 0.0],
                sway: 0.0,
                phase: 0.0,
                width: 0.02,
                org: [-16.0, -16.0],
                w: w as i32,
                h: h as i32,
                y0: 0,
                y1: h as i32,
                color: 0xFF_FFFF,
                alpha: 200.0,
                top: std::ptr::null(),
            };
            let count = |q: &Fall, roof: f32, near: f32| {
                let (mut img, mut parts) = (vec![0u32; w * h], vec![0u32; w * h]);
                let depth = vec![near; w * h];
                // SAFETY: both have the size of the image.
                unsafe {
                    draw(
                        q,
                        &[roof; GRID * GRID],
                        img.as_mut_ptr(),
                        depth.as_ptr(),
                        &seed,
                    );
                    for y0 in (0..h as i32).step_by(37) {
                        let part = Fall {
                            y0,
                            y1: (y0 + 37).min(h as i32),
                            ..q.clone()
                        };
                        draw(
                            &part,
                            &[roof; GRID * GRID],
                            parts.as_mut_ptr(),
                            depth.as_ptr(),
                            &seed,
                        );
                    }
                }
                assert!(img == parts, "in parts it is the same");
                img.iter().filter(|&&p| p != 0).count()
            };
            let open = count(&q, -100.0, 0.0);
            assert!(open > 1000, "{open}");
            assert_eq!(count(&q, 100.0, 0.0), 0, "under a roof");
            assert_eq!(count(&q, -100.0, 10.0), 0, "behind a wall at the nose");
            let wall = count(&q, -100.0, 0.2);
            assert!(
                wall > 0 && wall < open,
                "only the drops before a wall at 5 blocks: {wall}"
            );
            // Wild values stay inside the image.
            for k in 0..200 {
                let s = k as f32 * 0.37;
                let (a, b) = (s.sin(), s.cos());
                let wild = Fall {
                    r: [b, 0.0, -a],
                    f: [a * b, a, b * b],
                    u: [0.0, b, a],
                    fpx: 10.0 + s * 900.0,
                    shift: [s * 1e3, -s, s],
                    step: [a * 3.0, -2.0, b],
                    sway: s,
                    width: 1.0,
                    ..q.clone()
                };
                count(&wild, -100.0, 0.0);
            }
        }
    }
}

/// Giving up permissions before running code of others (C, `c/confine.c`).
#[cfg(target_os = "linux")]
pub mod confine {
    unsafe extern "C" {
        fn kbx_confine() -> i32;
    }

    /// For the whole process and for good; the error is an `errno`.
    pub fn confine() -> Result<(), i32> {
        // SAFETY: no arguments; it only changes what the kernel allows us.
        match unsafe { kbx_confine() } {
            0 => Ok(()),
            e => Err(e),
        }
    }
}

/// Which faces of a section are joined by open space (Zig, round 24).
pub mod pockets {
    unsafe extern "C" {
        fn kbx_zig_pockets(open: *const [u16; 256]) -> u64;
    }

    /// `open`: the cells light gets into, rows along x, z fastest, then y.
    /// Bit `a * 6 + b` of the answer: a pocket touches faces `a` and `b`.
    pub fn joined(open: &[u16; 256]) -> u64 {
        // SAFETY: the kernel reads exactly that array.
        unsafe { kbx_zig_pockets(open) }
    }

    #[cfg(test)]
    mod tests {
        /// Cell by cell.
        fn by_hand(open: &[u16; 256]) -> u64 {
            let is_open = |x: usize, y: usize, z: usize| open[y * 16 + z] >> x & 1 != 0;
            let (mut seen, mut out) = (vec![false; 4096], 0);
            for start in 0..4096 {
                let mut stack = vec![[start % 16, start / 256, start / 16 % 16]];
                let mut faces = 0u64;
                while let Some([x, y, z]) = stack.pop() {
                    if !is_open(x, y, z)
                        || std::mem::replace(&mut seen[(y * 16 + z) * 16 + x], true)
                    {
                        continue;
                    }
                    for (axis, v) in [x, y, z].into_iter().enumerate() {
                        for (side, edge, step) in [(0, 15, 1), (1, 0, usize::MAX)] {
                            if v == edge {
                                faces |= 1 << (axis * 2 + side);
                            } else {
                                let mut n = [x, y, z];
                                n[axis] = v.wrapping_add(step);
                                stack.push(n);
                            }
                        }
                    }
                }
                (0..6)
                    .filter(|f| faces >> f & 1 != 0)
                    .for_each(|f| out |= faces << (f * 6));
            }
            out
        }

        #[test]
        fn pockets_join_the_faces_they_touch() {
            let mut r = kbx_math::Rng::new(9);
            let mut seen = std::collections::HashSet::new();
            for case in 0..300u32 {
                let open: [u16; 256] = std::array::from_fn(|_| {
                    (0..16).fold(0, |row, x| {
                        row | ((r.below(100) < case % 60 + 5) as u16) << x
                    })
                });
                let want = by_hand(&open);
                assert_eq!(super::joined(&open), want, "case {case}");
                seen.insert(want);
            }
            assert!(
                seen.len() > 20
                    && super::joined(&[0; 256]) == 0
                    && super::joined(&[!0; 256]) == (1 << 36) - 1
            );
        }
    }
}
