//! Gradient noise over a grid, for the terrain. Built twice, with and without
//! AVX2; the names say which.
//!
//! The corners of a noise cell only change every few blocks, so they are
//! hashed once and kept, not once per sample: x5 for the heights (the same
//! bits as before) and x18 for the caves, where besides the noise along y is a
//! straight line between two corners. Zig kept both in language-competition
//! round 25: C was 5 % behind and 4 % ahead, Rust x3.5 and x1.3 behind,
//! Fortran x1.9 and x4.2. In round 28 the caves pick each lane's corners
//! with a mask (x1.5) and Zig kept them again: ASM 21 % behind, C 39 %,
//! Rust x2, Fortran x2.7.

const std = @import("std");
inline fn hash2(x: u32, y: u32, seed: u32) u32 {
    var h: u32 = (x *% 0x27D4EB2D) ^ (y *% 0x165667B1) ^ (seed *% 0x9E3779B9);
    h ^= h >> 15;
    h *%= 0x85EBCA6B;
    h ^= h >> 13;
    h *%= 0xC2B2AE35;
    return h ^ h >> 16;
}
const F = @Vector(8, f32);
inline fn s(v: f32) F {
    return @splat(v);
}
inline fn fade(t: anytype) @TypeOf(t) {
    const k = struct {
        inline fn f(v: f32) @TypeOf(t) {
            return if (@TypeOf(t) == f32) v else @splat(v);
        }
    }.f;
    return t * t * t * (t * (t * k(6) - k(15)) + k(10));
}
const G2 = [8][2]f32{ .{ 1, 1 }, .{ 1, -1 }, .{ -1, 1 }, .{ -1, -1 }, .{ 1, 0 }, .{ -1, 0 }, .{ 0, 1 }, .{ 0, -1 } };
inline fn ld(p: [*]const f32, i: usize) F {
    return p[i..][0..8].*;
}
/// Fractal noise at (x0 + i, z0 + j) / div, `nx` (256 at most) by `nz`, x
/// fastest.
fn fbm(x0: i32, z0: i32, nxi: i32, nzi: i32, div: f32, seed: u32, octaves: i32, out: [*]f32) callconv(.C) void {
    const nx: usize = @intCast(nxi);
    const nz: usize = @intCast(nzi);
    var amp: f32 = 1;
    var freq: f32 = 1;
    var norm: f32 = 0;
    @memset(out[0 .. nx * nz], 0);
    var o: u32 = 0;
    while (o < octaves) : (o += 1) {
        const sd = seed +% o *% 1013;
        var dx: [264]f32 = undefined;
        var u: [264]f32 = undefined;
        var at: [264]usize = undefined;
        var e: [2][4][264]f32 = undefined;
        const first: i32 = @intFromFloat(@floor(@as(f32, @floatFromInt(x0)) / div * freq));
        for (0..nx) |i| {
            const x = @as(f32, @floatFromInt(x0 + @as(i32, @intCast(i)))) / div * freq;
            const f = @floor(x);
            at[i] = @intCast(@as(i32, @intFromFloat(f)) - first);
            dx[i] = x - f;
            u[i] = fade(dx[i]);
        }
        const cells = at[nx - 1] + 2;
        var row: i32 = std.math.minInt(i32);
        for (0..nz) |j| {
            const y = @as(f32, @floatFromInt(z0 + @as(i32, @intCast(j)))) / div * freq;
            const f = @floor(y);
            const dy = s(y - f);
            const dy1 = s((y - f) - 1);
            const v = s(fade(y - f));
            const r0: i32 = @intFromFloat(f);
            if (r0 != row) {
                row = r0;
                for (0..2) |r| {
                    var g: [300][2]f32 = undefined;
                    for (0..cells) |c| g[c] = G2[hash2(@bitCast(first + @as(i32, @intCast(c))), @bitCast(row + @as(i32, @intCast(r))), sd) & 7];
                    for (0..nx) |i| {
                        e[r][0][i] = g[at[i]][0];
                        e[r][1][i] = g[at[i]][1];
                        e[r][2][i] = g[at[i] + 1][0];
                        e[r][3][i] = g[at[i] + 1][1];
                    }
                }
            }
            var i: usize = 0;
            while (i < nx) : (i += 8) {
                const x = ld(&dx, i);
                const x1 = x - s(1);
                const uu = ld(&u, i);
                const n00 = ld(&e[0][0], i) * x + ld(&e[0][1], i) * dy;
                const n10 = ld(&e[0][2], i) * x1 + ld(&e[0][3], i) * dy;
                const n01 = ld(&e[1][0], i) * x + ld(&e[1][1], i) * dy1;
                const n11 = ld(&e[1][2], i) * x1 + ld(&e[1][3], i) * dy1;
                const a = n00 + uu * (n10 - n00);
                const b = n01 + uu * (n11 - n01);
                const t: [8]f32 = (a + v * (b - a)) * s(0.7) * s(amp);
                const q = out + j * nx + i;
                if (i + 8 <= nx) {
                    q[0..8].* = @as(F, q[0..8].*) + @as(F, t);
                } else for (0..nx - i) |k| {
                    q[k] += t[k];
                }
            }
        }
        norm += amp;
        amp *= 0.5;
        freq *= 2;
    }
    for (out[0 .. nx * nz]) |*p| p.* /= norm;
}
const G3 = [12][3]f32{ .{ 1, 1, 0 }, .{ -1, 1, 0 }, .{ 1, -1, 0 }, .{ -1, -1, 0 }, .{ 1, 0, 1 }, .{ -1, 0, 1 }, .{ 1, 0, -1 }, .{ -1, 0, -1 }, .{ 0, 1, 1 }, .{ 0, -1, 1 }, .{ 0, 1, -1 }, .{ 0, -1, -1 } };
const X = @Vector(16, f32);
inline fn sx(v: f32) X {
    return @splat(v);
}
/// A 3D field over a column. `a` + `b` * dy is its value next to each lattice
/// height, for the row of 16 cells `row` prepared.
const Field = struct {
    at: [16]usize,
    dx: X,
    u: X,
    div: f32,
    ty: f32,
    fz: i32,
    g: [8][3][3][3]f32,
    a: [8]X,
    b: [8]X,
    inline fn init(f: *Field, x0: i32, z0: i32, div: f32, ty: f32, seed: u32, planes: usize) void {
        const fx: i32 = @intFromFloat(@floor(@as(f32, @floatFromInt(x0)) / div));
        f.fz = @intFromFloat(@floor(@as(f32, @floatFromInt(z0)) / div));
        f.div = div;
        f.ty = ty;
        var dx: [16]f32 = undefined;
        for (0..16) |i| {
            const x = @as(f32, @floatFromInt(x0 + @as(i32, @intCast(i)))) / div;
            f.at[i] = @intCast(@as(i32, @intFromFloat(@floor(x))) - fx);
            dx[i] = x - @floor(x);
        }
        f.dx = dx;
        f.u = fade(f.dx);
        for (0..planes) |k| for (0..3) |c| for (0..3) |d| {
            const z: u32 = @bitCast(f.fz + @as(i32, @intCast(c)));
            f.g[k][c][d] = G3[hash2(@bitCast(fx + @as(i32, @intCast(d))), @as(u32, @intCast(k)) ^ z *% 0x5BD1E995, seed) % 12];
        };
    }
    inline fn row(f: *Field, zz: i32, planes: usize) void {
        const z = @as(f32, @floatFromInt(zz)) / f.div;
        const dz = sx(z - @floor(z));
        const z1 = dz - sx(1);
        const w = fade(dz);
        const c: usize = @intCast(@as(i32, @intFromFloat(@floor(z))) - f.fz);
        const x1 = f.dx - sx(1);
        // 16 blocks are less than a noise cell: a row is in one cell or
        // two, and each lane takes one of two corners.
        var second: [16]bool = undefined;
        for (0..16) |i| second[i] = f.at[i] != 0;
        const two: @Vector(16, bool) = second;
        for (0..planes) |k| {
            var v: [12]X = undefined;
            inline for (0..3) |m| inline for (0..2) |r| {
                const g = f.g[k][c + r];
                v[6 * r + m] = @select(f32, two, sx(g[1][m]), sx(g[0][m]));
                v[6 * r + 3 + m] = @select(f32, two, sx(g[2][m]), sx(g[1][m]));
            };
            const p00 = v[0] * f.dx + v[2] * dz;
            const p10 = v[3] * x1 + v[5] * dz;
            const p01 = v[6] * f.dx + v[8] * z1;
            const p11 = v[9] * x1 + v[11] * z1;
            const p0 = p00 + f.u * (p10 - p00);
            const p1 = p01 + f.u * (p11 - p01);
            const q0 = v[1] + f.u * (v[4] - v[1]);
            const q1 = v[7] + f.u * (v[10] - v[7]);
            f.a[k] = p0 + w * (p1 - p0);
            f.b[k] = q0 + w * (q1 - q0);
        }
    }
    inline fn line(f: *const Field, y: f32) X {
        const t = y / f.ty;
        const dy = t - @floor(t);
        const k: usize = @intFromFloat(@floor(t));
        const l = f.a[k] + f.b[k] * sx(dy);
        const h = f.a[k + 1] + f.b[k + 1] * sx(dy - 1);
        return (l + sx(fade(dy)) * (h - l)) * sx(0.9);
    }
};
/// 1 in `mask` (x, z, then y) for what is carved in the column whose corner is
/// (x0, z0), for y = 4 ..= top: tunnels where two fields are both near zero,
/// and caverns that widen with depth.
fn caves(x0: i32, z0: i32, seed: u32, top: i32, mask: [*]u8) callconv(.C) void {
    var a: Field = undefined;
    var b: Field = undefined;
    var c: Field = undefined;
    a.init(x0, z0, 34, 22, seed ^ 0xCA7E, 7);
    b.init(x0, z0, 34, 22, seed ^ 0xB0B0, 7);
    c.init(x0, z0, 56, 30, seed ^ 0xC0DE, 3);
    const B = @Vector(16, u1);
    for (0..16) |z| {
        const zz = z0 + @as(i32, @intCast(z));
        a.row(zz, 7);
        b.row(zz, 7);
        c.row(zz, 3);
        var y: usize = 4;
        while (y <= top) : (y += 1) {
            const yf: f32 = @floatFromInt(y);
            const va = a.line(yf);
            const near = @abs(va) < sx(0.11);
            var m: B = @splat(0);
            if (@reduce(.Or, near)) {
                const vb = b.line(yf);
                m = @as(B, @bitCast(near)) & @as(B, @bitCast(va * va + vb * vb < sx(0.010)));
            }
            if (y < 34) m |= @as(B, @bitCast(c.line(yf) > sx(0.5 - (34.0 - yf) / 30.0 * 0.12)));
            mask[(y * 16 + z) * 16 ..][0..16].* = @as(@Vector(16, u8), m);
        }
    }
}

// Named after the CPU it is built for: x86-64 with AVX2, with SSE4.1, or
// any other (ARM64, or x86-64 at its baseline for the tests).
comptime {
    const cpu = @import("builtin").cpu;
    const x86 = cpu.arch == .x86_64;
    const suffix = if (x86 and std.Target.x86.featureSetHas(cpu.features, .avx2))
        "_avx2"
    else if (x86 and std.Target.x86.featureSetHas(cpu.features, .sse4_1))
        "_sse41"
    else
        "_port";
    @export(&fbm, .{ .name = "kbx_fbm" ++ suffix });
    @export(&caves, .{ .name = "kbx_caves" ++ suffix });
}
