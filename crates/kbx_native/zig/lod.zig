//! Kebitx native: LOD downsampling of a 3x3-column region (48 x 128 x 48
//! blocks) into 2x2x2-block cells (24 x 64 x 24), 24 cells per step.
//!
//! For each row of 24 cells the 8 blocks of every cell are loaded as 8
//! vectors (48-byte row loads split into even / odd bytes with @shuffle) and
//! combined with branch-free vector masks. Same rules and visiting order as
//! the Rust reference (kbx_voxel::lod), so the output is identical.

const W = 48; // region width (blocks)
const H = 128; // region height
const LW = 24; // grid width (cells)
const LH = 64; // grid height

const VB = @Vector(LW, u8);

/// Block ids the rules need, passed in from Rust (single source of truth).
pub const LodIds = extern struct {
    water: u8, // still water (source)
    flow_lo: u8, // first flowing-water id
    flow_hi: u8, // last flowing-water id
    glass: u8,
    clear_lo: u8, // clear blocks of add-ons: first and last id
    clear_hi: u8,
    leaves: u8,
    leaf_lo: u8, // leaves of other trees: first and last id
    leaf_hi: u8,
};

fn evenOdd(comptime odd: bool) @Vector(LW, i32) {
    var m: [LW]i32 = undefined;
    for (0..LW) |k| m[k] = @intCast(2 * k + @intFromBool(odd));
    return m;
}

/// Bytes 0,2,4.. (even) or 1,3,5.. (odd) of a 48-byte row.
inline fn half(row: [*]const u8, comptime odd: bool) VB {
    const v: @Vector(W, u8) = row[0..W].*;
    return @shuffle(u8, v, undefined, evenOdd(odd));
}

inline fn mask(c: @Vector(LW, bool)) VB {
    return @select(u8, c, @as(VB, @splat(0xFF)), @as(VB, @splat(0)));
}

inline fn sp(v: u8) VB {
    return @splat(v);
}

export fn kbx_lod_build(
    blocks: [*]const u8,
    sky: [*]const u8,
    blk: [*]const u8,
    out_blocks: [*]u8,
    out_cover: [*]u8,
    out_sky: [*]u8,
    out_blk: [*]u8,
    ids: *const LodIds,
) void {
    const water_id = sp(ids.water);
    for (0..LH) |cy| {
        for (0..LW) |cz| {
            const row = struct {
                fn at(y: usize, z: usize) usize {
                    return (y * W + z) * W;
                }
            }.at;
            // Same visiting order as Rust: top layer first, then z, then x.
            const rows = [4]usize{ row(cy * 2 + 1, cz * 2), row(cy * 2 + 1, cz * 2 + 1), row(cy * 2, cz * 2), row(cy * 2, cz * 2 + 1) };
            var pick: VB = sp(0);
            var water: VB = sp(0);
            var air: VB = sp(0);
            var s: VB = sp(0);
            var b: VB = sp(0);
            inline for (0..8) |k| {
                const r0 = rows[k / 2];
                const odd = k % 2 == 1;
                const id = half(blocks + r0, odd);
                const wm = mask(id == water_id) | (mask(id >= sp(ids.flow_lo)) & mask(id <= sp(ids.flow_hi)));
                const am = mask(id == sp(0));
                const solid = ~(wm | am);
                pick |= id & mask(pick == sp(0)) & solid;
                const open = am | wm | mask(id == sp(ids.glass)) | mask(id == sp(ids.leaves)) | (mask(id >= sp(ids.leaf_lo)) & mask(id <= sp(ids.leaf_hi))) | (mask(id >= sp(ids.clear_lo)) & mask(id <= sp(ids.clear_hi)));
                s = @max(s, half(sky + r0, odd) & open);
                b = @max(b, half(blk + r0, odd) & open);
                water |= wm;
                air |= am;
            }
            const drawn = pick | (mask(pick == sp(0)) & water & water_id);
            const cover = ~air & ((water & water_id) | (~water & drawn));
            const o = (cy * LW + cz) * LW;
            out_blocks[o..][0..LW].* = drawn;
            out_cover[o..][0..LW].* = cover;
            out_sky[o..][0..LW].* = s;
            out_blk[o..][0..LW].* = b;
        }
    }
    _ = H;
}