/* Kebitx Craft mod API, version 1.
 *
 * A mod is a native shared library (.dll / .so) in the `mods` folder that
 * exports one function:
 *
 *     KBX_EXPORT const KbxMod *kbx_mod(void);
 *
 * The mod runs in a process of its own, without permission to write files or
 * start programs. Every call happens on its main thread, while the game
 * waits (4 seconds at most). The KbxApi pointer is only valid during the
 * callback that receives it: do not store it.
 * Mods run in local worlds only, never while connected to a server.
 */
#ifndef KEBITX_MOD_H
#define KEBITX_MOD_H

#include <stdint.h>

#define KBX_API_VERSION 1

#ifdef _WIN32
#define KBX_EXPORT __declspec(dllexport)
#else
#define KBX_EXPORT __attribute__((visibility("default")))
#endif

/* Block ids. */
enum {
    KBX_AIR = 0, KBX_STONE = 1, KBX_DIRT = 2, KBX_GRASS = 3, KBX_SAND = 4,
    KBX_WATER = 5, KBX_LOG = 6, KBX_LEAVES = 7, KBX_PLANKS = 8,
    KBX_BEDROCK = 9, KBX_COBBLE = 10, KBX_SNOW = 11, KBX_GLASS = 12,
    KBX_BRICK = 13, KBX_LAMP = 14, KBX_CACTUS = 15,
    /* Since 1.13. */
    KBX_BIRCH_LEAVES = 36, KBX_AUTUMN_LEAVES = 37, KBX_NEEDLES = 38, KBX_FROST_NEEDLES = 39,
    KBX_BIRCH_LOG = 40, KBX_PINE_LOG = 41, KBX_MOSSY_STONE = 42
};

/* Sounds for play_sound. */
enum { KBX_SOUND_PICKUP = 0, KBX_SOUND_CLICK = 1, KBX_SOUND_SPLASH = 2, KBX_SOUND_CHAT = 3,
    /* The calls of the creatures; 5 to 7 are silent before 1.6. */
    KBX_SOUND_CRITTER = 4, KBX_SOUND_YIP = 5, KBX_SOUND_HORN = 6, KBX_SOUND_CHIME = 7,
    /* Since 1.13. */
    KBX_SOUND_CHIRP = 8, KBX_SOUND_BARK = 9,
    /* Since 1.18. */
    KBX_SOUND_HOOT = 10 };

/* Creatures for spawn_creature. */
enum { KBX_MOSSLING = 0, KBX_DUNEHOPPER = 1, KBX_FROSTHORN = 2, KBX_GLIMMER = 3,
    /* Since 1.13. Finlings only fit in water. */
    KBX_FERNSTAG = 4, KBX_PEBBLET = 5, KBX_SKYLARK = 6, KBX_FINLING = 7, KBX_SHELLBACK = 8, KBX_DUSKFOX = 9 };

/* What `biome` returns. */
enum { KBX_PLAINS = 0, KBX_FOREST = 1, KBX_DESERT = 2, KBX_TUNDRA = 3 };

/* What the game offers. Pass `ctx` as the first argument of every function.
 * New functions are only ever added at the end: check `size` before using
 * one that is newer than the version you were written for. */
typedef struct KbxApi {
    uint32_t version;
    uint32_t size;
    void *ctx;

    /* One line in the chat log (UTF-8). */
    void (*log)(void *ctx, const char *text);

    /* Block id, or -1 if that part of the world is not loaded. */
    int32_t (*get_block)(void *ctx, int32_t x, int32_t y, int32_t z);
    /* 1 on success; 0 if it is not loaded, y is outside 1..127, or the block
     * id is not one of the above. */
    int32_t (*set_block)(void *ctx, int32_t x, int32_t y, int32_t z, int32_t block);
    /* Height of the highest solid block, or -1. */
    int32_t (*surface_y)(void *ctx, int32_t x, int32_t z);

    /* The player's feet, and the unit vector they look along. */
    void (*player_pos)(void *ctx, float out[3]);
    void (*player_dir)(void *ctx, float out[3]);
    /* The block the player points at (up to 64 blocks away): 1 if there is one. */
    int32_t (*player_target)(void *ctx, int32_t out[3]);
    /* Puts items in the inventory; returns how many fitted. */
    int32_t (*give)(void *ctx, int32_t block, int32_t count);

    /* Time of day: 0 sunrise, 0.25 noon, 0.5 sunset, 0.75 midnight. */
    float (*get_time)(void *ctx);
    void (*set_time)(void *ctx, float time);

    /* A mossling on the grass at (x, z): 1 if it could be placed. */
    int32_t (*spawn_mossling)(void *ctx, int32_t x, int32_t z);
    void (*play_sound)(void *ctx, int32_t sound);

    /* Since 1.6: check `size >= offsetof(KbxApi, spawn_creature) + 8` first
     * if the mod must also run on older versions.
     * A creature on the surface at (x, z), whatever the ground is: 1 if it
     * could be placed. Glimmers leave by day. */
    int32_t (*spawn_creature)(void *ctx, int32_t kind, int32_t x, int32_t z);

    /* Since 1.13. The biome of a place, loaded or not; whether it rains, and
     * to make it start (1) or stop (0). */
    int32_t (*biome)(void *ctx, int32_t x, int32_t z);
    int32_t (*get_rain)(void *ctx);
    void (*set_rain)(void *ctx, int32_t rain);
} KbxApi;

/* What a mod provides. Callbacks may be null. */
typedef struct KbxMod {
    uint32_t api_version; /* KBX_API_VERSION */
    const char *name;

    void (*init)(const KbxApi *api);
    void (*shutdown)(const KbxApi *api);
    /* Every frame the world advances; `dt` in seconds. */
    void (*tick)(const KbxApi *api, float dt);
    /* A chat line starting with '/' the game does not know: return 1 if it
     * was yours. */
    int32_t (*command)(const KbxApi *api, const char *line);
    /* The player broke / placed a block. Changes made by mods do not count. */
    void (*block_broken)(const KbxApi *api, int32_t x, int32_t y, int32_t z, int32_t block);
    void (*block_placed)(const KbxApi *api, int32_t x, int32_t y, int32_t z, int32_t block);
} KbxMod;

#endif
