//! Smooth per-vertex light + ambient occlusion of one face, in Zig
//! (language-competition round 7).

const RW: usize = 48;
const RH: i32 = 128;
const BEDROCK: u8 = 9;

const VlCtx = extern struct {
    blocks: [*]const u8,
    sky: [*]const u8,
    blk: [*]const u8,
    occludes: [*]const u8,
    light_curve: [*]const f32,
    ao_curve: [*]const f32,
};

inline fn index(p: [3]i32) usize {
    return (@as(usize, @intCast(p[1])) * RW + @as(usize, @intCast(p[2]))) * RW + @as(usize, @intCast(p[0]));
}

inline fn blockAt(g: *const VlCtx, p: [3]i32) u8 {
    if (p[1] < 0) return BEDROCK;
    if (p[1] >= RH) return 0;
    return g.blocks[index(p)];
}

inline fn pair(g: *const VlCtx, p: [3]i32) [2]f32 {
    if (p[1] < 0) return .{ 0.0, 0.0 };
    if (p[1] >= RH) return .{ 15.0, 0.0 };
    const i = index(p);
    return .{ @floatFromInt(g.sky[i]), @floatFromInt(g.blk[i]) };
}

inline fn lightAt(lc: [*]const f32, level: f32) f32 {
    const lo: usize = @intFromFloat(level); // level >= 0: truncation == floor
    const hi = @min(lo + 1, 15);
    const t = level - @as(f32, @floatFromInt(lo));
    return lc[lo] + (lc[hi] - lc[lo]) * t;
}

/// Where no light arrives its absence has no shadows either: nobody could see
/// them, and a third of all the faces of the terrain were apart for them.
inline fn brightness(g: *const VlCtx, level: f32, ao: usize) u8 {
    const shade = if (level == 0.0) 1.0 else g.ao_curve[ao];
    return @intFromFloat(lightAt(g.light_curve, level) * shade * 255.0 + 0.5);
}

export fn kbx_zig_vertex_light(g: *const VlCtx, fx: i32, fy: i32, fz: i32, ua: u32, va: u32, out_sky: *[4]u8, out_blk: *[4]u8) void {
    const cu = [4]i32{ -1, 1, 1, -1 };
    const cv = [4]i32{ -1, -1, 1, 1 };
    const f = [3]i32{ fx, fy, fz };
    const base = pair(g, f);
    for (0..4) |c| {
        var s1 = f;
        var s2 = f;
        var cr = f;
        s1[ua] += cu[c];
        s2[va] += cv[c];
        cr[ua] += cu[c];
        cr[va] += cv[c];
        const o1 = g.occludes[blockAt(g, s1)] != 0;
        const o2 = g.occludes[blockAt(g, s2)] != 0;
        const oc = g.occludes[blockAt(g, cr)] != 0;
        const ao: usize = if (o1 and o2) 0 else 3 - @as(usize, @intFromBool(o1)) - @intFromBool(o2) - @intFromBool(oc);
        var ss = base[0];
        var sb = base[1];
        var n: f32 = 1.0;
        if (!o1) {
            const l = pair(g, s1);
            ss += l[0];
            sb += l[1];
            n += 1.0;
        }
        if (!o2) {
            const l = pair(g, s2);
            ss += l[0];
            sb += l[1];
            n += 1.0;
        }
        if (!oc and !(o1 and o2)) {
            const l = pair(g, cr);
            ss += l[0];
            sb += l[1];
            n += 1.0;
        }
        out_sky[c] = brightness(g, ss / n, ao);
        out_blk[c] = brightness(g, sb / n, ao);
    }
}
