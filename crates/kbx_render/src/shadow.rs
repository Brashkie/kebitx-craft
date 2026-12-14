//! Shadow map: quads seen from the sun, AVX2. The view is parallel, so a
//! quad is a parallelogram whose height towards the sun changes linearly: no
//! perspective, no triangles, only rows of "keep the higher".
//!
//! Rust won language-competition round 14 (C was 6-7% behind, Zig 37-55%).

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

use kbx_voxel::Quad;

/// The map and a section of terrain.
#[derive(Clone)]
pub struct Caster<'a> {
    /// Position -> texel column, texel row, height (4th: constant).
    pub su: [f32; 4],
    pub sv: [f32; 4],
    pub sh: [f32; 4],
    /// Change of height per texel (column, row) on planes across each axis.
    pub grad: [[f32; 2]; 3],
    /// The section, in the same space the rows above start from.
    pub origin: [f32; 3],
    pub scale: f32,
    /// 1 for the blocks light goes through.
    pub see_through: &'a [u8; 256],
    /// `n * n` heights.
    pub map: *mut f32,
    pub n: i32,
    /// Rows this call may write.
    pub y0: i32,
    pub y1: i32,
}

/// Draws the faces of `quads` that look at the light.
///
/// # Safety
/// AVX2 and SSE4.1; rows `y0..y1` of the map valid and only ours.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
pub unsafe fn cast(c: &Caster, quads: &[Quad]) {
    for q in quads {
        let axis = (q.face / 2) as usize % 3;
        let (ua, va) = ([1, 2, 0][axis], [2, 0, 1][axis]);
        if (c.sh[axis] > 0.0) == (q.face & 1 == 1) || c.see_through[q.block as usize] != 0 {
            continue;
        }
        let p: [f32; 3] =
            std::array::from_fn(|a| c.origin[a] + [q.x, q.y, q.z][a] as f32 * c.scale);
        let (w, h) = (q.w as f32 * c.scale, q.h as f32 * c.scale);
        // SAFETY: as the caller promised.
        unsafe {
            parallelogram(
                c,
                c.place(p),
                [c.su[ua] * w, c.sv[ua] * w],
                [c.su[va] * h, c.sv[va] * h],
                c.grad[axis],
            )
        };
    }
}

/// Texels (column, row) a quad with these corners touches, a little wider:
/// first and last of each, clipped to the map. `None` if it is outside.
pub fn bounds(c: &Caster, corners: impl Iterator<Item = [f32; 3]>) -> Option<[usize; 4]> {
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in corners {
        let [u, v, _] = c.place(p);
        (lo, hi) = ([lo[0].min(u), lo[1].min(v)], [hi[0].max(u), hi[1].max(v)]);
    }
    let last = (c.n - 1) as f32;
    let seen = lo.iter().all(|&v| v < last) && hi.iter().all(|&v| v > 0.0);
    seen.then(|| {
        [lo[0] - 1.0, hi[0] + 1.0, lo[1] - 1.0, hi[1] + 1.0].map(|v| v.clamp(0.0, last) as usize)
    })
}

/// Draws a free quad (its corners in order) if it looks at the light.
///
/// # Safety
/// As `cast`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
pub unsafe fn cast_free(c: &Caster, p: &[[f32; 3]; 4]) {
    let edge = |k: usize| -> [f32; 3] { std::array::from_fn(|a| p[k][a] - p[0][a]) };
    let along = |m: &[f32; 4], e: [f32; 3]| m[0] * e[0] + m[1] * e[1] + m[2] * e[2];
    let (a, b) = (edge(1), edge(3));
    let (u1, v1, h1) = (along(&c.su, a), along(&c.sv, a), along(&c.sh, a));
    let (u2, v2, h2) = (along(&c.su, b), along(&c.sv, b), along(&c.sh, b));
    // Seen from the light the corners turn one way on the faces it reaches.
    let det = u1 * v2 - u2 * v1;
    if det < 1e-3 {
        return;
    }
    let grad = [(h1 * v2 - h2 * v1) / det, (u1 * h2 - u2 * h1) / det];
    // SAFETY: as the caller promised.
    unsafe { parallelogram(c, c.place(p[0]), [u1, v1], [u2, v2], grad) };
}

/// Other CPUs: Vivid, which casts the shadows, needs AVX2 and never runs
/// there.
#[cfg(not(target_arch = "x86_64"))]
pub unsafe fn cast(_: &Caster, _: &[Quad]) {
    unreachable!("shadows need AVX2")
}
#[cfg(not(target_arch = "x86_64"))]
pub unsafe fn cast_free(_: &Caster, _: &[[f32; 3]; 4]) {
    unreachable!("shadows need AVX2")
}

impl Caster<'_> {
    /// Texel column, row and height of a point.
    fn place(&self, p: [f32; 3]) -> [f32; 3] {
        [&self.su, &self.sv, &self.sh].map(|m| p[0] * m[0] + p[1] * m[1] + p[2] * m[2] + m[3])
    }
}

/// Keeps the higher of the map and the parallelogram with a corner at `at`
/// (column, row, height) and these edges; its height changes by `grad` per
/// texel.
///
/// # Safety
/// As `cast`.
#[cfg(target_arch = "x86_64")]
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn parallelogram(
    c: &Caster,
    [u0, v0, h0]: [f32; 3],
    [mut u1, mut v1]: [f32; 2],
    [mut u2, mut v2]: [f32; 2],
    [gu, gv]: [f32; 2],
) {
    let lanes = _mm256_setr_ps(0.5, 1.5, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5);
    let ids = _mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7);
    let eight = _mm256_set1_ps(8.0);
    let last = (c.n - 1) as f32;
    // One instruction each, unlike the methods of f32 on older baselines.
    let floor = |v: f32| _mm_cvtss_f32(_mm_floor_ss(_mm_set_ss(v), _mm_set_ss(v)));
    let ceil = |v: f32| _mm_cvtss_f32(_mm_ceil_ss(_mm_set_ss(v), _mm_set_ss(v)));
    let min = |a: f32, b: f32| if a < b { a } else { b };
    let max = |a: f32, b: f32| if a > b { a } else { b };
    if v1.abs() > v2.abs() {
        std::mem::swap(&mut u1, &mut u2);
        std::mem::swap(&mut v1, &mut v2);
    }
    if v2.abs() < 1e-6 {
        return; // seen edge-on
    }
    let (top, bottom) = (
        v0 + min(v1, 0.0) + min(v2, 0.0),
        v0 + max(v1, 0.0) + max(v2, 0.0),
    );
    let (first, end) = (
        max(ceil(top - 0.5), c.y0 as f32),
        min(floor(bottom - 0.5), (c.y1 - 1) as f32),
    );
    if first > end {
        return;
    }
    // A point is p0 + a e1 + b e2; on a row, b follows from a.
    let slope = u2 / v2;
    let k = u1 - slope * v1;
    let flat = h0 - gu * u0 - gv * v0;
    let step = _mm256_set1_ps(gu);
    for y in first as i32..=end as i32 {
        let row = y as f32 + 0.5;
        let r = row - v0;
        let (mut a0, mut a1) = (0.0f32, 1.0f32);
        if v1.abs() > 1e-6 {
            let (e0, e1) = (r / v1, (r - v2) / v1);
            a0 = max(a0, min(e0, e1));
            a1 = min(a1, max(e0, e1));
            if a0 > a1 {
                continue;
            }
        }
        let (x0, x1) = (u0 + slope * r + k * a0, u0 + slope * r + k * a1);
        // A little wider than exact: no light through the joints.
        let (lo, hi) = (
            max(ceil(min(x0, x1) - 0.52), 0.0),
            min(floor(max(x0, x1) - 0.48), last),
        );
        if lo > hi {
            continue;
        }
        let height = _mm256_set1_ps(flat + gv * row);
        let mut left = hi as i32 - lo as i32 + 1;
        let mut x = _mm256_add_ps(_mm256_set1_ps(lo), lanes);
        // SAFETY: `lo..=hi` is inside the row, and the row is ours.
        unsafe {
            let mut m = c.map.add(y as usize * c.n as usize + lo as usize);
            while left >= 8 {
                _mm256_storeu_ps(
                    m,
                    _mm256_max_ps(
                        _mm256_loadu_ps(m),
                        _mm256_add_ps(height, _mm256_mul_ps(x, step)),
                    ),
                );
                x = _mm256_add_ps(x, eight);
                m = m.add(8);
                left -= 8;
            }
            if left > 0 {
                let live = _mm256_cmpgt_epi32(_mm256_set1_epi32(left), ids);
                _mm256_maskstore_ps(
                    m,
                    live,
                    _mm256_max_ps(
                        _mm256_maskload_ps(m, live),
                        _mm256_add_ps(height, _mm256_mul_ps(x, step)),
                    ),
                );
            }
        }
    }
}
