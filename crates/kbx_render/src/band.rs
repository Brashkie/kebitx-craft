//! Rasterizer for one screen band, AVX2: triangle set-up, exact
//! spans and the pixel shader together, 8 pixels at a time. Same pixels and
//! depths, bit for bit, as the scalar path in `raster` and `span`.
//!
//! What makes it fast is not drawing: items arrive near to far, and three
//! out of four triangles end up behind terrain already drawn. A coarse depth
//! map (the farthest depth of every 8x8 tile) rejects those with a couple of
//! comparisons, before any set-up.
//!
//! Rust kept this path in language-competition round 10 (C was 1-10% ahead,
//! never steadily; Zig lost for lack of masked loads and stores).

use std::arch::x86_64::*;
use std::ops::RangeInclusive;

use kbx_native::geom::{Tri, Vert};

use crate::cull::BoxRect;
use crate::raster::WATER_ALPHA;
use crate::texture::TEX_STRIDE;

/// The band's buffers (rows `y_lo..y_hi`) and the frame's constants.
pub struct Band {
    pub color: *mut u32,
    pub depth: *mut f32,
    /// Every texture, `TEX_STRIDE` texels (a full mip chain) each.
    pub textures: *const u32,
    pub width: u32,
    pub y_lo: u32,
    pub y_hi: u32,
    pub fog_start: f32,
    pub fog_scale: f32,
    pub fog_color: u32,
    pub sun: [u32; 3],
    pub sky: [u32; 3],
    pub lamp: [u32; 3],
    /// Coarse depth per 8x8 tile, `width.div_ceil(8) * rows.div_ceil(8)`
    /// entries each: a lower bound of the tile's depths (1/z), and whether
    /// they grew since it was computed. All zero for a cleared band.
    pub tile_min: *mut f32,
    pub tile_dirty: *mut u8,
    /// Vivid mode only: sky light, block light << 8, own light << 16.
    pub mat: *mut u32,
    /// 1/z of the nearest water (0 = none); its sky light, face tag << 24.
    pub water: *mut f32,
    pub water_mat: *mut u32,
}

/// Exact minimum depth of a tile (clipped to the band).
#[target_feature(enable = "avx2")]
unsafe fn tile_depth(c: &Band, tx: u32, ty: u32) -> f32 {
    let (x, y, rows, w) = (
        (tx * 8) as usize,
        (ty * 8) as usize,
        (c.y_hi - c.y_lo) as usize,
        c.width as usize,
    );
    let y1 = (y + 8).min(rows);
    unsafe {
        if x + 8 > w {
            let mut m = f32::INFINITY;
            for j in y..y1 {
                for i in x..w {
                    m = m.min(*c.depth.add(j * w + i));
                }
            }
            return m;
        }
        let mut m = _mm256_loadu_ps(c.depth.add(y * w + x));
        for j in y + 1..y1 {
            m = _mm256_min_ps(m, _mm256_loadu_ps(c.depth.add(j * w + x)));
        }
        let q = _mm_min_ps(_mm256_castps256_ps128(m), _mm256_extractf128_ps::<1>(m));
        let q = _mm_min_ps(q, _mm_movehl_ps(q, q));
        _mm_cvtss_f32(_mm_min_ss(q, _mm_movehdup_ps(q)))
    }
}

/// Whether the part of a box inside this band is behind what is drawn.
///
/// # Safety
/// As `draw`; the box must touch the band and lie inside the screen.
#[target_feature(enable = "avx2")]
pub unsafe fn hidden(c: &Band, r: &BoxRect) -> bool {
    let first = c.y_lo / 8;
    let ty0 = (r.ty0 as u32).max(first) - first;
    let ty1 = (r.ty1 as u32).min((c.y_hi - 1) / 8) - first;
    unsafe { tiles_hide(c, r.nearest, r.tx0 as u32..=r.tx1 as u32, ty0..=ty1) }
}

/// Whether every tile of a range is nearer than `nearest` (1/z). Depths only
/// grow, so an old minimum is safe; it is recomputed only if it matters.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn tiles_hide(
    c: &Band,
    nearest: f32,
    txs: RangeInclusive<u32>,
    tys: RangeInclusive<u32>,
) -> bool {
    let tiles_x = c.width.div_ceil(8);
    for ty in tys {
        for tx in txs.clone() {
            let k = (ty * tiles_x + tx) as usize;
            unsafe {
                if nearest <= *c.tile_min.add(k) {
                    continue;
                }
                if *c.tile_dirty.add(k) != 0 {
                    *c.tile_dirty.add(k) = 0;
                    *c.tile_min.add(k) = tile_depth(c, tx, ty);
                    if nearest <= *c.tile_min.add(k) {
                        continue;
                    }
                }
            }
            return false;
        }
    }
    true
}

/// What `draw` writes.
pub const OPAQUE: u8 = 0;
/// Blended over what is there, leaving the depths alone.
pub const WATER: u8 = 1;
/// Vivid mode: unlit texel and face tag in `color`, light levels in `mat`.
pub const SURFACE: u8 = 2;
/// Vivid mode: the nearest water, in `water` and `water_mat`.
pub const WATER_SURFACE: u8 = 3;

/// Draws `tris[i]` for every `i` in `idx`, in order.
///
/// # Safety
/// The CPU must support AVX2 and FMA, the buffers of `c` must be valid and
/// exclusively ours, `idx` inside `tris`, the triangles' rows must touch the
/// band and their texture ids lie inside `textures`.
#[target_feature(enable = "avx2,fma")]
pub unsafe fn draw<const MODE: u8>(c: &Band, tris: &[Tri], idx: &[u32]) {
    unsafe {
        let lanes_f = _mm256_setr_ps(0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0);
        let lanes_i = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
        let ep = |v: i32| _mm256_set1_epi32(v);
        let (i0, i1, i4, i127, i255, i256) = (
            _mm256_setzero_si256(),
            ep(1),
            ep(4),
            ep(127),
            ep(255),
            ep(256),
        );
        let offsets = _mm256_setr_epi32(0, 256, 320, 336, 340, 0, 0, 0);
        let (transparent, max_mul) = (ep(crate::texture::TRANSPARENT as i32), ep(320));
        let (one, f256, zero) = (
            _mm256_set1_ps(1.0),
            _mm256_set1_ps(256.0),
            _mm256_setzero_ps(),
        );
        let (fog_start, fog_scale) = (_mm256_set1_ps(c.fog_start), _mm256_set1_ps(c.fog_scale));
        let sun = c.sun.map(|v| ep(v as i32));
        let skyc = c.sky.map(|v| ep(v as i32));
        let lamp = c.lamp.map(|v| ep(v as i32));
        let fogc = [16, 8, 0].map(|s| ep((c.fog_color >> s & 255) as i32));
        let (alpha, keep) = (ep(WATER_ALPHA as i32), ep(256 - WATER_ALPHA as i32));
        let wmax = c.width as f32 - 1.0;
        macro_rules! lane {
            ($v:expr, $k:expr) => {
                _mm256_permutevar8x32_ps($v, _mm256_set1_epi32($k))
            };
        }
        let tiles_x = c.width.div_ceil(8);
        for &ti in idx {
            let t = tris.get_unchecked(ti as usize);
            let a = &t.v[0];
            let (mut b, mut d) = (&t.v[1], &t.v[2]);
            let fx0 = (a.x.min(b.x).min(d.x) - 0.5).ceil().max(0.0);
            let fx1 = (a.x.max(b.x).max(d.x) - 0.5).floor().min(wmax);
            if fx1 < 0.0 || fx0 > fx1 {
                continue;
            }
            let x0 = fx0 as u32;
            let y0 = (t.y0 as u32).max(c.y_lo);
            let y1 = (t.y1 as u32).min(c.y_hi - 1);

            // Hidden behind what is already drawn? 1/z is linear on the
            // screen, so no pixel is nearer than the nearest corner (plus a
            // margin for rounding).
            let nearest = a.iw.max(b.iw).max(d.iw) * 1.001;
            let (tx0, tx1) = (x0 / 8, fx1 as u32 / 8);
            let (ty0, ty1) = ((y0 - c.y_lo) / 8, (y1 - c.y_lo) / 8);
            if tiles_hide(c, nearest, tx0..=tx1, ty0..=ty1) {
                continue;
            }
            let mut area = (b.x - a.x) * (d.y - a.y) - (b.y - a.y) * (d.x - a.x);
            if area.abs() < 1e-6 {
                continue;
            }
            if area < 0.0 {
                std::mem::swap(&mut b, &mut d);
                area = -area;
            }
            let mut wrote = false;

            // Lanes: x y iw uw vw sw bw, and one unused float (`lod_k` at most).
            let inv_area = _mm256_set1_ps(1.0 / area);
            let load = |v: &Vert| _mm256_loadu_ps(v as *const Vert as *const f32);
            let base = t as *const Tri as *const Vert;
            let off = |v: &Vert| load(&*base.add((v as *const Vert).offset_from(base) as usize));
            let va = off(a);
            let (ab, ac) = (_mm256_sub_ps(off(b), va), _mm256_sub_ps(off(d), va));
            let mix = |p: __m256, ps: f32, q: __m256, qs: f32| {
                _mm256_mul_ps(
                    _mm256_sub_ps(
                        _mm256_mul_ps(p, _mm256_set1_ps(ps)),
                        _mm256_mul_ps(q, _mm256_set1_ps(qs)),
                    ),
                    inv_area,
                )
            };
            let ddx = mix(ab, d.y - a.y, ac, b.y - a.y);
            let ddy = mix(ac, b.x - a.x, ab, d.x - a.x);
            let (diw, duw, dvw, dsw, dbw) = (
                lane!(ddx, 2),
                lane!(ddx, 3),
                lane!(ddx, 4),
                lane!(ddx, 5),
                lane!(ddx, 6),
            );

            // The three edge functions side by side: b-d, d-a, a-b.
            let ex = _mm_setr_ps(d.x - b.x, a.x - d.x, b.x - a.x, 0.0);
            let ey = _mm_setr_ps(d.y - b.y, a.y - d.y, b.y - a.y, 0.0);
            let opx = _mm_setr_ps(b.x, d.x, a.x, 0.0);
            let opy = _mm_setr_ps(b.y, d.y, a.y, 0.0);
            let (z4, sign) = (_mm_setzero_ps(), _mm_set1_ps(-0.0));
            let s = _mm_xor_ps(ey, sign);
            let inv_s = _mm_div_ps(_mm_set1_ps(1.0), s);
            let (s_pos, s_neg, s_zero) = (
                _mm_cmpgt_ps(s, z4),
                _mm_cmplt_ps(s, z4),
                _mm_cmpeq_ps(s, z4),
            );
            let px = x0 as f32 + 0.5;
            let wn = _mm_set1_ps((fx1 as u32 - x0) as f32);
            let eyx = _mm_mul_ps(ey, _mm_sub_ps(_mm_set1_ps(px), opx));
            let tex = (c.textures as *const i32).add(t.tex as usize * TEX_STRIDE);
            let lod_k = _mm256_set1_ps(t.lod_k);
            let shade = ep(t.shade as i32);
            let glow = t.shade == kbx_native::geom::GLOW;
            let (cap, floor) = if glow { (i256, i256) } else { (max_mul, i0) };
            let own = ep(if crate::vivid::emits(t.tex) {
                255 << 16
            } else {
                0
            });

            for y in y0..=y1 {
                let py = y as f32 + 0.5;
                let e = _mm_sub_ps(_mm_mul_ps(ex, _mm_sub_ps(_mm_set1_ps(py), opy)), eyx);
                let cut = _mm_mul_ps(_mm_xor_ps(e, sign), inv_s);
                let lo4 = _mm_max_ps(_mm_and_ps(s_pos, _mm_ceil_ps(cut)), z4);
                let hi4 = _mm_blendv_ps(wn, _mm_floor_ps(cut), s_neg);
                let hi4 = _mm_blendv_ps(
                    hi4,
                    _mm_set1_ps(-1.0),
                    _mm_and_ps(s_zero, _mm_cmplt_ps(e, z4)),
                );
                let lo4 = _mm_max_ps(lo4, _mm_movehl_ps(lo4, lo4));
                let hi4 = _mm_min_ps(hi4, _mm_movehl_ps(hi4, hi4));
                let lo = _mm_cvtss_f32(_mm_max_ss(lo4, _mm_movehdup_ps(lo4)));
                let hi = _mm_cvtss_f32(_mm_min_ss(hi4, _mm_movehdup_ps(hi4)));
                if lo > hi {
                    continue;
                }
                let st = _mm256_add_ps(
                    _mm256_add_ps(va, _mm256_mul_ps(ddx, _mm256_set1_ps(px + lo - a.x))),
                    _mm256_mul_ps(ddy, _mm256_set1_ps(py - a.y)),
                );
                let siw = lane!(st, 2);
                let row = (y - c.y_lo) as usize * c.width as usize + (x0 + lo as u32) as usize;
                let (cp, dp) = ((c.color as *mut i32).add(row), c.depth.add(row));
                let count = hi as i32 - lo as i32 + 1;
                let mut i = 0i32;
                while i < count {
                    let o = i as usize;
                    let kf = _mm256_add_ps(lanes_f, _mm256_set1_ps(i as f32));
                    let iw = _mm256_add_ps(siw, _mm256_mul_ps(kf, diw));
                    let pass = if count - i >= 8 {
                        _mm256_castps_si256(_mm256_cmp_ps::<_CMP_GT_OQ>(
                            iw,
                            _mm256_loadu_ps(dp.add(o)),
                        ))
                    } else {
                        let live = _mm256_cmpgt_epi32(ep(count - i), lanes_i);
                        _mm256_and_si256(
                            _mm256_castps_si256(_mm256_cmp_ps::<_CMP_GT_OQ>(
                                iw,
                                _mm256_maskload_ps(dp.add(o), live),
                            )),
                            live,
                        )
                    };
                    i += 8;
                    let pass = if MODE == WATER_SURFACE {
                        let nearer = _mm256_cmp_ps::<_CMP_GT_OQ>(
                            iw,
                            _mm256_maskload_ps(c.water.add(row + o), pass),
                        );
                        _mm256_and_si256(pass, _mm256_castps_si256(nearer))
                    } else {
                        pass
                    };
                    if _mm256_testz_si256(pass, pass) != 0 {
                        continue;
                    }
                    let z = _mm256_div_ps(one, iw);
                    macro_rules! at {
                        ($k:expr, $step:expr) => {
                            _mm256_mul_ps(_mm256_add_ps(lane!(st, $k), _mm256_mul_ps(kf, $step)), z)
                        };
                    }
                    let exp = _mm256_sub_epi32(
                        _mm256_srli_epi32::<23>(_mm256_castps_si256(_mm256_mul_ps(z, lod_k))),
                        i127,
                    );
                    let lod = _mm256_min_epi32(_mm256_max_epi32(exp, i0), i4);
                    let size_log = _mm256_sub_epi32(i4, lod);
                    let m = _mm256_sub_epi32(_mm256_sllv_epi32(i1, size_log), i1);
                    let tu = _mm256_and_si256(
                        _mm256_srlv_epi32(_mm256_cvttps_epi32(at!(3, duw)), lod),
                        m,
                    );
                    let tv = _mm256_and_si256(
                        _mm256_srlv_epi32(_mm256_cvttps_epi32(at!(4, dvw)), lod),
                        m,
                    );
                    let ix = _mm256_add_epi32(
                        _mm256_permutevar8x32_epi32(offsets, lod),
                        _mm256_or_si256(_mm256_sllv_epi32(tv, size_log), tu),
                    );
                    let texel = _mm256_mask_i32gather_epi32::<4>(i0, tex, ix, pass);
                    let write = _mm256_andnot_si256(_mm256_cmpeq_epi32(texel, transparent), pass);
                    if _mm256_testz_si256(write, write) != 0 {
                        continue;
                    }
                    if MODE >= SURFACE {
                        let clamp = |v: __m256| {
                            _mm256_min_epi32(_mm256_max_epi32(_mm256_cvttps_epi32(v), i0), i255)
                        };
                        let sky = clamp(at!(5, dsw));
                        let tag = _mm256_slli_epi32::<24>(shade);
                        if MODE == WATER_SURFACE {
                            _mm256_maskstore_ps(c.water.add(row + o), write, iw);
                            _mm256_maskstore_epi32(
                                (c.water_mat as *mut i32).add(row + o),
                                write,
                                _mm256_or_si256(sky, tag),
                            );
                        } else {
                            wrote = true;
                            let mat =
                                _mm256_or_si256(sky, _mm256_slli_epi32::<8>(clamp(at!(6, dbw))));
                            _mm256_maskstore_epi32(cp.add(o), write, _mm256_or_si256(texel, tag));
                            _mm256_maskstore_ps(dp.add(o), write, iw);
                            _mm256_maskstore_epi32(
                                (c.mat as *mut i32).add(row + o),
                                write,
                                _mm256_or_si256(mat, own),
                            );
                        }
                        continue;
                    }
                    let fog = _mm256_cvttps_epi32(_mm256_min_ps(
                        _mm256_max_ps(_mm256_mul_ps(_mm256_sub_ps(z, fog_start), fog_scale), zero),
                        f256,
                    ));
                    let inv = _mm256_sub_epi32(i256, fog);
                    let clamp = |v: __m256| {
                        _mm256_min_epi32(_mm256_max_epi32(_mm256_cvttps_epi32(v), i0), i255)
                    };
                    let (sky, blk) = (clamp(at!(5, dsw)), clamp(at!(6, dbw)));
                    let s2 = _mm256_srli_epi32::<8>(_mm256_mullo_epi32(sky, sky));
                    // (Lanes that do not write are 0, also past the end of the row.)
                    let below = if MODE == WATER {
                        _mm256_maskload_epi32(cp.add(o), write)
                    } else {
                        i0
                    };
                    let mut rgb = i0;
                    for k in 0..3 {
                        let sh = _mm_cvtsi32_si128(16 - 8 * k as i32);
                        let lit = _mm256_add_epi32(
                            _mm256_add_epi32(
                                _mm256_mullo_epi32(sun[k], s2),
                                _mm256_mullo_epi32(skyc[k], sky),
                            ),
                            _mm256_mullo_epi32(lamp[k], blk),
                        );
                        // What shines is its texture, unlit: the light is pinned to 1.
                        let mul = _mm256_max_epi32(
                            _mm256_min_epi32(
                                _mm256_srli_epi32::<8>(_mm256_mullo_epi32(
                                    _mm256_srli_epi32::<8>(lit),
                                    shade,
                                )),
                                cap,
                            ),
                            floor,
                        );
                        let tc = _mm256_and_si256(_mm256_srl_epi32(texel, sh), i255);
                        let col = _mm256_min_epi32(
                            _mm256_srli_epi32::<8>(_mm256_mullo_epi32(tc, mul)),
                            i255,
                        );
                        let out = _mm256_srli_epi32::<8>(_mm256_add_epi32(
                            _mm256_mullo_epi32(col, inv),
                            _mm256_mullo_epi32(fogc[k], fog),
                        ));
                        let out = if MODE == WATER {
                            let under = _mm256_and_si256(_mm256_srl_epi32(below, sh), i255);
                            _mm256_srli_epi32::<8>(_mm256_add_epi32(
                                _mm256_mullo_epi32(out, alpha),
                                _mm256_mullo_epi32(under, keep),
                            ))
                        } else {
                            out
                        };
                        rgb = _mm256_or_si256(rgb, _mm256_sll_epi32(out, sh));
                    }
                    _mm256_maskstore_epi32(cp.add(o), write, rgb);
                    if MODE == OPAQUE {
                        wrote = true;
                        _mm256_maskstore_ps(dp.add(o), write, iw);
                    }
                }
            }
            if wrote {
                for ty in ty0..=ty1 {
                    c.tile_dirty
                        .add((ty * tiles_x + tx0) as usize)
                        .write_bytes(1, (tx1 - tx0 + 1) as usize);
                }
            }
        }
    }
}
