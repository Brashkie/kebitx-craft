//! Kebitx subsystem profiler: per-column world work and per-pixel shading,
//! measured in isolation. It is the baseline for language-competition
//! rounds: a challenger (Zig / C / ASM) implements the same function with
//! the same interface, must produce bit-identical output, and replaces the
//! incumbent only if it wins clearly and consistently (>= 5%). Results of
//! past rounds are in the README ("Language competition").
//!
//! Run: `cargo run --release -p kbx_bench`

use std::hint::black_box;
use std::time::Instant;

use kbx_render::Textures;
use kbx_render::span::{Attr, Shading, span_avx2, span_scalar};
use kbx_render::texture::{Slot, TEX_STRIDE};
use kbx_voxel::chunk::Column;
use kbx_voxel::light::Region;
use kbx_voxel::mesh::mesh_column;
use kbx_voxel::worldgen::WorldGen;

/// Median time of `runs` executions of `f`, in microseconds.
fn time_us(runs: usize, mut f: impl FnMut()) -> f64 {
    let mut t: Vec<f64> = (0..runs)
        .map(|_| {
            let s = Instant::now();
            f();
            s.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    t.sort_by(f64::total_cmp);
    t[t.len() / 2]
}

fn main() {
    println!("Kebitx subsystem profile (median of repeated runs)\n");
    let g = WorldGen::new(1337);
    let keys: Vec<(i32, i32)> = (0..24).map(|i| ((i % 6) * 7 - 20, (i / 6) * 9 - 13)).collect();
    let gen_us = time_us(9, || {
        for &(x, z) in &keys {
            black_box(g.generate(x, z));
        }
    }) / keys.len() as f64;
    println!("generate column (Zig noise)          {gen_us:>9.1} us");

    let hoods: Vec<Vec<Column>> = [(0, 0), (5, -3), (-20, 14), (40, 40), (-7, 9), (12, 30)]
        .iter()
        .map(|&(cx, cz)| (0..9).map(|n| g.generate(cx + n % 3 - 1, cz + n / 3 - 1)).collect())
        .collect();
    let mut region = Region::new();
    let light_us = time_us(15, || {
        for h in &hoods {
            region.load(std::array::from_fn(|i| &h[i]));
            region.compute_light();
            black_box(region.light_arrays());
        }
    }) / hoods.len() as f64;
    println!("light 3x3 region (C)                 {light_us:>9.1} us");
    let mut grid = kbx_voxel::lod::LodGrid::new();
    for h in &hoods {
        region.load(std::array::from_fn(|i| &h[i]));
        region.compute_light();
    }
    let lod_us = time_us(15, || {
        for _ in &hoods {
            grid.build(&region);
            black_box(&grid);
        }
    }) / hoods.len() as f64;
    println!("LOD downsample 3x3 region (Zig)      {lod_us:>9.1} us");    for lod in [0u8, 1] {
        let t = time_us(9, || {
            for h in &hoods {
                black_box(mesh_column(std::array::from_fn(|i| &h[i]), lod));
            }
        }) / hoods.len() as f64;
        println!("mesh column LOD {lod} (Rust, incl. light) {t:>9.1} us");
    }

    // Span shader: the AVX2 path vs the scalar fallback for older CPUs.
    let textures = Textures::generate();
    let tex = &textures.data[Textures::index(kbx_voxel::block::GRASS, Slot::Top) * TEX_STRIDE..][..TEX_STRIDE];
    let s = Shading { tex, shade: 208, lod_k: 0.05, fog_start: 40.0, fog_scale: 3.0, fog_color: 0x8EB8E8 };
    let start = Attr { iw: 0.3, uw: 3.0, vw: 9.0, lw: 120.0 };
    let step = Attr { iw: -0.0004, uw: 0.17, vw: -0.11, lw: 0.2 };
    let (mut c, mut d) = (vec![0u32; 512], vec![0.0f32; 512]);
    let lens = [2usize, 5, 9, 17, 33, 80, 200];
    let px: usize = lens.iter().sum::<usize>() * 1000;
    let mut run = |f: &mut dyn FnMut(&mut [u32], &mut [f32])| {
        time_us(9, || {
            for _ in 0..1000 {
                for &n in &lens {
                    d[..n].fill(0.0);
                    f(&mut c[..n], &mut d[..n]);
                }
            }
        }) * 1000.0
            / px as f64
    };
    let scalar = run(&mut |c, d| span_scalar(c, d, start, step, &s));
    println!("span shader scalar (Rust)            {scalar:>9.2} ns/px");
    if kbx_render::Renderer::simd_supported() {
        let simd = run(&mut |c, d| unsafe { span_avx2(c, d, start, step, &s) });
        println!("span shader AVX2 (Rust intrinsics)   {simd:>9.2} ns/px");
    }
}
