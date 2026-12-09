//! Span (row segment) shading: the innermost loop of the rasterizer.
//!
//! Per pixel: depth test, perspective-correct UV and light, per-pixel mip
//! level selection, texture fetch, alpha test, **coloured lighting**, fog,
//! and writes.
//!
//! Coloured lighting (Kebitx look): three light colours per channel,
//!   mul = (sun * sky^2 + skylight * sky + lamp * block) >> 8, times face shade
//! so fully lit surfaces take the warm sun colour while shadows and corners
//! (low sky light) fall to the cool sky colour, and lamps add warm light.
//!
//! Two implementations of the opaque shader with the same result:
//! - `span_scalar`: portable, one pixel at a time.
//! - `span_avx2`: 8 pixels per iteration with AVX2 (masked loads/stores,
//!   hardware gather for the texture fetch). Selected at run time.
//! Plus `span_blend`: translucent surfaces (water), blended over what is
//! already drawn, without writing depth.

use crate::texture::{MIP_OFFSET, TRANSPARENT};

/// Interpolated attributes, all divided by w (linear in screen space).
#[derive(Clone, Copy)]
pub struct Attr {
    pub iw: f32,
    pub uw: f32,
    pub vw: f32,
    /// Sky light, 0..=255.
    pub sw: f32,
    /// Block (lamp) light, 0..=255.
    pub bw: f32,
}

/// Light colours per channel (r, g, b), each 0..=256.
#[derive(Clone, Copy, Debug)]
pub struct LightColors {
    /// Direct sunlight: weighted by sky light squared (only fully lit areas).
    pub sun: [u32; 3],
    /// Ambient skylight: weighted by sky light (dominates in shadows).
    pub sky: [u32; 3],
    /// Lamps: weighted by block light.
    pub lamp: [u32; 3],
}

/// Upper bound of the light multiplier (a little over-bright is allowed).
pub const MAX_MUL: u32 = 320;

pub struct Shading<'a> {
    /// The triangle's texture with its full mip chain (`TEX_STRIDE` texels).
    pub tex: &'a [u32],
    /// Directional face shade, 0..=256.
    pub shade: u32,
    /// Texels per pixel at view depth 1 (0 disables mipmapping).
    pub lod_k: f32,
    pub fog_start: f32,
    pub fog_scale: f32,
    pub fog_color: u32,
    pub light: LightColors,
}

/// floor(log2(x)) clamped to the mip range, read from the float exponent.
#[inline(always)]
fn mip_level(x: f32) -> u32 {
    let e = ((x.to_bits() >> 23) & 0xFF) as i32 - 127;
    e.clamp(0, 4) as u32
}

/// Lit, fogged colour of one texel (`s`, `b`: sky and block light 0..=255).
#[inline(always)]
fn shade_pixel(texel: u32, s: u32, b: u32, fog: u32, sh: &Shading) -> u32 {
    let s2 = (s * s) >> 8;
    let inv = 256 - fog;
    let l = &sh.light;
    let ch = |k: usize, shift: u32| {
        let m = (l.sun[k] * s2 + l.sky[k] * s + l.lamp[k] * b) >> 8;
        let m = ((m * sh.shade) >> 8).min(MAX_MUL);
        let c = ((((texel >> shift) & 255) * m) >> 8).min(255);
        let f = (sh.fog_color >> shift) & 255;
        ((c * inv + f * fog) >> 8) << shift
    };
    ch(0, 16) | ch(1, 8) | ch(2, 0)
}

/// Texel lookup shared by both shaders: mip level from depth, wrapped UV.
#[inline(always)]
fn sample(sh: &Shading, z: f32, uw: f32, vw: f32) -> u32 {
    let lod = mip_level(z * sh.lod_k);
    let size_log = 4 - lod;
    let m = (1u32 << size_log) - 1;
    let tu = ((uw * z) as i32 as u32 >> lod) & m;
    let tv = ((vw * z) as i32 as u32 >> lod) & m;
    sh.tex[MIP_OFFSET[lod as usize] + ((tv << size_log) | tu) as usize]
}

#[inline(always)]
fn fog_of(sh: &Shading, z: f32) -> u32 {
    ((z - sh.fog_start) * sh.fog_scale).clamp(0.0, 256.0) as u32
}

pub fn span_scalar(color: &mut [u32], depth: &mut [f32], start: Attr, step: Attr, s: &Shading) {
    // Attributes are evaluated as start + k * step (not accumulated) so the
    // SIMD path, which does the same per lane, gives bit-identical results.
    for (k, (c, d)) in color.iter_mut().zip(depth.iter_mut()).enumerate() {
        let kf = k as f32;
        let iw = start.iw + kf * step.iw;
        if iw > *d {
            let (uw, vw) = (start.uw + kf * step.uw, start.vw + kf * step.vw);
            let (sw, bw) = (start.sw + kf * step.sw, start.bw + kf * step.bw);
            let z = 1.0 / iw;
            let texel = sample(s, z, uw, vw);
            if texel != TRANSPARENT {
                *d = iw;
                let sky = ((sw * z) as i32).clamp(0, 255) as u32;
                let blk = ((bw * z) as i32).clamp(0, 255) as u32;
                *c = shade_pixel(texel, sky, blk, fog_of(s, z), s);
            }
        }
    }
}

/// Translucent span (water): blends `alpha`/256 of the lit texel over the
/// existing colour where it is in front, and leaves depth untouched so what
/// is behind stays visible.
pub fn span_blend(color: &mut [u32], depth: &[f32], start: Attr, step: Attr, s: &Shading, alpha: u32) {
    let keep = 256 - alpha;
    for (k, (c, d)) in color.iter_mut().zip(depth.iter()).enumerate() {
        let kf = k as f32;
        let iw = start.iw + kf * step.iw;
        if iw > *d {
            let (uw, vw) = (start.uw + kf * step.uw, start.vw + kf * step.vw);
            let (sw, bw) = (start.sw + kf * step.sw, start.bw + kf * step.bw);
            let z = 1.0 / iw;
            let texel = sample(s, z, uw, vw);
            if texel != TRANSPARENT {
                let sky = ((sw * z) as i32).clamp(0, 255) as u32;
                let blk = ((bw * z) as i32).clamp(0, 255) as u32;
                let src = shade_pixel(texel, sky, blk, fog_of(s, z), s);
                let dst = *c;
                let ch = |shift: u32| ((((src >> shift) & 255) * alpha + ((dst >> shift) & 255) * keep) >> 8) << shift;
                *c = ch(16) | ch(8) | ch(0);
            }
        }
    }
}

/// # Safety
/// The CPU must support AVX2 and FMA, and `color.len() == depth.len()`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
pub unsafe fn span_avx2(color: &mut [u32], depth: &mut [f32], start: Attr, step: Attr, s: &Shading) {
    use std::arch::x86_64::*;
    let n = color.len();
    debug_assert_eq!(n, depth.len());
    unsafe {
        let lanes_f = _mm256_setr_ps(0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0);
        let lanes_i = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
        let st = [start.iw, start.uw, start.vw, start.sw, start.bw].map(|v| _mm256_set1_ps(v));
        let dt = [step.iw, step.uw, step.vw, step.sw, step.bw].map(|v| _mm256_set1_ps(v));

        let one = _mm256_set1_ps(1.0);
        let zero_ps = _mm256_setzero_ps();
        let f256 = _mm256_set1_ps(256.0);
        let lod_k = _mm256_set1_ps(s.lod_k);
        let fog_start = _mm256_set1_ps(s.fog_start);
        let fog_scale = _mm256_set1_ps(s.fog_scale);
        let i0 = _mm256_setzero_si256();
        let i1 = _mm256_set1_epi32(1);
        let i4 = _mm256_set1_epi32(4);
        let i127 = _mm256_set1_epi32(127);
        let i255 = _mm256_set1_epi32(255);
        let i256 = _mm256_set1_epi32(256);
        let max_mul = _mm256_set1_epi32(MAX_MUL as i32);
        let offsets = _mm256_setr_epi32(
            MIP_OFFSET[0] as i32,
            MIP_OFFSET[1] as i32,
            MIP_OFFSET[2] as i32,
            MIP_OFFSET[3] as i32,
            MIP_OFFSET[4] as i32,
            0,
            0,
            0,
        );
        let transparent = _mm256_set1_epi32(TRANSPARENT as i32);
        let shade = _mm256_set1_epi32(s.shade as i32);
        let l = &s.light;
        let sun = l.sun.map(|v| _mm256_set1_epi32(v as i32));
        let skyc = l.sky.map(|v| _mm256_set1_epi32(v as i32));
        let lamp = l.lamp.map(|v| _mm256_set1_epi32(v as i32));
        let fogc = [16, 8, 0].map(|sh| _mm256_set1_epi32(((s.fog_color >> sh) & 255) as i32));
        let tex = s.tex.as_ptr() as *const i32;
        let cptr = color.as_mut_ptr() as *mut i32;
        let dptr = depth.as_mut_ptr();

        let mut i = 0;
        while i < n {
            // Same formula as the scalar path: start + k * step (mul, then add).
            let kf = _mm256_add_ps(lanes_f, _mm256_set1_ps(i as f32));
            let at = |k: usize| _mm256_add_ps(st[k], _mm256_mul_ps(kf, dt[k]));
            let iw = at(0);
            let live = _mm256_cmpgt_epi32(_mm256_set1_epi32((n - i) as i32), lanes_i);
            let d = _mm256_maskload_ps(dptr.add(i), live);
            let pass = _mm256_and_si256(_mm256_castps_si256(_mm256_cmp_ps::<_CMP_GT_OQ>(iw, d)), live);
            if _mm256_movemask_ps(_mm256_castsi256_ps(pass)) != 0 {
                let (uw, vw, sw, bw) = (at(1), at(2), at(3), at(4));
                let z = _mm256_div_ps(one, iw);

                // Mip level = floor(log2(z * lod_k)) from the exponent bits.
                let e = _mm256_sub_epi32(_mm256_srli_epi32::<23>(_mm256_castps_si256(_mm256_mul_ps(z, lod_k))), i127);
                let lod = _mm256_min_epi32(_mm256_max_epi32(e, i0), i4);
                let size_log = _mm256_sub_epi32(i4, lod);
                let m = _mm256_sub_epi32(_mm256_sllv_epi32(i1, size_log), i1);
                let tu = _mm256_and_si256(_mm256_srlv_epi32(_mm256_cvttps_epi32(_mm256_mul_ps(uw, z)), lod), m);
                let tv = _mm256_and_si256(_mm256_srlv_epi32(_mm256_cvttps_epi32(_mm256_mul_ps(vw, z)), lod), m);
                let idx = _mm256_add_epi32(
                    _mm256_permutevar8x32_epi32(offsets, lod),
                    _mm256_or_si256(_mm256_sllv_epi32(tv, size_log), tu),
                );
                let texel = _mm256_mask_i32gather_epi32::<4>(i0, tex, idx, pass);
                let write = _mm256_andnot_si256(_mm256_cmpeq_epi32(texel, transparent), pass);

                if _mm256_movemask_ps(_mm256_castsi256_ps(write)) != 0 {
                    let fog = _mm256_cvttps_epi32(_mm256_min_ps(
                        _mm256_max_ps(_mm256_mul_ps(_mm256_sub_ps(z, fog_start), fog_scale), zero_ps),
                        f256,
                    ));
                    let inv = _mm256_sub_epi32(i256, fog);
                    let clamp255 = |v: __m256| _mm256_min_epi32(_mm256_max_epi32(_mm256_cvttps_epi32(v), i0), i255);
                    let sky = clamp255(_mm256_mul_ps(sw, z));
                    let blk = clamp255(_mm256_mul_ps(bw, z));
                    let s2 = _mm256_srli_epi32::<8>(_mm256_mullo_epi32(sky, sky));

                    let mut rgb = i0;
                    for (k, shift) in [(0usize, 16i32), (1, 8), (2, 0)] {
                        let lit = _mm256_add_epi32(
                            _mm256_add_epi32(_mm256_mullo_epi32(sun[k], s2), _mm256_mullo_epi32(skyc[k], sky)),
                            _mm256_mullo_epi32(lamp[k], blk),
                        );
                        let mul = _mm256_min_epi32(
                            _mm256_srli_epi32::<8>(_mm256_mullo_epi32(_mm256_srli_epi32::<8>(lit), shade)),
                            max_mul,
                        );
                        let tc = _mm256_and_si256(_mm256_srlv_epi32(texel, _mm256_set1_epi32(shift)), i255);
                        let c = _mm256_min_epi32(_mm256_srli_epi32::<8>(_mm256_mullo_epi32(tc, mul)), i255);
                        let c = _mm256_srli_epi32::<8>(_mm256_add_epi32(
                            _mm256_mullo_epi32(c, inv),
                            _mm256_mullo_epi32(fogc[k], fog),
                        ));
                        rgb = _mm256_or_si256(rgb, _mm256_sllv_epi32(c, _mm256_set1_epi32(shift)));
                    }
                    _mm256_maskstore_epi32(cptr.add(i), write, rgb);
                    _mm256_maskstore_ps(dptr.add(i), write, iw);
                }
            }
            i += 8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texture::{TEX_STRIDE, Textures};

    fn light() -> LightColors {
        LightColors { sun: [230, 200, 140], sky: [50, 72, 115], lamp: [256, 170, 90] }
    }

    /// The AVX2 path must produce exactly what the scalar path produces.
    #[test]
    #[cfg(target_arch = "x86_64")]
    fn avx2_matches_scalar() {
        if !(is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")) {
            return;
        }
        let textures = Textures::generate();
        // Leaves: exercises the alpha test too.
        let tex = &textures.data[Textures::index(kbx_voxel::block::LEAVES, crate::texture::Slot::Side) * TEX_STRIDE..]
            [..TEX_STRIDE];
        for (lod_k, len) in [(0.0, 37), (0.05, 64), (0.4, 13), (3.0, 8), (0.2, 1)] {
            let s = Shading { tex, shade: 208, lod_k, fog_start: 20.0, fog_scale: 4.0, fog_color: 0x405060, light: light() };
            let start = Attr { iw: 0.5, uw: 3.0, vw: 9.0, sw: 120.0, bw: 40.0 };
            let step = Attr { iw: -0.004, uw: 0.37, vw: -0.11, sw: 0.9, bw: -0.3 };
            let (mut c1, mut d1) = (vec![0x123456u32; len], vec![0.1f32; len]);
            d1[len / 2] = 10.0; // one pixel already covered by something nearer
            let (mut c2, mut d2) = (c1.clone(), d1.clone());
            span_scalar(&mut c1, &mut d1, start, step, &s);
            unsafe { span_avx2(&mut c2, &mut d2, start, step, &s) };
            assert_eq!(d1, d2, "depth differs (lod_k {lod_k}, len {len})");
            assert_eq!(c1, c2, "colour differs (lod_k {lod_k}, len {len})");
        }
    }

    /// Full sun and no lamp give a warm tint; deep shadow gives a cool one.
    #[test]
    fn shadows_are_cool_and_sunlight_warm() {
        let grey = [0x808080u32; 16 * 16 * 2];
        let s = Shading { tex: &grey, shade: 256, lod_k: 0.0, fog_start: 1e9, fog_scale: 0.0, fog_color: 0, light: light() };
        let lit = shade_pixel(0x808080, 255, 0, 0, &s);
        let shadow = shade_pixel(0x808080, 60, 0, 0, &s);
        let red_blue = |c: u32| ((c >> 16) & 255, c & 255);
        let (lr, lb) = red_blue(lit);
        let (sr, sb) = red_blue(shadow);
        assert!(lr > lb, "sunlight should be warm: {lit:06x}");
        assert!(sb > sr, "shadow should be cool: {shadow:06x}");
    }

    /// Water blending keeps depth and mixes colours.
    #[test]
    fn blend_mixes_without_writing_depth() {
        let blue = [0x2060C0u32; 512];
        let s = Shading { tex: &blue, shade: 256, lod_k: 0.0, fog_start: 1e9, fog_scale: 0.0, fog_color: 0, light: light() };
        let mut c = vec![0xFF0000u32; 4];
        let d = vec![0.0f32; 4];
        let a = Attr { iw: 1.0, uw: 0.0, vw: 0.0, sw: 255.0, bw: 0.0 };
        let z = Attr { iw: 0.0, uw: 0.0, vw: 0.0, sw: 0.0, bw: 0.0 };
        span_blend(&mut c, &d, a, z, &s, 128);
        assert!(c[0] != 0xFF0000 && (c[0] >> 16) & 255 > 0, "{:06x}", c[0]);
    }
}
