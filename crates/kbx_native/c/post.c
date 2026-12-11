/* Colour grading and clouds, one row at a time.
 *
 * Grading, in C: winner of language-competition round 5
 * (x1.55 over Rust, which was deleted; the AVX2 gather version in ASM lost
 * as well). Exact per channel: (lut[c] * v) >> 8, v = vig_x * vy >> 8. */
#include <stddef.h>
#include <stdint.h>

/* lut: 3 x 256 pre-shifted channel tables (r<<16, g<<8, b). */
void kbx_c_grade_row(uint32_t *row, size_t n, const uint32_t *lut, const uint16_t *vig_x, uint32_t vy) {
    const uint32_t *lr = lut, *lg = lut + 256, *lb = lut + 512;
    for (size_t x = 0; x < n; x++) {
        uint32_t v = ((uint32_t)vig_x[x] * vy) >> 8;
        uint32_t c = row[x];
        uint32_t g = lr[(c >> 16) & 255] | lg[(c >> 8) & 255] | lb[c & 255];
        row[x] = ((((g & 0xFF00FFu) * v) >> 8) & 0xFF00FFu) | ((((g & 0xFF00u) * v) >> 8) & 0xFF00u);
    }
}

/* Clouds over the sky pixels (depth 0) of a row: `u, w` are the 16.16
 * fixed-point texel coordinates of the first pixel, `du, dw` the step per
 * pixel, `k` the row strength (0..=256), `cov` the size * size coverage map
 * (size a power of two). Winner of language-competition round 19: x1.11
 * over Rust (deleted), ahead of Fortran and of scalar ASM. */
void kbx_c_clouds_row(uint32_t *row, const float *depth, size_t n, const uint8_t *cov, size_t size, int32_t u, int32_t w, int32_t du, int32_t dw, uint32_t k, uint32_t color) {
    const size_t mask = size - 1;
    const uint32_t cr = color >> 16 & 255, cg = color >> 8 & 255, cb = color & 255;
    for (size_t i = 0; i < n; i++, u += du, w += dw) {
        if (depth[i] != 0.0f) continue;
        size_t iu = (size_t)(u >> 16), iw = (size_t)(w >> 16);
        uint32_t c00 = cov[(iw & mask) * size + (iu & mask)], c10 = cov[(iw & mask) * size + ((iu + 1) & mask)];
        uint32_t c01 = cov[((iw + 1) & mask) * size + (iu & mask)], c11 = cov[((iw + 1) & mask) * size + ((iu + 1) & mask)];
        if ((c00 | c10 | c01 | c11) == 0) continue;
        uint32_t tu = (uint32_t)(u >> 8 & 255), tw = (uint32_t)(w >> 8 & 255);
        uint32_t top = c00 * (256 - tu) + c10 * tu, bot = c01 * (256 - tu) + c11 * tu;
        uint32_t cover = (top * (256 - tw) + bot * tw) >> 16, a = (cover * k) >> 8, c = row[i];
        row[i] = ((((c >> 16 & 255) * (256 - a) + cr * a) >> 8) << 16) | ((((c >> 8 & 255) * (256 - a) + cg * a) >> 8) << 8) | (((c & 255) * (256 - a) + cb * a) >> 8);
    }
}
