//! Root of Kebitx's Zig library: pulls in every module so its exports are emitted.

comptime {
    _ = @import("noise.zig");
    _ = @import("lod.zig");
    _ = @import("vlight.zig");
    _ = @import("pockets.zig");
}
