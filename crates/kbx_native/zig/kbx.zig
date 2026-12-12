//! Root of Kebitx's Zig library: pulls in every module so its exports are emitted.

comptime {
    _ = @import("pockets.zig");
}
