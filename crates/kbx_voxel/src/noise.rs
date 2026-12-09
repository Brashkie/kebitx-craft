//! Integer hashing for procedural generation (no external crates).
//!
//! The gradient noise itself (2D fBm and 3D noise) lives in Zig:
//! `kbx_native/zig/noise.zig`. Both beat their Rust versions in the
//! language competition (x3.48 and x1.85) with bit-identical output, so the
//! Rust versions were removed. These hashes must stay identical to the ones
//! in the Zig file.

#[inline]
pub fn hash2(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x27D4_EB2D)
        ^ (y as u32).wrapping_mul(0x1656_67B1)
        ^ seed.wrapping_mul(0x9E37_79B9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^ (h >> 16)
}

#[inline]
pub fn hash3(x: i32, y: i32, z: i32, seed: u32) -> u32 {
    hash2(x, y ^ (z.wrapping_mul(0x5BD1_E995u32 as i32)), seed)
}
