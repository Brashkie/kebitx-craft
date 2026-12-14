//! Occlusion: skipping whole sections hidden behind nearer terrain, before
//! transforming their quads.
//!
//! What was hidden in the last frame is postponed. When a screen band has
//! drawn everything else, it tests the boxes of the postponed items against
//! its own coarse depths (`band`): almost always they are still hidden and the
//! band is finished. If one is not, only the bands it shows in wait for a
//! second, small pass. The test uses the depths of this very frame, so
//! nothing visible is ever missing.

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

use kbx_math::Vec3;

#[cfg(target_arch = "x86_64")]
use crate::raster::{NEAR, TILE, View};

/// A box on the screen: the 8x8 tiles it may cover (inclusive) and a bound
/// of its nearest 1/z.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxRect {
    pub nearest: f32,
    pub tx0: u16,
    pub tx1: u16,
    pub ty0: u16,
    pub ty1: u16,
}

/// The tiles each box (min, max) may cover and its nearest 1/z: its 8
/// corners in one register. Rust kept this path in language-competition
/// round 11 (ASM was 6-8% behind, C 13%, Zig x2.5).
///
/// # Safety
/// The CPU must support AVX2.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
pub unsafe fn box_rects(
    v: &View,
    boxes: impl Iterator<Item = (Vec3, Vec3)>,
    out: &mut Vec<BoxRect>,
) {
    let all = |v: f32| _mm256_set1_ps(v);
    let [r, u, f] = [v.r, v.u, v.f].map(|a| [all(a.x), all(a.y), all(a.z)]);
    let (pos, fpx, cx, cy) = (
        [all(v.pos.x), all(v.pos.y), all(v.pos.z)],
        all(v.fpx),
        all(v.cx),
        all(v.cy),
    );
    let last = _mm_setr_ps(v.w - 1.0, v.w - 1.0, v.h - 1.0, v.h - 1.0);
    // Screen coordinates to tiles, clamped to the screen.
    let tiles = |t: __m128| -> [u16; 4] {
        let t = _mm_min_ps(_mm_max_ps(t, _mm_setzero_ps()), last);
        let t = _mm_srli_epi32::<{ TILE.ilog2() as i32 }>(_mm_cvttps_epi32(t));
        let t = _mm_cvtsi128_si64(_mm_packus_epi32(t, t)) as u64;
        [
            t as u16,
            (t >> 16) as u16,
            (t >> 32) as u16,
            (t >> 48) as u16,
        ]
    };
    for (lo, hi) in boxes {
        let dx = _mm256_sub_ps(_mm256_blend_ps::<0xAA>(all(lo.x), all(hi.x)), pos[0]);
        let dy = _mm256_sub_ps(_mm256_blend_ps::<0xCC>(all(lo.y), all(hi.y)), pos[1]);
        let dz = _mm256_sub_ps(_mm256_blend_ps::<0xF0>(all(lo.z), all(hi.z)), pos[2]);
        let dot = |a: &[__m256; 3]| {
            _mm256_add_ps(
                _mm256_add_ps(_mm256_mul_ps(dx, a[0]), _mm256_mul_ps(dy, a[1])),
                _mm256_mul_ps(dz, a[2]),
            )
        };
        let z = dot(&f);
        let q = _mm_min_ps(_mm256_castps256_ps128(z), _mm256_extractf128_ps::<1>(z));
        let q = _mm_min_ps(q, _mm_movehl_ps(q, q));
        let nearest = _mm_cvtss_f32(_mm_min_ss(q, _mm_movehdup_ps(q)));
        if nearest < NEAR {
            // Around the camera: everywhere, and in front of everything.
            let [_, tx1, _, ty1] = tiles(last);
            out.push(BoxRect {
                nearest: f32::INFINITY,
                tx0: 0,
                tx1,
                ty0: 0,
                ty1,
            });
            continue;
        }
        let k = _mm256_div_ps(fpx, z);
        let sx = _mm256_add_ps(cx, _mm256_mul_ps(dot(&r), k));
        let sy = _mm256_sub_ps(cy, _mm256_mul_ps(dot(&u), k));
        // Least and greatest of x and y, both at once.
        let (a, b) = (_mm256_unpacklo_ps(sx, sy), _mm256_unpackhi_ps(sx, sy));
        let (least, most) = (_mm256_min_ps(a, b), _mm256_max_ps(a, b));
        let least = _mm_min_ps(
            _mm256_castps256_ps128(least),
            _mm256_extractf128_ps::<1>(least),
        );
        let most = _mm_max_ps(
            _mm256_castps256_ps128(most),
            _mm256_extractf128_ps::<1>(most),
        );
        let (least, most) = (
            _mm_min_ps(least, _mm_movehl_ps(least, least)),
            _mm_max_ps(most, _mm_movehl_ps(most, most)),
        );
        // A pixel and 0.1% of margin for rounding.
        let [tx0, tx1, ty0, ty1] = tiles(_mm_add_ps(
            _mm_unpacklo_ps(least, most),
            _mm_setr_ps(-1.0, 1.0, -1.0, 1.0),
        ));
        out.push(BoxRect {
            nearest: 1.001 / nearest,
            tx0,
            tx1,
            ty0,
            ty1,
        });
    }
}

/// Which items were hidden when last looked at: a byte per 16^3 section, in
/// a window of 128 x 8 x 128 that repeats (wider than any view). It is only
/// a guess of what to postpone, never the reason an item is not drawn.
/// 1 = hidden; below zero = it was, and then showed: not trusted until it
/// has been hidden for that many frames.
pub struct HiddenSet(Vec<i8>);

impl HiddenSet {
    pub fn new() -> HiddenSet {
        HiddenSet(vec![0; 128 * 128 * 8])
    }

    fn at(&mut self, origin: Vec3) -> &mut i8 {
        let cell = |v: f32, n: i32| (v as i32 >> 4 & (n - 1)) as usize;
        &mut self.0[(cell(origin.z, 128) * 128 + cell(origin.x, 128)) * 8 + cell(origin.y, 8)]
    }

    pub fn contains(&mut self, origin: Vec3) -> bool {
        *self.at(origin) > 0
    }

    pub fn was_hidden(&mut self, origin: Vec3) {
        let s = self.at(origin);
        *s = (*s + 1).min(1);
    }

    pub fn was_seen(&mut self, origin: Vec3) {
        let s = self.at(origin);
        *s = (*s).min(0);
    }

    pub fn was_wrong(&mut self, origin: Vec3) {
        *self.at(origin) = -30;
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::*;
    use crate::raster::{Camera, Renderer};

    /// Every point of a box falls in its tiles, and none is nearer.
    #[test]
    fn boxes_cover_their_points() {
        if !Renderer::simd_supported() {
            return;
        }
        let mut near = 0;
        for k in 0..60 {
            let cam = Camera {
                pos: Vec3::new(3.0, 60.0 + k as f32, 5.0),
                yaw: k as f32 * 0.5,
                pitch: (k % 7) as f32 * 0.3 - 0.9,
                fov_y: 1.2,
            };
            let v = View::new(&cam, 333, 187);
            let boxes: Vec<(Vec3, Vec3)> = (0..216)
                .map(|i| {
                    Vec3::new(
                        (i % 6 - 3) as f32,
                        (i / 6 % 6 + 1) as f32,
                        (i / 36 - 3) as f32,
                    ) * 16.0
                })
                .map(|min| (min, min + Vec3::new(16.0, 16.0, 16.0)))
                .collect();
            let mut rects = Vec::new();
            // SAFETY: AVX2 was checked.
            unsafe { box_rects(&v, boxes.iter().copied(), &mut rects) };
            assert_eq!(rects.len(), boxes.len());
            for ((lo, hi), r) in boxes.iter().zip(&rects) {
                near += (r.nearest == f32::INFINITY) as usize;
                for i in 0..125 {
                    let t = Vec3::new((i % 5) as f32, (i / 5 % 5) as f32, (i / 25) as f32) * 0.25;
                    let d = Vec3::new(
                        lo.x + (hi.x - lo.x) * t.x,
                        lo.y + (hi.y - lo.y) * t.y,
                        lo.z + (hi.z - lo.z) * t.z,
                    ) - v.pos;
                    let z = d.dot(v.f);
                    let (x, y) = (v.cx + d.dot(v.r) * v.fpx / z, v.cy - d.dot(v.u) * v.fpx / z);
                    if z < NEAR || x < 0.0 || y < 0.0 || x >= v.w || y >= v.h {
                        continue;
                    }
                    let (tx, ty) = (x as u16 / 8, y as u16 / 8);
                    assert!(
                        1.0 / z <= r.nearest
                            && (r.tx0..=r.tx1).contains(&tx)
                            && (r.ty0..=r.ty1).contains(&ty),
                        "{lo:?} {r:?}"
                    );
                }
            }
        }
        assert!(near > 0, "no box around the camera");
    }
}
