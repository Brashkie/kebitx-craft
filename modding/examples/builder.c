/* Example mod in C: /sphere RADIUS [BLOCK] builds a hollow ball where you
 * are looking. */
#include "../kebitx_mod.h"
#include <stdio.h>

static int32_t command(const KbxApi *api, const char *line) {
    int radius = 0, block = KBX_GLASS;
    if (sscanf(line, "/sphere %d %d", &radius, &block) < 1) return 0;
    if (radius < 1 || radius > 24) {
        api->log(api->ctx, "usage: /sphere RADIUS [BLOCK]  (radius 1 to 24)");
        return 1;
    }
    int32_t c[3];
    if (!api->player_target(api->ctx, c)) {
        api->log(api->ctx, "look at a block first");
        return 1;
    }
    int placed = 0, inner = (radius - 1) * (radius - 1), outer = radius * radius;
    for (int y = -radius; y <= radius; y++)
        for (int z = -radius; z <= radius; z++)
            for (int x = -radius; x <= radius; x++) {
                int d = x * x + y * y + z * z;
                if (d <= outer && d > inner)
                    placed += api->set_block(api->ctx, c[0] + x, c[1] + radius + 1 + y, c[2] + z, block);
            }
    char msg[64];
    snprintf(msg, sizeof msg, "sphere: %d blocks", placed);
    api->log(api->ctx, msg);
    api->play_sound(api->ctx, KBX_SOUND_CLICK);
    return 1;
}

KBX_EXPORT const KbxMod *kbx_mod(void) {
    static const KbxMod mod = {.api_version = KBX_API_VERSION, .name = "builder (C)", .command = command};
    return &mod;
}
