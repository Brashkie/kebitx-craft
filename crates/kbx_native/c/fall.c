/* Rain and snow: drops in a box that repeats around the camera, drawn as
 * streaks behind what is nearer. Winner of language-competition round 21:
 * x1.02 to x1.1 over Zig, x1.2 over Rust, x2 to x3 over Fortran. Written
 * once and compiled twice (AVX2 and SSE4.1). */
#include <stdint.h>

typedef struct {
    float r[3], u[3], f[3], fpx, cx, cy;        /* camera */
    float shift[3], box[3], step[3];            /* offset of the pattern (in boxes), its size, a streak */
    float sway, phase, size, org[2];            /* snow swings; width; corner of `top` */
    int32_t w, h, y0, y1;                       /* image, and the rows to draw: y0..y1 */
    uint32_t color;
    float alpha;                                /* 0..256 */
    const float *top;                           /* 32 x 32 heights under which no drop gets */
} Fall;
typedef float F8 __attribute__((vector_size(32)));
typedef float F8u __attribute__((vector_size(32), aligned(4)));
typedef int32_t I8 __attribute__((vector_size(32)));
#define S(v) ((F8){v, v, v, v, v, v, v, v})
#define FLOOR(v) __builtin_elementwise_floor(v)
#define LOAD(p) (*(const F8u *)(p))

static inline __attribute__((always_inline)) uint32_t bits(I8 m) {
    const I8 k = m & (I8){1, 2, 4, 8, 16, 32, 64, 128};
    return (uint32_t)__builtin_reduce_or(k);
}

static inline __attribute__((always_inline)) void fall(const Fall *q, uint32_t *color, const float *depth, const float *seed, int32_t n) {
    const float dz = q->step[0] * q->f[0] + q->step[1] * q->f[1] + q->step[2] * q->f[2];
    const float dr = q->step[0] * q->r[0] + q->step[1] * q->r[1] + q->step[2] * q->r[2];
    const float du = q->step[0] * q->u[0] + q->step[1] * q->u[1] + q->step[2] * q->u[2];
    const float lim = (float)q->w + 64.0f, fh = (float)q->h, wide0 = q->size * q->fpx, far = q->box[0] * 0.5f;
    for (int i = 0; i < n; i += 8) {
        F8 hy = LOAD(seed + n + i);
        /* Every drop lives in a box that repeats: its place is a formula of
         * the time, nothing is kept between frames. */
        F8 x = LOAD(seed + i) + S(q->shift[0]), y = hy + S(q->shift[1]), z = LOAD(seed + 2 * n + i) + S(q->shift[2]);
        x = (x - FLOOR(x) - S(0.5f)) * S(q->box[0]); y = (y - FLOOR(y) - S(0.5f)) * S(q->box[1]); z = (z - FLOOR(z) - S(0.5f)) * S(q->box[2]);
        F8 t = hy * S(7.0f) + S(q->phase);
        t = t - FLOOR(t);
        x = x + (__builtin_elementwise_abs(t - S(0.5f)) * S(4.0f) - S(1.0f)) * S(q->sway);
        F8 vz = x * S(q->f[0]) + y * S(q->f[1]) + z * S(q->f[2]), vz2 = vz + S(dz);
        I8 ok = (vz > S(1.0f)) & (vz2 > S(1.0f));
        if (!bits(ok)) continue;
        F8 gx = FLOOR(x - S(q->org[0])), gz = FLOOR(z - S(q->org[1]));
        ok &= (gx >= S(0.0f)) & (gz >= S(0.0f)) & (gx < S(32.0f)) & (gz < S(32.0f));
        F8 iz = S(1.0f) / vz, iz2 = S(1.0f) / vz2;
        F8 vr = x * S(q->r[0]) + y * S(q->r[1]) + z * S(q->r[2]), vu = x * S(q->u[0]) + y * S(q->u[1]) + z * S(q->u[2]);
        F8 ax = S(q->cx) + vr * S(q->fpx) * iz, ay = S(q->cy) - vu * S(q->fpx) * iz;
        F8 bx = S(q->cx) + (vr + S(dr)) * S(q->fpx) * iz2, by = S(q->cy) - (vu + S(du)) * S(q->fpx) * iz2;
        /* Both ends in the image or one above it, and some of it in our rows. */
        ok &= (ay < S(fh)) & (by < S(fh)) & ((ay < S((float)q->y1)) | (by < S((float)q->y1))) & ((ay >= S((float)q->y0)) | (by >= S((float)q->y0))) & (ax > S(-64.0f)) & (ax < S(lim));
        F8 wd = S(wide0) * iz;
        F8 al = S(q->alpha) * __builtin_elementwise_min(wd, S(1.0f)) * (S(1.0f) - vz / S(far));
        ok &= al >= S(1.0f);
        uint32_t m = bits(ok);
        while (m) {
            int k = __builtin_ctz(m);
            m &= m - 1;
            if (y[k] < q->top[(int)(gz[k] * 32.0f + gx[k])]) continue;
            float x0 = ax[k], y0 = ay[k], x1 = bx[k], y1 = by[k], inv = iz[k];
            if (y1 < y0) { float s = y0; y0 = y1; y1 = s; s = x0; x0 = x1; x1 = s; }
            float len = y1 - y0, slope = (x1 - x0) / (len > 1.0f ? len : 1.0f), half = wd[k] * 0.5f;
            int ya = (int)(y0 > 0.0f ? y0 : 0.0f), yb = (int)y1, wide = (int)(wd[k] + 0.5f);
            yb = yb < q->y1 - 1 ? yb : q->y1 - 1;
            wide = wide > 1 ? wide : 1;
            uint32_t a = (uint32_t)al[k], b = 256 - a;
            /* 16.16 steps: one addition a row. */
            int32_t fx = (int32_t)((x0 + ((float)ya - y0) * slope - half) * 65536.0f), dx = (int32_t)(slope * 65536.0f);
            /* Rows of others are skipped in whole steps: the line is the same
             * whoever draws it. */
            if (ya < q->y0) {
                fx = (int32_t)((uint32_t)fx + (uint32_t)dx * (uint32_t)(q->y0 - ya));
                ya = q->y0;
            }
            const uint32_t rb1 = (q->color & 0xFF00FF) * a, g1 = (q->color & 0xFF00) * a;
            int64_t row = (int64_t)ya * q->w;
            for (int yy = ya; yy <= yb; yy++, fx += dx, row += q->w) {
                int xs = fx >> 16, xe = xs + wide;
                xs = xs > 0 ? xs : 0;
                xe = xe < q->w ? xe : q->w;
                for (int xx = xs; xx < xe; xx++) {
                    uint32_t *p = color + row + xx, c = *p;
                    uint32_t v = ((c & 0xFF00FF) * b + rb1) >> 8 & 0xFF00FF, g = ((c & 0xFF00) * b + g1) >> 8 & 0xFF00;
                    const int in = depth[row + xx] < inv;
                    *p = __builtin_unpredictable(in) ? v | g : c;
                }
            }
        }
    }
}

#if defined(__x86_64__)
__attribute__((target("avx2"))) void kbx_fall_avx2(const Fall *q, uint32_t *color, const float *depth, const float *seed, int32_t n) {
    fall(q, color, depth, seed, n);
}
__attribute__((target("sse4.1"))) void kbx_fall_sse41(const Fall *q, uint32_t *color, const float *depth, const float *seed, int32_t n) {
    fall(q, color, depth, seed, n);
}
#endif
/* Any CPU (ARM64; on x86-64, for the tests). */
void kbx_fall_port(const Fall *q, uint32_t *color, const float *depth, const float *seed, int32_t n) {
    fall(q, color, depth, seed, n);
}
