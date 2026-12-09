//! Kebitx native: 3D gradient noise, 8 samples per iteration with @Vector.
//!
//! Evaluates perlin3(x, ys[i], z) for a whole vertical line at once (x and z
//! fixed, one lane per y). Bit-for-bit the same arithmetic as the Rust
//! reference `kbx_voxel::noise::perlin3` (same operation order, no FMA), so
//! generated worlds do not change.

const L = 8;
const V = @Vector(L, f32);
const U = @Vector(L, u32);
const I = @Vector(L, i32);
const S5 = @Vector(L, u5);

inline fn splatF(v: f32) V {
    return @splat(v);
}
inline fn splatU(v: u32) U {
    return @splat(v);
}

inline fn hash2(x: U, y: U, seed: u32) U {
    var h: U = (x *% splatU(0x27D4_EB2D)) ^ (y *% splatU(0x1656_67B1)) ^ splatU(seed *% 0x9E37_79B9);
    h ^= h >> @as(S5, @splat(15));
    h *%= splatU(0x85EB_CA6B);
    h ^= h >> @as(S5, @splat(13));
    h *%= splatU(0xC2B2_AE35);
    return h ^ (h >> @as(S5, @splat(16)));
}

/// hash3(x, y, z) = hash2(x, y ^ (z * 0x5BD1E995), seed), x and z per call.
inline fn hash3(x: i32, y: I, z: i32, seed: u32) U {
    const zm: u32 = @as(u32, @bitCast(z)) *% 0x5BD1_E995;
    return hash2(splatU(@bitCast(x)), @as(U, @bitCast(y)) ^ splatU(zm), seed);
}

/// Gradient for h % 12 (12 cube-edge directions) as gx*x + gy*y + gz*z with
/// g in {-1, 0, 1}: exactly equal to the reference's `x + y`, `-x + z`, ...
inline fn grad3(h: U, x: V, y: V, z: V) V {
    const idx = h % splatU(12);
    const one = splatF(1.0);
    const neg = splatF(-1.0);
    const zero = splatF(0.0);
    const lt4 = idx < splatU(4);
    const lt8 = idx < splatU(8);
    const odd = (idx & splatU(1)) != splatU(0);
    const gx = @select(f32, lt8, @select(f32, odd, neg, one), zero);
    const gy = @select(f32, lt4, @select(f32, idx < splatU(2), one, neg), @select(f32, lt8, zero, @select(f32, odd, neg, one)));
    const gz = @select(f32, lt4, zero, @select(f32, lt8, @select(f32, idx < splatU(6), one, neg), @select(f32, idx < splatU(10), one, neg)));
    return gx * x + gy * y + gz * z;
}

inline fn fade(t: V) V {
    return t * t * t * (t * (t * splatF(6.0) - splatF(15.0)) + splatF(10.0));
}

inline fn fade1(t: f32) f32 {
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
}

inline fn lerp(a: V, b: V, t: V) V {
    return a + t * (b - a);
}

/// 2D gradient for h & 7, as gx*dx + gy*dy (exactly the reference's cases).
inline fn grad2(h: U, dx: V, dy: V) V {
    const k = h & splatU(7);
    const one = splatF(1.0);
    const neg = splatF(-1.0);
    const zero = splatF(0.0);
    // gx: 0,1,4 -> 1; 2,3,5 -> -1; 6,7 -> 0.  gy: 0,2,6 -> 1; 1,3,7 -> -1; 4,5 -> 0.
    const gx = @select(f32, k < splatU(2), one, @select(f32, k < splatU(4), neg, @select(f32, k == splatU(4), one, @select(f32, k == splatU(5), neg, zero))));
    // k in {4, 5}  <=>  k >> 1 == 2
    const four_or_five = (k >> @as(S5, @splat(1))) == splatU(2);
    const gy = @select(f32, four_or_five, zero, @select(f32, (k & splatU(1)) == splatU(0), one, neg));
    return gx * dx + gy * dy;
}

inline fn perlin2(x: V, y: V, seed: u32) V {
    const xf0 = @floor(x);
    const yf0 = @floor(y);
    const x0: I = @intFromFloat(xf0);
    const y0: I = @intFromFloat(yf0);
    const x1 = x0 +% @as(I, @splat(1));
    const y1 = y0 +% @as(I, @splat(1));
    const dx = x - xf0;
    const dy = y - yf0;
    const u = fade(dx);
    const v = fade(dy);
    const n00 = grad2(hash2(@bitCast(x0), @bitCast(y0), seed), dx, dy);
    const n10 = grad2(hash2(@bitCast(x1), @bitCast(y0), seed), dx - splatF(1.0), dy);
    const n01 = grad2(hash2(@bitCast(x0), @bitCast(y1), seed), dx, dy - splatF(1.0));
    const n11 = grad2(hash2(@bitCast(x1), @bitCast(y1), seed), dx - splatF(1.0), dy - splatF(1.0));
    const a = n00 + u * (n10 - n00);
    const b = n01 + u * (n11 - n01);
    return (a + v * (b - a)) * splatF(0.7);
}

/// Fractal Brownian motion for `n` independent points (8 per iteration):
/// `out[i] = fbm2(xs[i], ys[i], seed, octaves)`, bit-identical to Rust.
export fn kbx_fbm2(xs: [*]const f32, ys: [*]const f32, n: usize, seed: u32, octaves: u32, out: [*]f32) void {
    var i: usize = 0;
    while (i < n) : (i += L) {
        const m = @min(L, n - i);
        var bx: [L]f32 = @splat(0.0);
        var by: [L]f32 = @splat(0.0);
        for (0..m) |k| {
            bx[k] = xs[i + k];
            by[k] = ys[i + k];
        }
        const x: V = bx;
        const y: V = by;
        var sum = splatF(0.0);
        var amp: f32 = 1.0;
        var freq: f32 = 1.0;
        var norm: f32 = 0.0;
        var o: u32 = 0;
        while (o < octaves) : (o += 1) {
            sum += perlin2(x * splatF(freq), y * splatF(freq), seed +% o *% 1013) * splatF(amp);
            norm += amp;
            amp *= 0.5;
            freq *= 2.0;
        }
        const r: [L]f32 = sum / splatF(norm);
        for (0..m) |k| out[i + k] = r[k];
    }
}

/// A vertical noise line at fixed (x, z): the x/z part of perlin3 is
/// computed once, then 8 heights are evaluated per call.
const Line3 = struct {
    x0: i32,
    z0: i32,
    dx: V,
    dz: V,
    dx1: V,
    dz1: V,
    u: V,
    w: V,
    seed: u32,

    fn init(x: f32, z: f32, seed: u32) Line3 {
        const fx = @floor(x);
        const fz = @floor(z);
        return .{
            .x0 = @intFromFloat(fx),
            .z0 = @intFromFloat(fz),
            .dx = splatF(x - fx),
            .dz = splatF(z - fz),
            .dx1 = splatF((x - fx) - 1.0),
            .dz1 = splatF((z - fz) - 1.0),
            .u = splatF(fade1(x - fx)),
            .w = splatF(fade1(z - fz)),
            .seed = seed,
        };
    }

    /// perlin3(x, y[k], z) for the 8 lanes of `y`.
    inline fn eval(self: Line3, y: V) V {
        const fy = @floor(y);
        const y0: I = @intFromFloat(fy);
        const dy = y - fy;
        const dy1 = dy - splatF(1.0);
        const y1 = y0 +% @as(I, @splat(1));
        const v = fade(dy);
        const s = self.seed;
        const x0 = self.x0;
        const z0 = self.z0;
        const g000 = grad3(hash3(x0, y0, z0, s), self.dx, dy, self.dz);
        const g100 = grad3(hash3(x0 +% 1, y0, z0, s), self.dx1, dy, self.dz);
        const g010 = grad3(hash3(x0, y1, z0, s), self.dx, dy1, self.dz);
        const g110 = grad3(hash3(x0 +% 1, y1, z0, s), self.dx1, dy1, self.dz);
        const g001 = grad3(hash3(x0, y0, z0 +% 1, s), self.dx, dy, self.dz1);
        const g101 = grad3(hash3(x0 +% 1, y0, z0 +% 1, s), self.dx1, dy, self.dz1);
        const g011 = grad3(hash3(x0, y1, z0 +% 1, s), self.dx, dy1, self.dz1);
        const g111 = grad3(hash3(x0 +% 1, y1, z0 +% 1, s), self.dx1, dy1, self.dz1);
        const x00 = lerp(g000, g100, self.u);
        const x10 = lerp(g010, g110, self.u);
        const x01 = lerp(g001, g101, self.u);
        const x11 = lerp(g011, g111, self.u);
        return lerp(lerp(x00, x10, v), lerp(x01, x11, v), self.w) * splatF(0.9);
    }
};

/// Cave mask for heights y = 4 .. 4+n-1 of one (x, z) line. `mask[i]` = 1
/// if y = 4+i is carved:
///   tunnel  = |a| < 0.11 && a*a + b*b < 0.010   (a, b: spaghetti fields)
///   cavern  = y < 34 && c > 0.5 - (34 - y) / 30 * 0.12
/// `b` is only evaluated for groups of 8 heights where some |a| < 0.11
/// (it cannot change the result elsewhere); `c` only below y = 34.
/// x34/z34 and x56/z56 are the world coordinates already divided by 34
/// and 56 (as the Rust caller has always done).
export fn kbx_cave_line(x34: f32, z34: f32, x56: f32, z56: f32, n: usize, seed: u32, mask: [*]u8) void {
    const la = Line3.init(x34, z34, seed ^ 0xCA7E);
    const lb = Line3.init(x34, z34, seed ^ 0xB0B0);
    const lc = Line3.init(x56, z56, seed ^ 0xC0DE);
    var i: usize = 0;
    while (i < n) : (i += L) {
        const m = @min(L, n - i);
        var yi: [L]f32 = undefined;
        for (0..L) |k| yi[k] = @floatFromInt(4 + i + k);
        const yv: V = yi;
        const a = la.eval(yv / splatF(22.0));
        var tunnel: @Vector(L, bool) = @splat(false);
        const near = @abs(a) < splatF(0.11);
        if (@reduce(.Or, near)) {
            const b = lb.eval(yv / splatF(22.0));
            const both = a * a + b * b < splatF(0.010);
            tunnel = @select(bool, near, both, @as(@Vector(L, bool), @splat(false)));
        }
        var cavern: @Vector(L, bool) = @splat(false);
        if (4 + i < 34) {
            const c = lc.eval(yv / splatF(30.0));
            const thr = splatF(0.5) - (splatF(34.0) - yv) / splatF(30.0) * splatF(0.12);
            const deep = yv < splatF(34.0);
            cavern = @select(bool, deep, c > thr, @as(@Vector(L, bool), @splat(false)));
        }
        const carve: [L]bool = @select(bool, tunnel, tunnel, cavern);
        for (0..m) |k| mask[i + k] = @intFromBool(carve[k]);
    }
}