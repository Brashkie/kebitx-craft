/* Colour grading of one row, in C: winner of language-competition round 5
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
