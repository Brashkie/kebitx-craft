//! Clouds kernel, per row. Rust kept it in language-competition round 5
//! (C and Zig were within 5% and were deleted). Colour grading went to C:
//! see `kbx_native::post`.

/// Clouds over the sky pixels (depth 0) of one row. `u, w` are the 16.16
/// fixed-point texel coordinates of the first pixel, `du, dw` the step per
/// pixel, `k` the row strength (0..=256), `cov` the `size * size` coverage
/// map (size a power of two).
#[allow(clippy::too_many_arguments)]
pub fn clouds_row(row: &mut [u32], depth: &[f32], cov: &[u8], size: usize, mut u: i32, mut w: i32, du: i32, dw: i32, k: u32, color: u32) {
    let mask = size - 1;
    let at = |a: usize, b: usize| cov[(b & mask) * size + (a & mask)] as u32;
    let (cr, cg, cb) = (color >> 16 & 255, color >> 8 & 255, color & 255);
    for (p, &d) in row.iter_mut().zip(depth) {
        if d == 0.0 {
            let (iu, iw) = ((u >> 16) as usize, (w >> 16) as usize);
            let (c00, c10, c01, c11) = (at(iu, iw), at(iu + 1, iw), at(iu, iw + 1), at(iu + 1, iw + 1));
            if c00 | c10 | c01 | c11 != 0 {
                let (tu, tw) = ((u >> 8 & 255) as u32, (w >> 8 & 255) as u32);
                let top = c00 * (256 - tu) + c10 * tu;
                let bot = c01 * (256 - tu) + c11 * tu;
                let cover = (top * (256 - tw) + bot * tw) >> 16;
                let a = (cover * k) >> 8;
                let c = *p;
                let mix = |s: u32, to: u32| (((c >> s & 255) * (256 - a) + to * a) >> 8) << s;
                *p = mix(16, cr) | mix(8, cg) | mix(0, cb);
            }
        }
        u = u.wrapping_add(du);
        w = w.wrapping_add(dw);
    }
}
