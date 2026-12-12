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
use kbx_render::span::{Attr, Shading, span_scalar};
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
    let keys: Vec<(i32, i32)> = (0..24)
        .map(|i| ((i % 6) * 7 - 20, (i / 6) * 9 - 13))
        .collect();
    let gen_us = time_us(9, || {
        for &(x, z) in &keys {
            black_box(g.generate(x, z));
        }
    }) / keys.len() as f64;
    println!("generate column (Zig noise)          {gen_us:>9.1} us");

    let hoods: Vec<Vec<Column>> = [(0, 0), (5, -3), (-20, 14), (40, 40), (-7, 9), (12, 30)]
        .iter()
        .map(|&(cx, cz)| {
            (0..9)
                .map(|n| g.generate(cx + n % 3 - 1, cz + n / 3 - 1))
                .collect()
        })
        .collect();
    let mut region = Region::new();
    let light_us = time_us(15, || {
        for h in &hoods {
            region.load(std::array::from_fn(|i| &h[i]));
            region.compute_light();
            black_box(region.light_arrays());
        }
    }) / hoods.len() as f64;
    println!("light 3x3 region (Fortran + C)       {light_us:>9.1} us");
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
    println!("LOD downsample, what is meshed (ASM) {lod_us:>9.1} us");
    for lod in [0u8, 1] {
        let t = time_us(9, || {
            for h in &hoods {
                black_box(mesh_column(std::array::from_fn(|i| &h[i]), lod));
            }
        }) / hoods.len() as f64;
        println!("mesh column LOD {lod} (incl. light)      {t:>9.1} us");
    }

    // Span shader: the AVX2 path vs the scalar fallback for older CPUs.
    let textures = Textures::generate();
    let tex = &textures.data[Textures::index(kbx_voxel::block::GRASS, Slot::Top) * TEX_STRIDE..]
        [..TEX_STRIDE];
    let light = kbx_render::LightColors {
        sun: [225, 195, 145],
        sky: [50, 70, 110],
        lamp: [256, 168, 86],
    };
    let s = Shading {
        tex,
        shade: 208,
        lod_k: 0.05,
        fog_start: 40.0,
        fog_scale: 3.0,
        fog_color: 0x8EB8E8,
        light,
    };
    let start = Attr {
        iw: 0.3,
        uw: 3.0,
        vw: 9.0,
        sw: 4.0,
        bw: 1.0,
    };
    let step = Attr {
        iw: -0.0004,
        uw: 0.17,
        vw: -0.11,
        sw: 0.0005,
        bw: 0.0002,
    };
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
    kernels();
    let src = vec![7u32; 960];
    let mut dst = vec![0u32; 1280];
    let us = time_us(301, || {
        for _ in 0..540 {
            kbx_native::blit::scale_row(black_box(&mut dst), black_box(&src));
        }
    });
    println!("scale 540 rows 960 -> 1280 (ASM)     {us:>9.1} us");
    raster_profile();
}

/// Small kernels: colour grading, clouds, audio mixing, CRC-32, compression.
fn kernels() {
    println!();
    let mut rng = kbx_math::Rng::new(0x1234_5678);
    let (w, h) = (960usize, 540usize);
    let lut: [[u32; 256]; 3] =
        std::array::from_fn(|k| std::array::from_fn(|_| (rng.next() & 255) << (16 - 8 * k)));
    let vig_x: Vec<u16> = (0..w).map(|_| (rng.next() % 257) as u16).collect();
    let frame: Vec<u32> = (0..w * h).map(|_| rng.next() & 0xFF_FFFF).collect();
    let mut img = frame.clone();
    let us = time_us(41, || {
        img.copy_from_slice(&frame);
        for y in 0..h {
            kbx_native::post::grade_row(&mut img[y * w..][..w], &lut, &vig_x, 200);
        }
        black_box(&img);
    });
    println!("colour grading 960x540 (C)           {us:>9.1} us");

    let size = 256usize;
    let cov: Vec<u8> = (0..size * size)
        .map(|_| {
            let v = rng.next() & 511;
            if v < 256 { 0 } else { (v - 256) as u8 }
        })
        .collect();
    let depth: Vec<f32> = (0..w * h)
        .map(|_| if rng.next() % 10 < 6 { 0.0 } else { 1.5 })
        .collect();
    let us = time_us(41, || {
        img.copy_from_slice(&frame);
        for y in 0..h {
            let u = (y as i32) << 14;
            kbx_native::post::clouds_row(
                &mut img[y * w..][..w],
                &depth[y * w..][..w],
                &cov,
                size,
                (u, -u),
                (23_000, -9_000),
                200,
                0xF4E8FF,
            );
        }
        black_box(&img);
    });
    println!("clouds 960x540, all sky (C)          {us:>9.1} us");

    let voices: Vec<(Vec<i16>, i32)> = (0..12)
        .map(|_| {
            (
                (0..256).map(|_| rng.next() as i16).collect(),
                (rng.next() % 257) as i32,
            )
        })
        .collect();
    let mut acc = vec![0i32; 512];
    let mut out = vec![0i16; 512];
    let ns = time_us(101, || {
        for _ in 0..1000 {
            acc.fill(0);
            for (s, g) in &voices {
                kbx_audio::mix_voice(&mut acc, s, *g, 256 - *g);
            }
            kbx_audio::mix_out(&mut out, &acc, 230);
            black_box(&out);
        }
    });
    println!("mix 12 voices x 256 frames, stereo (Rust) {ns:>5.0} ns");

    let col = WorldGen::new(77).generate(3, -2);
    let us = time_us(301, || {
        black_box(kbx_voxel::persist::crc32(black_box(&col.blocks)));
    });
    let path = if kbx_native::crc::available() {
        "ASM CLMUL"
    } else {
        "Rust table"
    };
    println!("crc32 of a 32 KB column ({path})  {us:>9.2} us");
    let us = time_us(301, || {
        black_box(kbx_voxel::persist::compress(black_box(&col.blocks)));
    });
    println!("RLE compress a 32 KB column (Rust)   {us:>9.2} us");
}

/// Rasterizing whole frames of real terrain, one thread.
fn raster_profile() {
    use kbx_math::Vec3;
    use kbx_render::{Camera, DrawItem, Renderer};
    let g = WorldGen::new(1337);
    let mut meshes = Vec::new();
    for cz in -7..=7i32 {
        for cx in -7..=7i32 {
            let cols: Vec<Column> = (0..9)
                .map(|n| g.generate(cx + n % 3 - 1, cz + n / 3 - 1))
                .collect();
            let lod = (cx * cx + cz * cz > 25) as u8;
            meshes.push((
                cx,
                cz,
                lod,
                mesh_column(std::array::from_fn(|i| &cols[i]), lod),
            ));
        }
    }
    meshes.sort_by_key(|m| m.0 * m.0 + m.1 * m.1);
    let mut items = Vec::new();
    for (cx, cz, lod, m) in &meshes {
        for (sy, quads) in m.sections.iter().enumerate() {
            let min = Vec3::new(*cx as f32 * 16.0, sy as f32 * 16.0, *cz as f32 * 16.0);
            items.push(DrawItem {
                quads,
                origin: min,
                scale: (1 << lod) as f32,
                min,
                max: min + Vec3::new(16.0, 16.0, 16.0),
            });
        }
    }
    let cams: Vec<Camera> = (0..16)
        .map(|k| Camera {
            pos: Vec3::new(
                8.3 + k as f32,
                [51.0, 75.0, 60.0, 30.0][k % 4],
                7.9 - k as f32 * 0.5,
            ),
            yaw: k as f32 * 0.7,
            pitch: (k % 5) as f32 * 0.2 - 0.5,
            fov_y: 1.2,
        })
        .collect();
    let textures = Textures::generate();
    let pool = kbx_jobs::JobPool::new(0);
    let frame = |r: &mut Renderer, c: &Camera| {
        r.render(c, &items, &[], &textures, &pool);
        r.stats.raster_ms as f64 * 1000.0
    };
    for (w, h) in [(960, 540), (1280, 720)] {
        for simd in [false, true] {
            let mut r = Renderer::new(w, h);
            r.grading = false;
            if r.set_simd(simd) != simd {
                continue;
            }
            let mut total = 0.0;
            for c in &cams {
                let mut t: Vec<f64> = (0..15).map(|_| frame(&mut r, c)).collect();
                t.sort_by(f64::total_cmp);
                total += t[t.len() / 2];
            }
            let name = if simd { "Rust AVX2" } else { "scalar" };
            println!(
                "raster {w}x{h}, per view ({name:<9}) {:>9.1} us",
                total / cams.len() as f64
            );
        }
    }
}
