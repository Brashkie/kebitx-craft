/* Geometry: compressed quads -> screen-space triangles, the four corners of
 * a quad in one SSE register (clang vector extensions). Winner of language-
 * competition round 9: x2.3 over scalar Rust, x1.2 over Rust SSE, x1.09 over
 * Zig. Same triangles, bit for bit and in order, as the scalar path.
 *
 * Returns n when every quad was processed, or the index of a quad that
 * crosses the near plane: the caller clips it and resumes after it. */
#include <stddef.h>
#include <stdint.h>

typedef float F4 __attribute__((vector_size(16)));
typedef int32_t I4 __attribute__((vector_size(16)));
#define NEAR_Z 0.05f
#define MIN_COS 0.2f
#define S4(v) ((F4){(v), (v), (v), (v)})

typedef struct {
    float pos[3], r[3], u[3], f[3];
    float fpx, cx, cy, tan_x, tan_y, w, h, mip_scale;
    float origin[3], scale;
    float clip; /* nothing below this height */
    /* Per block: 1 water, 2 shines (drawn with its own colours), 4 and 8 its
     * texture may start anywhere across and down. */
    const uint8_t *kind;
    uint16_t face_shade[6];
} Ctx;
typedef struct { uint8_t p[3], w, h, face, block, flags, sky[4], blk[4]; } Quad;
typedef struct { float x, y, iw, uw, vw, sw, bw; } Vert;
typedef struct { Vert v[3]; float lod_k; uint16_t tex, shade; int16_t y0, y1; } Tri;

#if defined(__x86_64__)
static inline int mask(I4 m) { return __builtin_ia32_movmskps((F4)m); }
#else
/* The sign of each lane, as on x86-64. */
static inline int mask(I4 m) { return (m[0] < 0) | (m[1] < 0) << 1 | (m[2] < 0) << 2 | (m[3] < 0) << 3; }
#endif
static inline float minf(float a, float b) { return a < b ? a : b; }
static inline float maxf(float a, float b) { return a > b ? a : b; }

size_t kbx_geom(const Ctx *c, const Quad *quads, size_t n, Tri *op, size_t *opn, Tri *wa, size_t *wan) {
    size_t no = *opn, nw = *wan, qi = 0;
    const float t = 16.0f * c->scale;
    for (; qi < n; qi++) {
        const Quad *q = &quads[qi];
        unsigned axis = q->face / 2;
        float plane = c->origin[axis] + (float)q->p[axis] * c->scale;
        if (q->face == 2) plane -= (float)(q->flags >> 1 & 7) * 0.125f; /* the surface of water */
        float d = c->pos[axis] - plane;
        if ((q->face & 1) ? d >= 0.0f : d <= 0.0f) continue;
        unsigned ua = (axis + 1) % 3, va = (axis + 2) % 3;
        float wf = q->w, hf = q->h;
        F4 du = {0, wf, wf, 0}, dv = {0, 0, hf, hf};
        F4 sky = {q->sky[0], q->sky[1], q->sky[2], q->sky[3]}, blk = {q->blk[0], q->blk[1], q->blk[2], q->blk[3]};
        if (q->flags & 1) {
            du = __builtin_shufflevector(du, du, 1, 2, 3, 0);
            dv = __builtin_shufflevector(dv, dv, 1, 2, 3, 0);
            sky = __builtin_shufflevector(sky, sky, 1, 2, 3, 0);
            blk = __builtin_shufflevector(blk, blk, 1, 2, 3, 0);
        }
        F4 p[3];
        p[axis] = S4(plane);
        p[ua] = S4(c->origin[ua]) + (S4((float)q->p[ua]) + du) * S4(c->scale);
        p[va] = S4(c->origin[va]) + (S4((float)q->p[va]) + dv) * S4(c->scale);
        if (q->flags > 1 && axis != 1) { /* sides of water: lower top, raised bottom */
            F4 low = S4((float)(q->flags >> 4 & 7) * 0.125f), high = S4((float)(q->flags >> 1 & 7) * -0.125f);
            I4 up = (axis == 0 ? du : dv) > S4(0.0f);
            p[1] += (F4)((up & (I4)high) | (~up & (I4)low));
        }
        I4 over = p[1] > S4(c->clip);
        int above = mask(over);
        if (above != 15) {
            if (!above) continue;
            p[1] = (F4)((over & (I4)p[1]) | (~over & (I4)S4(c->clip)));
        }
        F4 dx = p[0] - S4(c->pos[0]), dy = p[1] - S4(c->pos[1]), dz = p[2] - S4(c->pos[2]);
        F4 x = dx * S4(c->r[0]) + dy * S4(c->r[1]) + dz * S4(c->r[2]);
        F4 y = dx * S4(c->u[0]) + dy * S4(c->u[1]) + dz * S4(c->u[2]);
        F4 z = dx * S4(c->f[0]) + dy * S4(c->f[1]) + dz * S4(c->f[2]);
        F4 bx = z * S4(c->tan_x), by = z * S4(c->tan_y);
        if (mask(x > bx) == 15 || mask(x < -bx) == 15 || mask(y > by) == 15 || mask(y < -by) == 15) continue;
        int behind = mask(z < S4(NEAR_Z));
        if (behind == 15) continue;
        if (behind) break;

        float lod_k = 0.0f;
        if (c->mip_scale > 0.0f) {
            float to[3];
            for (int a = 0; a < 3; a++) to[a] = (p[a][0] + p[a][2]) * 0.5f - c->pos[a];
            float len = __builtin_sqrtf(to[0] * to[0] + to[1] * to[1] + to[2] * to[2]);
            lod_k = c->mip_scale / maxf(__builtin_fabsf(to[axis]) / maxf(len, 1e-4f), MIN_COS);
        }
        F4 iw = S4(1.0f) / z;
        F4 sx = S4(c->cx) + x * S4(c->fpx) * iw, sy = S4(c->cy) - y * S4(c->fpx) * iw;
        F4 tu = (axis == 2 ? du : dv) * S4(t);
        F4 tv = (axis == 0 ? S4(wf) - du : axis == 1 ? du : S4(hf) - dv) * S4(t);
        const uint8_t kind = c->kind[q->block];
        if (kind & 12) {
            /* Each face of these starts elsewhere in its texture, by its
             * place, so that a field or a crown is not a grid of copies. */
            uint32_t n = (uint32_t)((int32_t)c->origin[0] + q->p[0]) * 0x9E3779B1u ^ (uint32_t)((int32_t)c->origin[1] + q->p[1]) * 0x85EBCA77u ^ (uint32_t)((int32_t)c->origin[2] + q->p[2]) * 0xC2B2AE3Du;
            n ^= n >> 15;
            if (kind & 4) tu += S4((float)(n & 15));
            if (kind & 8) tv += S4((float)(n >> 4 & 15));
        }
        F4 uw = tu * iw, vw = tv * iw, sw = sky * iw, bw = blk * iw;
        Vert v[4];
        for (int k = 0; k < 4; k++) v[k] = (Vert){sx[k], sy[k], iw[k], uw[k], vw[k], sw[k], bw[k]};
        uint16_t tex = (uint16_t)(q->block * 3 + (q->face == 2 ? 0 : q->face == 3 ? 2 : 1));
        const int water = kind & 1, glow = kind & 2;
        for (int k = 1; k < 3; k++) {
            float min_y = minf(minf(sy[0], sy[k]), sy[k + 1]), max_y = maxf(maxf(sy[0], sy[k]), sy[k + 1]);
            float min_x = minf(minf(sx[0], sx[k]), sx[k + 1]), max_x = maxf(maxf(sx[0], sx[k]), sx[k + 1]);
            float y0 = maxf(__builtin_ceilf(min_y - 0.5f), 0.0f), y1 = minf(__builtin_floorf(max_y - 0.5f), c->h - 1.0f);
            if (y0 > y1 || max_x < 0.0f || min_x > c->w) continue;
            Tri *o = water ? &wa[nw++] : &op[no++];
            o->v[0] = v[0];
            o->v[1] = v[k];
            o->v[2] = v[k + 1];
            o->lod_k = lod_k;
            o->tex = tex;
            o->shade = glow ? 0xFFFF : c->face_shade[q->face];
            o->y0 = (int16_t)y0;
            o->y1 = (int16_t)y1;
        }
    }
    *opn = no;
    *wan = nw;
    return qi;
}
