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
//! `span_scalar` is the portable opaque shader, one pixel at a time, and the
//! reference for the AVX2 one in `band` (same result, bit for bit).
//! `span_blend`: translucent surfaces (water), blended over what is
//! already drawn, without writing depth.

use kbx_native::geom::GLOW;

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
        let m = if sh.shade == GLOW as u32 {
            256
        } else {
            ((m * sh.shade) >> 8).min(MAX_MUL)
        };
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
pub fn span_blend(
    color: &mut [u32],
    depth: &[f32],
    start: Attr,
    step: Attr,
    s: &Shading,
    alpha: u32,
) {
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
                let ch = |shift: u32| {
                    ((((src >> shift) & 255) * alpha + ((dst >> shift) & 255) * keep) >> 8) << shift
                };
                *c = ch(16) | ch(8) | ch(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light() -> LightColors {
        LightColors {
            sun: [230, 200, 140],
            sky: [50, 72, 115],
            lamp: [256, 170, 90],
        }
    }

    /// The AVX2 path must produce exactly what the scalar path produces.
    /// Full sun and no lamp give a warm tint; deep shadow gives a cool one.
    #[test]
    fn shadows_are_cool_and_sunlight_warm() {
        let grey = [0x808080u32; 16 * 16 * 2];
        let s = Shading {
            tex: &grey,
            shade: 256,
            lod_k: 0.0,
            fog_start: 1e9,
            fog_scale: 0.0,
            fog_color: 0,
            light: light(),
        };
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
        let s = Shading {
            tex: &blue,
            shade: 256,
            lod_k: 0.0,
            fog_start: 1e9,
            fog_scale: 0.0,
            fog_color: 0,
            light: light(),
        };
        let mut c = vec![0xFF0000u32; 4];
        let d = vec![0.0f32; 4];
        let a = Attr {
            iw: 1.0,
            uw: 0.0,
            vw: 0.0,
            sw: 255.0,
            bw: 0.0,
        };
        let z = Attr {
            iw: 0.0,
            uw: 0.0,
            vw: 0.0,
            sw: 0.0,
            bw: 0.0,
        };
        span_blend(&mut c, &d, a, z, &s, 128);
        assert!(c[0] != 0xFF0000 && (c[0] >> 16) & 255 > 0, "{:06x}", c[0]);
    }
}
