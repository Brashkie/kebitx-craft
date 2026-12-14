//! LOD downsampling for the CPUs that are not x86-64 (there, `asm/lod.S`
//! does it). The runner-up of language-competition round 27: the same
//! cells (the centre column and a border: 10 x 10 x 64 of the 24 x 24 x 64),
//! 16 at a time with vectors of any width. The tests check it gives what the
//! assembly gives on x86-64.
//!
//! A cell is drawn as its first solid block (top layer first, then z, then
//! x), or water if it has some; it hides a neighbour's face only if none of
//! its 8 blocks is air. Its light is the brightest of its open blocks.
/// Layout shared with `LodIds` in `src/lib.rs`.
const LodIds = extern struct { water: u8, flow_lo: u8, flow_hi: u8, glass: u8, clear_lo: u8, clear_hi: u8, leaves: u8, leaf_lo: u8, leaf_hi: u8 };
const N = 16;
const VB = @Vector(N, u8);
fn evenOdd(comptime odd: bool) @Vector(N, i32) {
    var m: [N]i32 = undefined;
    for (0..N) |k| m[k] = @intCast(2 * k + @intFromBool(odd));
    return m;
}
inline fn half(row: [*]const u8, comptime odd: bool) VB {
    const v: @Vector(2 * N, u8) = row[0 .. 2 * N].*;
    return @shuffle(u8, v, undefined, evenOdd(odd));
}
inline fn mask(c: @Vector(N, bool)) VB {
    return @select(u8, c, @as(VB, @splat(0xFF)), @as(VB, @splat(0)));
}
inline fn sp(v: u8) VB {
    return @splat(v);
}
inline fn within(x: VB, a: u8, b: u8) VB {
    return mask(x -% sp(a) <= sp(b -% a));
}
export fn kbx_lod_port(blocks: [*]const u8, sky: [*]const u8, blk: [*]const u8, ob: [*]u8, oc: [*]u8, os: [*]u8, ol: [*]u8, ids: *const LodIds) void {
    const water_id = sp(ids.water);
    for (0..64) |cy| {
        for (7..17) |cz| {
            const rows = [4]usize{ ((cy * 2 + 1) * 48 + cz * 2) * 48 + 14, ((cy * 2 + 1) * 48 + cz * 2 + 1) * 48 + 14, ((cy * 2) * 48 + cz * 2) * 48 + 14, ((cy * 2) * 48 + cz * 2 + 1) * 48 + 14 };
            var pick: VB = sp(0);
            var water: VB = sp(0);
            var air: VB = sp(0);
            var s: VB = sp(0);
            var b: VB = sp(0);
            inline for (0..8) |k| {
                const r0 = rows[k / 2];
                const odd = k % 2 == 1;
                const id = half(blocks + r0, odd);
                const wm = mask(id == water_id) | within(id, ids.flow_lo, ids.flow_hi);
                const am = mask(id == sp(0));
                pick |= id & mask(pick == sp(0)) & ~(wm | am);
                const open = am | wm | mask(id == sp(ids.glass)) | mask(id == sp(ids.leaves)) | within(id, ids.leaf_lo, ids.leaf_hi) | within(id, ids.clear_lo, ids.clear_hi);
                s = @max(s, half(sky + r0, odd) & open);
                b = @max(b, half(blk + r0, odd) & open);
                water |= wm;
                air |= am;
            }
            const wid = water & water_id;
            const drawn = pick | (mask(pick == sp(0)) & wid);
            const cover = ~air & (wid | (~water & drawn));
            const o = (cy * 24 + cz) * 24 + 7;
            ob[o..][0..N].* = drawn;
            oc[o..][0..N].* = cover;
            os[o..][0..N].* = s;
            ol[o..][0..N].* = b;
        }
    }
}
