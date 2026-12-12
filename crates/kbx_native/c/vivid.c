/* Vivid mode: deferred lighting and water, 8 pixels at a time (clang vector
 * extensions, AVX2). The band rasterizer leaves unlit texels, their light
 * levels and the face they belong to; `kbx_vivid_row` lights them: sun with
 * shadow map, coloured sky, lamps, moving lights, haze and tone mapping.
 * `kbx_vivid_water_row` then draws the water surface over that image. */
#include <immintrin.h>
#include <stddef.h>
#include <stdint.h>

#pragma clang attribute push(__attribute__((target("avx2"))), apply_to = function)

typedef float F8 __attribute__((vector_size(32)));
typedef int32_t I8 __attribute__((vector_size(32)));
typedef struct { F8 x, y, z; } V3;

typedef struct {
    float pos[3], radius, col[3];
    float corner[3];       /* of its 32^3 cells, relative to the camera */
    float x0, x1;          /* pixels it may reach */
    const uint16_t *cells; /* how much light arrives | open cell << 8; or null */
} Light;
typedef struct {
    float r[3], u[3], f[3], fpx, cx, cy, plane;
    int32_t width, height;
    const uint32_t *color;
} Mirror;
typedef struct {
    /* Camera: basis, and pixels per unit at depth 1. */
    float r[3], u[3], f[3], fpx, cx, cy;
    float fog_start, fog_scale;
    /* Linear colours; `sun_dir` points at the sun or the moon. */
    float sun_dir[3], sun[3], sky[3], ground[3], lamp[3], horizon[3], zenith[3], glow[3];
    float exposure;
    /* Shadow map: row vectors from camera-relative positions to texels and
     * to height towards the sun. */
    float su[4], sv[4], sh[4];
    const float *shadow;
    int32_t shadow_n;
    uint32_t lights_n;
    const Light *lights;
    /* By face tag: light received from the sun's direction, shadow bias, and
     * how much the face looks up (0..1). */
    const float *lambert, *bias, *up;
    const float *normals; /* 3 per tag */
    /* Waves: world position of the camera, seconds. */
    float pos[3], time;
    uint32_t width, height;
    /* First row with terrain in each column of 8 pixels. */
    const float *top;
    const Mirror *mirror;
} Vivid;

#define S(v) ((F8){(v), (v), (v), (v), (v), (v), (v), (v)})
#define SI(v) ((I8){(v), (v), (v), (v), (v), (v), (v), (v)})
#define LANES ((F8){0, 1, 2, 3, 4, 5, 6, 7})

static inline F8 vmin(F8 a, F8 b) { return (F8)_mm256_min_ps((__m256)a, (__m256)b); }
static inline F8 vmax(F8 a, F8 b) { return (F8)_mm256_max_ps((__m256)a, (__m256)b); }
static inline F8 vsqrt(F8 a) { return (F8)_mm256_sqrt_ps((__m256)a); }
static inline F8 vfloor(F8 a) { return (F8)_mm256_floor_ps((__m256)a); }
static inline F8 vabs(F8 a) { return (F8)((I8)a & SI(0x7FFFFFFF)); }
static inline F8 sat(F8 a) { return vmin(vmax(a, S(0.0f)), S(1.0f)); }
static inline F8 sel(I8 m, F8 a, F8 b) { return (F8)_mm256_blendv_ps((__m256)b, (__m256)a, (__m256)m); }
static inline F8 tof(I8 a) { return (F8)_mm256_cvtepi32_ps((__m256i)a); }
static inline I8 toi(F8 a) { return (I8)_mm256_cvttps_epi32((__m256)a); }
/* p[i], lane by lane: on many CPUs one `vgatherdps` costs more than this. */
static inline I8 gather32(const void *from, I8 i) {
    const int32_t *p = from;
    return (I8){p[i[0]], p[i[1]], p[i[2]], p[i[3]], p[i[4]], p[i[5]], p[i[6]], p[i[7]]};
}
static inline F8 gather(const float *p, I8 i) { return (F8){p[i[0]], p[i[1]], p[i[2]], p[i[3]], p[i[4]], p[i[5]], p[i[6]], p[i[7]]}; }
/* A value per face tag: most groups of 8 pixels are on one face. */
static inline F8 by_tag(const float *p, I8 tag, int same) { return same ? S(p[tag[0]]) : gather(p, tag); }
/* p[i], p[i + 1] and p[i + 2] of each lane: 8 loads of 4 and a transpose. */
static inline void triples(const float *p, I8 i, F8 o[3]) {
#define PAIR(a, b) _mm256_insertf128_ps(_mm256_castps128_ps256(_mm_loadu_ps(p + i[a])), _mm_loadu_ps(p + i[b]), 1)
    __m256 q0 = PAIR(0, 4), q1 = PAIR(1, 5), q2 = PAIR(2, 6), q3 = PAIR(3, 7);
    __m256 a = _mm256_unpacklo_ps(q0, q1), b = _mm256_unpackhi_ps(q0, q1), c = _mm256_unpacklo_ps(q2, q3), d = _mm256_unpackhi_ps(q2, q3);
    o[0] = (F8)_mm256_shuffle_ps(a, c, 0x44);
    o[1] = (F8)_mm256_shuffle_ps(a, c, 0xEE);
    o[2] = (F8)_mm256_shuffle_ps(b, d, 0x44);
}
static inline int any(I8 m) { return _mm256_movemask_ps((__m256)m); }
static inline F8 mix(F8 a, F8 b, F8 t) { return a + (b - a) * t; }
static inline F8 dot3(V3 a, const float *b) { return a.x * S(b[0]) + a.y * S(b[1]) + a.z * S(b[2]); }
static inline float sum(F8 v) {
    __m128 q = _mm_add_ps(_mm256_castps256_ps128((__m256)v), _mm256_extractf128_ps((__m256)v, 1));
    q = _mm_add_ps(q, _mm_movehl_ps(q, q));
    return _mm_cvtss_f32(_mm_add_ss(q, _mm_movehdup_ps(q)));
}

/* Filmic tone curve, then back from linear to screen. */
static inline F8 tone(F8 x) {
    F8 y = (x * (S(2.51f) * x + S(0.03f))) / (x * (S(2.43f) * x + S(0.59f)) + S(0.14f));
    return vsqrt(sat(y));
}

static inline I8 pack(F8 r, F8 g, F8 b) {
    const F8 k = S(255.0f), h = S(0.5f);
    return toi(r * k + h) << 16 | toi(g * k + h) << 8 | toi(b * k + h);
}

static inline F8 channel(I8 c, int s) {
    F8 v = tof((c >> s) & SI(255)) * S(1.0f / 255.0f);
    return v * v;
}

/* Light of the sky along a direction: `dy` its height, `vl` its cosine with
 * the sun. */
static inline V3 sky_color(const Vivid *c, F8 dy, F8 vl) {
    F8 t = vsqrt(sat(dy * S(1.8f)));
    F8 p = vmax(vl, S(0.0f)), p2 = p * p, p4 = p2 * p2, p8 = p4 * p4, p32 = p8 * p8 * p8 * p8;
    F8 g = p8 * S(0.16f) + p32 * S(0.5f) + p32 * p32 * p32 * p32 * S(1.1f);
    return (V3){mix(S(c->horizon[0]), S(c->zenith[0]), t) + S(c->glow[0]) * g,
                mix(S(c->horizon[1]), S(c->zenith[1]), t) + S(c->glow[1]) * g,
                mix(S(c->horizon[2]), S(c->zenith[2]), t) + S(c->glow[2]) * g};
}

/* Where 8 pixels look (depth 1): that of their row, and then each. */
static inline V3 row_ray(const Vivid *c, uint32_t y) {
    const F8 a = S((c->cy - (float)y - 0.5f) / c->fpx);
    return (V3){S(c->f[0]) + S(c->u[0]) * a, S(c->f[1]) + S(c->u[1]) * a, S(c->f[2]) + S(c->u[2]) * a};
}
static inline V3 pixel_ray(const Vivid *c, V3 row, uint32_t x) {
    const F8 a = (S((float)x) + LANES + S(0.5f - c->cx)) / S(c->fpx);
    return (V3){row.x + S(c->r[0]) * a, row.y + S(c->r[1]) * a, row.z + S(c->r[2]) * a};
}

/* How much haze there is before depth z. */
static inline F8 haze_at(const Vivid *c, F8 z) {
    const F8 f = sat((z - S(c->fog_start)) * S(c->fog_scale));
    return f * f * (S(3.0f) - S(2.0f) * f);
}

/* Sunlight that arrives at texel (u, v), height h: 3x3 taps, weighted so
 * that the edge moves smoothly. 1 outside the map. */
static inline F8 shadow(const Vivid *c, F8 u, F8 v, F8 h, I8 *inside) {
    const int32_t n = c->shadow_n;
    F8 fu = vfloor(u - S(0.5f)), fv = vfloor(v - S(0.5f));
    F8 tu = u - S(0.5f) - fu, tv = v - S(0.5f) - fv;
    I8 iu = toi(fu), iv = toi(fv);
    I8 in = (iu >= 1) & (iv >= 1) & (iu < n - 3) & (iv < n - 3);
    *inside = in;
    I8 at = (iv * n + iu) & in;
    F8 wu[3] = {S(1.0f) - tu, S(1.0f), tu}, wv[3] = {S(1.0f) - tv, S(1.0f), tv};
    F8 lit = S(0.0f);
    for (int j = 0; j < 3; j++) {
        F8 row = S(0.0f), tap[3];
        triples(c->shadow + j * n, at, tap);
        for (int i = 0; i < 3; i++) row += (F8)((I8)wu[i] & (tap[i] <= h));
        lit += row * wv[j];
    }
    return lit * S(0.25f);
}

/* How much of a light arrives at points (relative to the camera): between
 * the 8 cells around each, without those that are solid. So walls neither
 * darken what is in front of them nor let light through. `face`: 0 to 5 if
 * all are in front of faces of blocks that look that way: those points are
 * at the middle of their cells along one axis, and half the cells are enough. */
static inline F8 arrives(const Light *q, V3 p, int face) {
    const F8 hi = S(30.99f), zero = S(0.0f), half = S(0.5f);
    F8 x = vmin(vmax(p.x - S(q->corner[0]) - half, zero), hi), y = vmin(vmax(p.y - S(q->corner[1]) - half, zero), hi), z = vmin(vmax(p.z - S(q->corner[2]) - half, zero), hi);
    const int flat_y = face == 2 || face == 3, flat_z = face == 4 || face == 5;
    if (flat_y) y = vfloor(y + half);
    if (flat_z) z = vfloor(z + half);
    const I8 ix = toi(x), iy = toi(y), iz = toi(z), at = (iy * 32 + iz) * 32 + ix;
    /* Near the camera 8 pixels are between the same cells. */
    const int one = any(at == SI(at[0])) == 255;
    I8 v[4], differ = SI(0);
    for (int k = 0; k < 4; k++) {
        if ((flat_y && (k & 1)) || (flat_z && (k & 2))) continue;
        /* Two cells along x in one load: light | open << 8, twice. */
        const int next = (k & 1) * 1024 + (k >> 1) * 32;
        if (one) {
            int32_t pair;
            __builtin_memcpy(&pair, q->cells + at[0] + next, 4);
            v[k] = SI(pair);
        } else {
            for (int i = 0; i < 8; i++) __builtin_memcpy((char *)&v[k] + i * 4, q->cells + at[i] + next, 4);
        }
        differ |= (v[k] ^ v[k] >> 8) & SI(0xFF00FF);
    }
    /* All of it in every open cell, as almost everywhere: no need to blend. */
    if (_mm256_testz_si256((__m256i)differ, (__m256i)differ)) return S(1.0f);
    const F8 tx = x - tof(ix), ty = y - tof(iy), tz = z - tof(iz);
    const F8 wy[2] = {S(1.0f) - ty, ty}, wz[2] = {S(1.0f) - tz, tz};
    F8 light = zero, open = zero;
    for (int k = 0; k < 4; k++) {
        if ((flat_y && (k & 1)) || (flat_z && (k & 2))) continue;
        F8 w = wy[k & 1] * wz[k >> 1], w0 = w * (S(1.0f) - tx), w1 = w * tx;
        light += tof(v[k] & SI(255)) * w0 + tof((v[k] >> 16) & SI(255)) * w1;
        open += tof((v[k] >> 8) & SI(255)) * w0 + tof((v[k] >> 24) & SI(255)) * w1;
    }
    return light / vmax(open, S(1.0f));
}

void kbx_vivid_row(const Vivid *c, uint32_t *color, const uint32_t *mat, const float *depth, uint32_t y, float *bloom, uint8_t *solids) {
    const uint32_t w = c->width;
    const V3 base = row_ray(c, y);
    for (uint32_t x = 0; x < w; x += 8) {
        /* The buffers are padded to whole groups of 8. */
        I8 col = (I8)_mm256_loadu_si256((const __m256i *)(color + x));
        F8 iw = (F8)_mm256_loadu_ps(depth + x);
        V3 d = pixel_ray(c, base, x);
        F8 inv = S(1.0f) / vsqrt(d.x * d.x + d.y * d.y + d.z * d.z);
        F8 vl = dot3(d, c->sun_dir) * inv;
        V3 sky = sky_color(c, d.y * inv, vl);
        V3 out = sky;
        I8 solid = iw > S(0.0f);
        if (any(solid)) {
            solids[x / 8] = 1;
            F8 z = S(1.0f) / sel(solid, iw, S(1.0f));
            V3 p = {d.x * z, d.y * z, d.z * z};
            I8 m = (I8)_mm256_loadu_si256((const __m256i *)(mat + x));
            I8 tag = (col >> 24) & SI(255);
            F8 s = tof(m & SI(255)) * S(1.0f / 255.0f), b = tof((m >> 8) & SI(255)) * S(1.0f / 255.0f);
            F8 emit = tof((m >> 16) & SI(255)) * S(2.2f / 255.0f);
            const int same = any(tag == SI(tag[0])) == 255;
            F8 facing = by_tag(c->lambert, tag, same), up = by_tag(c->up, tag, same);
            /* Where there is no shadow map, the light level stands in. */
            F8 sun = s * s;
            if (c->shadow && any(solid & (facing > S(0.0f)))) {
                F8 su = dot3(p, c->su) + S(c->su[3]), sv = dot3(p, c->sv) + S(c->sv[3]);
                F8 h = dot3(p, c->sh) + S(c->sh[3]) + by_tag(c->bias, tag, same);
                I8 in;
                F8 lit = shadow(c, su, sv, h, &in);
                sun = sel(in, lit * (S(0.45f) + S(0.55f) * s), sun);
            }
            sun *= facing;
            F8 amb = s * s * S(0.75f) + s * S(0.25f);
            F8 lamp = b * b;
            V3 l;
            l.x = S(c->sun[0]) * sun + mix(S(c->ground[0]), S(c->sky[0]), up) * amb + S(c->lamp[0]) * lamp;
            l.y = S(c->sun[1]) * sun + mix(S(c->ground[1]), S(c->sky[1]), up) * amb + S(c->lamp[1]) * lamp;
            l.z = S(c->sun[2]) * sun + mix(S(c->ground[2]), S(c->sky[2]), up) * amb + S(c->lamp[2]) * lamp;
            for (uint32_t k = 0; k < c->lights_n; k++) {
                const Light *q = &c->lights[k];
                if ((float)x > q->x1 || (float)(x + 8) < q->x0) continue;
                V3 t = {S(q->pos[0]) - p.x, S(q->pos[1]) - p.y, S(q->pos[2]) - p.z};
                F8 d2 = t.x * t.x + t.y * t.y + t.z * t.z;
                I8 near = solid & (d2 < S(q->radius * q->radius));
                if (!any(near)) continue;
                F8 fall = S(1.0f) - d2 * S(1.0f / (q->radius * q->radius));
                I8 t3 = tag * 3;
                F8 nl = (t.x * by_tag(c->normals, t3, same) + t.y * by_tag(c->normals + 1, t3, same) + t.z * by_tag(c->normals + 2, t3, same)) / vsqrt(d2 + S(0.01f));
                F8 seen = fall * fall * (S(0.25f) + S(0.75f) * vmax(nl, S(0.0f))) / (S(1.0f) + d2 * S(0.12f));
                if (q->cells) {
                    /* The air in front of the surface. */
                    const F8 h = S(0.5f);
                    seen *= arrives(q, (V3){p.x + by_tag(c->normals, t3, same) * h, p.y + by_tag(c->normals + 1, t3, same) * h, p.z + by_tag(c->normals + 2, t3, same) * h}, same ? tag[0] : -1);
                }
                F8 a = (F8)((I8)seen & near);
                l.x += S(q->col[0]) * a;
                l.y += S(q->col[1]) * a;
                l.z += S(q->col[2]) * a;
            }
            V3 lit = {channel(col, 16) * (l.x + emit), channel(col, 8) * (l.y + emit), channel(col, 0) * (l.z + emit)};
            /* Haze: the colour of the sky at the horizon, with the sun's glow. */
            const F8 fog = haze_at(c, z);
            V3 haze = sky_color(c, S(0.0f), vl);
            lit.x = mix(lit.x, haze.x, fog);
            lit.y = mix(lit.y, haze.y, fog);
            lit.z = mix(lit.z, haze.z, fog);
            out = (V3){sel(solid, lit.x, sky.x), sel(solid, lit.y, sky.y), sel(solid, lit.z, sky.z)};
        }
        const F8 e = S(c->exposure);
        out.x *= e;
        out.y *= e;
        out.z *= e;
        /* Very bright colours lose some of their hue, as on film. */
        F8 lum = out.x * S(0.25f) + out.y * S(0.6f) + out.z * S(0.15f);
        F8 wash = S(0.12f) + S(0.22f) * sat(lum * S(0.7f));
        out.x = mix(out.x, lum, wash);
        out.y = mix(out.y, lum, wash);
        out.z = mix(out.z, lum, wash);
        const F8 over = S(1.1f), zero = S(0.0f);
        bloom[x / 8 * 3] += sum(vmax(out.x - over, zero));
        bloom[x / 8 * 3 + 1] += sum(vmax(out.y - over, zero));
        bloom[x / 8 * 3 + 2] += sum(vmax(out.z - over, zero));
        _mm256_storeu_si256((__m256i *)(color + x), (__m256i)pack(tone(out.x), tone(out.y), tone(out.z)));
    }
}

/* sin(x), |error| < 0.002: enough for waves. */
static inline F8 vsin(F8 x) {
    F8 t = x * S(0.15915494f);
    t = t - vfloor(t + S(0.5f));
    F8 y = t * (S(8.0f) - S(16.0f) * vabs(t));
    return y * (S(0.775f) + S(0.225f) * vabs(y));
}

/* Water over a finished row. `water`: 1/z of the nearest surface, 0 = none;
 * `wmat`: its sky light. `all` and `all_depth` are the whole image: what
 * is mirrored is read from pixels without water, which nobody writes.
 * Returns how many groups of 8 pixels have the surface of some water. */
int32_t kbx_vivid_water_row(const Vivid *c, uint32_t *color, const float *depth, const float *water, const uint32_t *wmat, const uint32_t *all,
                         const float *all_depth, const float *all_water, uint32_t stride, uint32_t y, float *bloom) {
    int32_t surface = 0;
    const uint32_t w = c->width;
    const V3 base = row_ray(c, y);
    for (uint32_t x = 0; x < w; x += 8) {
        F8 wiw = (F8)_mm256_loadu_ps(water + x);
        I8 wet = wiw > S(0.0f);
        if (!any(wet)) continue;
        F8 iw = (F8)_mm256_loadu_ps(depth + x);
        I8 under = (I8)_mm256_loadu_si256((const __m256i *)(color + x));
        I8 m = (I8)_mm256_loadu_si256((const __m256i *)(wmat + x));
        F8 s = tof(m & SI(255)) * S(1.0f / 255.0f);
        I8 top = ((m >> 24) & SI(255)) == 2;
        surface += any(wet & top) != 0;
        V3 d = pixel_ray(c, base, x);
        F8 len = vsqrt(d.x * d.x + d.y * d.y + d.z * d.z), inv = S(1.0f) / len;
        F8 z = S(1.0f) / sel(wet, wiw, S(1.0f));
        V3 p = {d.x * z, d.y * z, d.z * z};
        V3 v = {d.x * inv, d.y * inv, d.z * inv};

        /* Waves: the slope of a few travelling sines, calmer far away. */
        F8 wx = p.x + S(c->pos[0]), wz = p.z + S(c->pos[2]), t = S(c->time);
        F8 calm = S(1.0f) / (S(1.0f) + z * S(0.035f));
        F8 a1 = vsin(wx * S(0.9f) + wz * S(0.5f) + t * S(1.3f)), a2 = vsin(wz * S(1.3f) - wx * S(0.6f) + t * S(1.7f));
        F8 a3 = vsin((wx + wz) * S(2.7f) - t * S(2.3f)), a4 = vsin((wx - wz * S(0.7f)) * S(4.1f) + t * S(3.1f));
        F8 a5 = vsin((wx * S(1.0f) + wz * S(1.7f)) * S(6.3f) - t * S(4.0f));
        F8 nx = (a1 * S(0.026f) - a2 * S(0.016f) + a3 * S(0.026f) + a4 * S(0.030f) + a5 * S(0.022f)) * calm;
        F8 nz = (a1 * S(0.015f) + a2 * S(0.030f) + a3 * S(0.026f) - a4 * S(0.021f) + a5 * S(0.037f)) * calm;
        F8 ny = S(1.0f);
        F8 nn = S(1.0f) / vsqrt(nx * nx + ny + nz * nz);
        V3 n = {nx * nn, nn, nz * nn};

        F8 vn = v.x * n.x + v.y * n.y + v.z * n.z;
        V3 refl = {v.x - S(2.0f) * vn * n.x, vabs(v.y - S(2.0f) * vn * n.y), v.z - S(2.0f) * vn * n.z};
        F8 k = S(1.0f) - sat(-vn), k2 = k * k;
        F8 fresnel = S(0.03f) + S(0.97f) * k2 * k2 * k;
        fresnel = sel(top, fresnel, S(0.05f));

        /* What is mirrored: the sky, or what the ray meets on the screen. */
        F8 rl = dot3(refl, c->sun_dir);
        V3 mir = sky_color(c, refl.y, rl);
        mir.x = tone(mir.x * S(c->exposure));
        mir.y = tone(mir.y * S(c->exposure));
        mir.z = tone(mir.z * S(c->exposure));
        I8 want = wet & top & (fresnel > S(0.05f));
        const Mirror *w2 = c->mirror;
        if (w2) {
            /* Water at the height of the mirror image: what it shows in the
             * direction from its camera to a point a little further along
             * the mirrored ray, on the screen of the real one or not. */
            I8 on = want & (vabs(p.y - S(w2->plane)) < S(0.04f) + z * S(0.002f));
            if (any(on)) {
                const F8 far = S(14.0f);
                V3 q = {p.x + refl.x * far, p.y - S(2.0f * w2->plane) + refl.y * far, p.z + refl.z * far};
                F8 iz = S(w2->fpx) / vmax(dot3(q, w2->f), S(0.05f));
                F8 mx = S(w2->cx - 0.5f) + dot3(q, w2->r) * iz, my = S(w2->cy - 0.5f) - dot3(q, w2->u) * iz;
                mx = vmin(vmax(mx, S(0.0f)), S((float)(w2->width - 1) - 0.01f));
                my = vmin(vmax(my, S(0.0f)), S((float)(w2->height - 1) - 0.01f));
                I8 ix = toi(mx), iy = toi(my);
                F8 tx = mx - tof(ix), ty = my - tof(iy);
                I8 at = (iy * w2->width + ix) & on;
                const int *img = (const int *)w2->color;
                I8 t00 = gather32(img, at), t10 = gather32(img + 1, at);
                I8 t01 = gather32(img + w2->width, at), t11 = gather32(img + w2->width + 1, at);
                F8 *to[3] = {&mir.x, &mir.y, &mir.z};
                for (int k = 0; k < 3; k++) {
                    const int s8 = 16 - 8 * k;
#define CH(t) tof(((t) >> s8) & SI(255))
                    F8 v = mix(mix(CH(t00), CH(t10), tx), mix(CH(t01), CH(t11), tx), ty) * S(1.0f / 255.0f);
#undef CH
                    *to[k] = sel(on, v, *to[k]);
                }
                want &= ~on;
            }
        }
        F8 rr = dot3(refl, c->r), ru = dot3(refl, c->u), rf = dot3(refl, c->f);
        F8 px = dot3(p, c->r), py = dot3(p, c->u), pz = z;
        F8 reach = z * S(0.06f) + S(0.35f), dist = reach;
        I8 live = want;
        for (int step = 0; step < 10 && any(live); step++) {
            F8 qz = pz + rf * dist;
            live &= qz > S(0.2f);
            F8 iq = S(1.0f) / sel(live, qz, S(1.0f));
            F8 sx = S(c->cx) + (px + rr * dist) * S(c->fpx) * iq, sy = S(c->cy) - (py + ru * dist) * S(c->fpx) * iq;
            live &= (sx >= S(0.0f)) & (sy >= S(0.0f)) & (sx < S((float)w)) & (sy < S((float)c->height));
            /* Above all the terrain of its column there is only sky. */
            live &= sy >= gather(c->top, (toi(sel(live, sx, S(0.0f))) >> 3));
            if (!any(live)) break;
            I8 at = ((toi(sel(live, sy, S(0.0f))) * (int32_t)stride) + toi(sel(live, sx, S(0.0f)))) & live;
            F8 there = gather(all_depth, at);
            /* Behind what is drawn there, but not by much: that is it. */
            F8 tz = S(1.0f) / vmax(there, S(1e-6f));
            I8 hit = live & (there > iq) & (qz - tz < reach * S(2.5f));
            if (any(hit)) hit &= gather(all_water, at) == S(0.0f);
            if (any(hit)) {
                I8 c8 = gather32(all, at);
                /* Fades towards the edges of the screen. */
                F8 ex = vmin(sx, S((float)w) - sx) * S(12.0f / (float)w), ey = vmin(sy, S((float)c->height) - sy) * S(12.0f / (float)c->height);
                F8 edge = (F8)((I8)sat(vmin(ex, ey)) & hit);
                mir.x = mix(mir.x, tof((c8 >> 16) & SI(255)) * S(1.0f / 255.0f), edge);
                mir.y = mix(mir.y, tof((c8 >> 8) & SI(255)) * S(1.0f / 255.0f), edge);
                mir.z = mix(mir.z, tof(c8 & SI(255)) * S(1.0f / 255.0f), edge);
                live &= ~hit;
            }
            reach *= S(1.55f);
            dist += reach;
        }

        /* Looking through: deeper is darker and bluer. */
        F8 depth_m = sel(iw > S(0.0f), (S(1.0f) / vmax(iw, S(1e-6f)) - z) * len, S(40.0f));
        F8 thick = vmax(depth_m, S(0.0f));
        F8 keep_r = S(1.0f) / (S(1.0f) + thick * S(0.42f)), keep_g = S(1.0f) / (S(1.0f) + thick * S(0.13f)), keep_b = S(1.0f) / (S(1.0f) + thick * S(0.085f));
        F8 day = s * S(c->exposure);
        F8 deep_r = tone(S(c->sky[0] * 0.03f) * day), deep_g = tone((S(c->sky[1] * 0.11f) + S(c->sun[1] * 0.012f)) * day), deep_b = tone((S(c->sky[2] * 0.15f) + S(c->sun[2] * 0.016f)) * day);
        F8 r = mix(deep_r, tof((under >> 16) & SI(255)) * S(1.0f / 255.0f), keep_r);
        F8 g = mix(deep_g, tof((under >> 8) & SI(255)) * S(1.0f / 255.0f), keep_g);
        F8 b = mix(deep_b, tof(under & SI(255)) * S(1.0f / 255.0f), keep_b);

        /* In caves there is no sky to mirror. */
        F8 f = fresnel * (S(0.15f) + S(0.85f) * s);
        r = mix(r, mir.x, f);
        g = mix(g, mir.y, f);
        b = mix(b, mir.z, f);
        /* The sun on the waves. */
        F8 q = vmax(rl, S(0.0f)), q2 = q * q, q4 = q2 * q2, q8 = q4 * q4, q16 = q8 * q8, q64 = q16 * q16 * q16 * q16;
        F8 q256 = q64 * q64 * q64 * q64;
        F8 glint = (F8)((I8)(q256 * q256 * s * s) & top & wet);
        r += glint * S(c->sun[0] * 0.45f);
        g += glint * S(c->sun[1] * 0.45f);
        b += glint * S(c->sun[2] * 0.45f);
        bloom[x / 8 * 3] += sum(glint) * c->sun[0] * 0.5f;
        bloom[x / 8 * 3 + 1] += sum(glint) * c->sun[1] * 0.5f;
        bloom[x / 8 * 3 + 2] += sum(glint) * c->sun[2] * 0.5f;

        /* Haze, as on land. */
        const F8 fog = haze_at(c, z);
        V3 haze = sky_color(c, S(0.0f), v.x * S(c->sun_dir[0]) + v.y * S(c->sun_dir[1]) + v.z * S(c->sun_dir[2]));
        r = mix(sat(r), tone(haze.x * S(c->exposure)), fog);
        g = mix(sat(g), tone(haze.y * S(c->exposure)), fog);
        b = mix(sat(b), tone(haze.z * S(c->exposure)), fog);
        /* Only wet pixels: other rows may be reading the dry ones. */
        _mm256_maskstore_epi32((int *)(color + x), (__m256i)wet, (__m256i)pack(r, g, b));
    }
    return surface;
}

/* Adds the glow of one row: `glow` has one colour per 8 pixels, taken at
 * their centre (one more entry at each end), blended in between. C kept it
 * in language-competition round 18: x1.07 over ASM, x1.8 over Fortran. */
void kbx_vivid_glow_row(uint32_t *color, size_t w, const float *glow) {
    const F8 t = {0.5625f, 0.6875f, 0.8125f, 0.9375f, 0.0625f, 0.1875f, 0.3125f, 0.4375f};
    for (size_t k = 0; k * 8 < w; k++) {
        const float *a = glow + k * 3, *b = a + 3, *c = b + 3;
        /* Too weak to change any pixel (it would add less than 1/4 of a
         * step): most of a frame. The 9 values, 8 at once. */
        __m256 all = _mm256_loadu_ps(a);
        __m128 q = _mm_max_ps(_mm256_castps256_ps128(all), _mm256_extractf128_ps(all, 1));
        q = _mm_max_ps(q, _mm_movehl_ps(q, q));
        q = _mm_max_ss(_mm_max_ss(q, _mm_movehdup_ps(q)), _mm_load_ss(a + 8));
        if (_mm_cvtss_f32(q) < 1.0f / 1024.0f) continue;
        I8 p = (I8)_mm256_loadu_si256((const __m256i *)(color + k * 8));
        F8 o[3];
        for (int j = 0; j < 3; j++) {
            F8 from = {a[j], a[j], a[j], a[j], b[j], b[j], b[j], b[j]}, to = {b[j], b[j], b[j], b[j], c[j], c[j], c[j], c[j]};
            F8 v = tof((p >> (16 - 8 * j)) & SI(255)) * S(1.0f / 255.0f);
            o[j] = v + (S(1.0f) - v) * sat(mix(from, to, t));
        }
        _mm256_storeu_si256((__m256i *)(color + k * 8), (__m256i)pack(o[0], o[1], o[2]));
    }
}

/* Shafts of the sun, for row `y` of a w x h image of 8x8 tiles: how much
 * open sky lies between each tile and the sun (at tile sx, sy), weaker with
 * distance, added to `out` (3 per tile). Winner of language-competition
 * round 17: x1.11 over Fortran, x2.5 over Rust. */
void kbx_vivid_shafts_row(const float *open, float *out, int32_t w, int32_t h, int32_t y, float sx, float sy, float strength, const float *glow) {
    enum { STEPS = 20 };
    for (int x = 0; x < w; x++) {
        float px = (float)x + 0.5f, py = (float)y + 0.5f;
        float dx = (sx - px) / (float)STEPS, dy = (sy - py) / (float)STEPS, light = 0.0f;
        for (int k = 1; k <= STEPS; k++) {
            float qx = px + dx * (float)k, qy = py + dy * (float)k;
            if (qx >= 0.0f && qy >= 0.0f && (int)qx < w && (int)qy < h)
                light = light + open[(int)qy * w + (int)qx] * (1.0f - 0.5f * (float)k / (float)STEPS);
        }
        float fx = (sx - px) / (float)w, fy = (sy - py) / (float)h;
        float m = 1.0f - __builtin_sqrtf(fx * fx + fy * fy) * 0.9f;
        m = m > 0.0f ? m : 0.0f;
        float a = light / (float)STEPS * strength * (m * m);
        for (int c = 0; c < 3; c++) out[x * 3 + c] = out[x * 3 + c] + glow[c] * a;
    }
}

#pragma clang attribute pop
