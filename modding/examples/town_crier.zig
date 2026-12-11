//! Example mod in Zig: announces sunrise and sunset. Shows `tick`, and how
//! Zig imports the C header directly.

const k = @cImport(@cInclude("kebitx_mod.h"));

var was_day: ?bool = null;

fn tick(api_ptr: [*c]const k.KbxApi, dt: f32) callconv(.C) void {
    _ = dt;
    const api = &api_ptr[0];
    const day = api.get_time.?(api.ctx) < 0.5;
    if (was_day) |before| {
        if (before != day) {
            api.log.?(api.ctx, if (day) "The sun rises." else "The sun sets.");
            api.play_sound.?(api.ctx, k.KBX_SOUND_CHAT);
        }
    }
    was_day = day;
}

const mod = k.KbxMod{
    .api_version = k.KBX_API_VERSION,
    .name = "town crier (Zig)",
    .tick = &tick,
};

export fn kbx_mod() *const k.KbxMod {
    return &mod;
}
