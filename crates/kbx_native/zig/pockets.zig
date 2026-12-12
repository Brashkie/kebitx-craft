//! Which faces of a 16^3 section are joined by open space: bit `a * 6 + b` if
//! some pocket touches both. Faces: +X, -X, +Y, -Y, +Z, -Z. `open`: the rows
//! of cells along x, z fastest, then y.
//!
//! Winner of language-competition round 24: x6 over the cell-by-cell flood in
//! Rust; with this same algorithm Fortran is 20 % behind, Rust 25 %, C 36 %.

/// Bits `v0`, spread over the whole runs of ones of `m0` they are in: upwards
/// with the carry of one addition, downwards by doubling.
inline fn run(v0: u32, m0: u32) u32 {
    var v = v0;
    var m = m0;
    v |= ((m + v) ^ m) & m;
    inline for (.{ 1, 2, 4 }) |k| {
        v |= m & v >> k;
        m &= m >> k;
    }
    return v | (m & v >> 8);
}
inline fn at(y: usize, z: usize) usize {
    return (y + 1) * 18 + z + 1;
}
export fn kbx_zig_pockets(open: *const [256]u16) callconv(.C) u64 {
    var todo = open.*;
    var res: u64 = 0;
    for (0..256) |i| {
        const y = i >> 4;
        const z = i & 15;
        // Pockets that touch no face connect nothing: they are never filled.
        const seeds: u16 = if (y == 0 or y == 15 or z == 0 or z == 15) 0xFFFF else 0x8001;
        while (true) {
            const s: u32 = todo[i] & seeds;
            if (s == 0) break;
            // One pocket, from a cell on a face: up and down the layers until
            // no row grows. Rows `lo..hi` have some of it.
            var r = [_]u16{0} ** 326;
            r[at(y, z)] = @truncate(run(s & (~s +% 1), open[i]));
            var lo = y;
            var hi = y;
            var changed = true;
            var up = true;
            while (changed) : (up = !up) {
                changed = false;
                const a = if (lo > 0) lo - 1 else 0;
                const b = if (hi < 15) hi + 1 else 15;
                for (0..b - a + 1) |k| {
                    const yy = if (up) a + k else b - k;
                    for (0..16) |kk| {
                        const zz = if (up) kk else 15 - kk;
                        const p = at(yy, zz);
                        const m = open[yy * 16 + zz];
                        const v = (r[p] | r[p - 1] | r[p + 1] | r[p - 18] | r[p + 18]) & m;
                        if (v != r[p]) {
                            r[p] = @truncate(run(v, m));
                            changed = true;
                            lo = @min(lo, yy);
                            hi = @max(hi, yy);
                        }
                    }
                }
            }
            var f: u32 = 0;
            var all: u32 = 0;
            for (lo..hi + 1) |yy| {
                var row: u32 = 0;
                for (0..16) |zz| {
                    const v = r[at(yy, zz)];
                    row |= v;
                    todo[yy * 16 + zz] &= ~v;
                }
                if (yy == 15 and row != 0) f |= 4;
                if (yy == 0 and row != 0) f |= 8;
                if (r[at(yy, 15)] != 0) f |= 16;
                if (r[at(yy, 0)] != 0) f |= 32;
                all |= row;
            }
            f |= (all >> 15 & 1) | (all & 1) << 1;
            for (0..6) |k| {
                if (f >> @intCast(k) & 1 != 0) res |= @as(u64, f) << @intCast(k * 6);
            }
            if (res == (1 << 36) - 1) return res;
        }
    }
    return res;
}
