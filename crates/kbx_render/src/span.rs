//! Span (row segment) shading: the innermost loop of the rasterizer.
//!
//! Per pixel: depth test, perspective-correct UV and light, per-pixel mip
//! level selection, texture fetch, alpha test, directional shade, light,
//! fog, and writes.
//!
//! Two implementations with the same result:
//! - `span_scalar`: portable, one pixel at a time.
//! - `span_avx2`: 8 pixels per iteration with AVX2 (masked loads/stores,
//!   hardware gather for the texture fetch). Selected at run time.

use crate::texture::{MIP_OFFSET, TRANSPARENT};

/// Interpolated attributes, all divided by w (linear in screen space).
#[derive(Clone, Copy)]
pub struct Attr {
    pub iw: f32,
    pub uw: f32,
    pub vw: f32,
    pub lw: f32,
}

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
}

/// floor(log2(x)) clamped to the mip range, read from the float exponent.
#[inline(always)]
fn mip_level(x: f32) -> u32 {
    let e = ((x.to_bits() >> 23) & 0xFF) as i32 - 127;
    e.clamp(0, 4) as u32
}

#[inline(always)]
fn shade_fog(texel: u32, shade: u32, fog: u32, fog_color: u32) -> u32 {
    let inv = 256 - fog;
    let ch = |shift: u32| {
        let c = (((texel >> shift) & 255) * shade) >> 8;
        let f = (fog_color >> shift) & 255;
        ((c * inv + f * fog) >> 8) << shift
    };
    ch(16) | ch(8) | ch(0)
}

pub fn span_scalar(color: &mut [u32], depth: &mut [f32], start: Attr, step: Attr, s: &Shading) {
    // Attributes are evaluated as start + k * step (not accumulated) so the
    // SIMD path, which does the same per lane, gives bit-identical results.
    for (k, (c, d)) in color.iter_mut().zip(depth.iter_mut()).enumerate() {
        let kf = k as f32;
        let iw = start.iw + kf * step.iw;
        if iw > *d {
            let (uw, vw, lw) = (start.uw + kf * step.uw, start.vw + kf * step.vw, start.lw + kf * step.lw);
            let z = 1.0 / iw;
            let lod = mip_level(z * s.lod_k);
            let size_log = 4 - lod;
            let m = (1u32 << size_log) - 1;
            let tu = ((uw * z) as i32 as u32 >> lod) & m;
            let tv = ((vw * z) as i32 as u32 >> lod) & m;
            let texel = s.tex[MIP_OFFSET[lod as usize] + ((tv << size_log) | tu) as usize];
            if texel != TRANSPARENT {
                *d = iw;
                let fog = ((z - s.fog_start) * s.fog_scale).clamp(0.0, 256.0) as u32;
                let light = ((lw * z) as i32).clamp(0, 255) as u32;
                *c = shade_fog(texel, (s.shade * light) >> 8, fog, s.fog_color);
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
        let (s_iw, s_uw, s_vw, s_lw) = (
            _mm256_set1_ps(start.iw),
            _mm256_set1_ps(start.uw),
            _mm256_set1_ps(start.vw),
            _mm256_set1_ps(start.lw),
        );
        let (d_iw, d_uw, d_vw, d_lw) = (
            _mm256_set1_ps(step.iw),
            _mm256_set1_ps(step.uw),
            _mm256_set1_ps(step.vw),
            _mm256_set1_ps(step.lw),
        );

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
        let fog_r = _mm256_set1_epi32(((s.fog_color >> 16) & 255) as i32);
        let fog_g = _mm256_set1_epi32(((s.fog_color >> 8) & 255) as i32);
        let fog_b = _mm256_set1_epi32((s.fog_color & 255) as i32);
        let tex = s.tex.as_ptr() as *const i32;
        let cptr = color.as_mut_ptr() as *mut i32;
        let dptr = depth.as_mut_ptr();

        let mut i = 0;
        while i < n {
            // Lanes past the end of the span are masked off.
            // Same formula as the scalar path: start + k * step (mul, then add).
            let kf = _mm256_add_ps(lanes_f, _mm256_set1_ps(i as f32));
            let iw = _mm256_add_ps(s_iw, _mm256_mul_ps(kf, d_iw));
            let uw = _mm256_add_ps(s_uw, _mm256_mul_ps(kf, d_uw));
            let vw = _mm256_add_ps(s_vw, _mm256_mul_ps(kf, d_vw));
            let lw = _mm256_add_ps(s_lw, _mm256_mul_ps(kf, d_lw));
            let live = _mm256_cmpgt_epi32(_mm256_set1_epi32((n - i) as i32), lanes_i);
            let d = _mm256_maskload_ps(dptr.add(i), live);
            let pass = _mm256_and_si256(_mm256_castps_si256(_mm256_cmp_ps::<_CMP_GT_OQ>(iw, d)), live);
            if _mm256_movemask_ps(_mm256_castsi256_ps(pass)) != 0 {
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
                    let light = _mm256_min_epi32(_mm256_max_epi32(_mm256_cvttps_epi32(_mm256_mul_ps(lw, z)), i0), i255);
                    let sh = _mm256_srli_epi32::<8>(_mm256_mullo_epi32(shade, light));

                    let r = _mm256_srli_epi32::<8>(_mm256_mullo_epi32(
                        _mm256_and_si256(_mm256_srli_epi32::<16>(texel), i255),
                        sh,
                    ));
                    let g = _mm256_srli_epi32::<8>(_mm256_mullo_epi32(
                        _mm256_and_si256(_mm256_srli_epi32::<8>(texel), i255),
                        sh,
                    ));
                    let b = _mm256_srli_epi32::<8>(_mm256_mullo_epi32(_mm256_and_si256(texel, i255), sh));
                    let r = _mm256_srli_epi32::<8>(_mm256_add_epi32(_mm256_mullo_epi32(r, inv), _mm256_mullo_epi32(fog_r, fog)));
                    let g = _mm256_srli_epi32::<8>(_mm256_add_epi32(_mm256_mullo_epi32(g, inv), _mm256_mullo_epi32(fog_g, fog)));
                    let b = _mm256_srli_epi32::<8>(_mm256_add_epi32(_mm256_mullo_epi32(b, inv), _mm256_mullo_epi32(fog_b, fog)));
                    let rgb = _mm256_or_si256(
                        _mm256_or_si256(_mm256_slli_epi32::<16>(r), _mm256_slli_epi32::<8>(g)),
                        b,
                    );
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
            let s = Shading { tex, shade: 208, lod_k, fog_start: 20.0, fog_scale: 4.0, fog_color: 0x405060 };
            let start = Attr { iw: 0.5, uw: 3.0, vw: 9.0, lw: 120.0 };
            let step = Attr { iw: -0.004, uw: 0.37, vw: -0.11, lw: 0.9 };
            let (mut c1, mut d1) = (vec![0x123456u32; len], vec![0.1f32; len]);
            d1[len / 2] = 10.0; // one pixel already covered by something nearer
            let (mut c2, mut d2) = (c1.clone(), d1.clone());
            span_scalar(&mut c1, &mut d1, start, step, &s);
            unsafe { span_avx2(&mut c2, &mut d2, start, step, &s) };
            assert_eq!(d1, d2, "depth differs (lod_k {lod_k}, len {len})");
            assert_eq!(c1, c2, "colour differs (lod_k {lod_k}, len {len})");
        }
    }
}
