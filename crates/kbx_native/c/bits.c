/* Rows of blocks to rows of bits and back, for the light (see
 * `fortran/flood.F90`). Language-competition round 23: as fast as Rust; ASM
 * was 1 us of 100 ahead in one of the two, not worth a second version for
 * CPUs without AVX2. Round 31 (blocks to bits, now also against Zig and
 * Fortran): the masks of each step kept apart and joined at the end made C
 * x1.3 faster, with and without AVX2, level with Zig, ASM and Rust; looking
 * a class byte up per block instead lost (x2.2 slower). This file is built
 * twice on x86-64 (WIDE says with which width), and once with PORT for any
 * CPU: plain C, the same results (ARM64; on x86-64, for the tests). */
#include <stdint.h>

enum { STRIDE = 50, PLANE = 50 * 130, SIDE = 48, LAYER = SIDE * SIDE };

#ifdef PORT
int32_t kbx_bits_rows_port(const uint8_t *blocks, int32_t layers, const uint8_t *sets, uint64_t *out) {
    uint8_t cls[256];
    for (int b = 0; b < 256; b++) {
        cls[b] = 0;
        for (int k = 0; k < 5; k++)
            cls[b] |= (uint8_t)((sets[k * 64 + (b >> 7) * 32 + (b & 15)] >> (b >> 4 & 7) & 1) << k);
    }
    uint8_t any = 0;
    for (int y = 0; y < layers; y++)
        for (int z = 0; z < SIDE; z++) {
            const uint8_t *row = blocks + (y * SIDE + z) * SIDE;
            uint64_t w[4] = {0, 0, 0, 0};
            for (int x = 0; x < SIDE; x++) {
                const uint8_t c = cls[row[x]];
                any |= c;
                for (int k = 0; k < 4; k++) w[k] |= (uint64_t)(c >> k & 1) << x;
            }
            for (int k = 0; k < 4; k++) out[k * PLANE + (y + 1) * STRIDE + z + 1] = w[k];
        }
    return (any & 16) != 0;
}

void kbx_bits_bytes_port(const uint64_t *planes, int32_t layers, uint8_t *out) {
    for (int y = 0; y < layers; y++)
        for (int z = 14; z < 34; z++) {
            const uint64_t *p = planes + (y + 1) * STRIDE + z + 1;
            uint8_t *o = out + (y * SIDE + z) * SIDE;
            for (int x = 0; x < SIDE; x++) {
                uint8_t v = 0;
                for (int k = 0; k < 4; k++) v |= (uint8_t)((p[k * PLANE] >> x & 1) << k);
                o[x] = v;
            }
        }
}
#else
#include <immintrin.h>

#ifdef WIDE
#define NAME(n) n##_avx2
typedef __m256i V;
#define W 32
#define LOAD(p) _mm256_loadu_si256((const void *)(p))
#define STORE(p, v) _mm256_storeu_si256((void *)(p), v)
#define ALL(v) _mm256_set1_epi8((char)(v))
#define ALL64(v) _mm256_set1_epi64x((long long)(v))
#define ALL32(v) _mm256_set1_epi32((int)(v))
#define OP(name, ...) _mm256_##name(__VA_ARGS__)
#define AND(a, b) _mm256_and_si256(a, b)
#define OR(a, b) _mm256_or_si256(a, b)
#define ZERO _mm256_setzero_si256()
#define NONE(v) _mm256_testz_si256(v, v)
#else
#define NAME(n) n##_sse41
typedef __m128i V;
#define W 16
#define LOAD(p) _mm_loadu_si128((const void *)(p))
#define STORE(p, v) _mm_storeu_si128((void *)(p), v)
#define ALL(v) _mm_set1_epi8((char)(v))
#define ALL64(v) _mm_set1_epi64x((long long)(v))
#define ALL32(v) _mm_set1_epi32((int)(v))
#define OP(name, ...) _mm_##name(__VA_ARGS__)
#define AND(a, b) _mm_and_si128(a, b)
#define OR(a, b) _mm_or_si128(a, b)
#define ZERO _mm_setzero_si128()
#define NONE(v) _mm_testz_si128(v, v)
#endif

#define BIT_OF_BYTE 0x8040201008040201ull

/* Which cells of the first `layers` layers belong to each of 4 sets of
 * blocks, a plane of bits each in `out`; returns whether there is any block
 * of a 5th set. `sets` has for each set 2 x 32 bytes: bit h % 8 of byte l of
 * half h / 8 says whether block h * 16 + l is in it (each 16 bytes twice), so
 * that one shuffle looks up as many blocks as fit. */
int32_t NAME(kbx_bits_rows)(const uint8_t *blocks, int32_t layers, const uint8_t *sets, uint64_t *out) {
    enum { STEPS = 96 / W };
    V t[5][2], fifth = ZERO;
    for (int k = 0; k < 10; k++) t[k / 2][k % 2] = LOAD(sets + k * 32);
    const V bit = ALL64(BIT_OF_BYTE), low = ALL(15);
    for (int y = 0; y < layers; y++)
        for (int z = 0; z < SIDE; z += 2) { /* two rows: 96 cells */
            uint32_t m[4][STEPS];
            for (int j = 0; j < STEPS; j++) {
                const V v = LOAD(blocks + (y * SIDE + z) * SIDE + j * W), lo = AND(v, low);
                const V hi = OP(shuffle_epi8, bit, AND(OP(srli_epi16, v, 4), low));
#define IN(c) AND(OP(blendv_epi8, OP(shuffle_epi8, t[c][0], lo), OP(shuffle_epi8, t[c][1], lo), v), hi)
                fifth = OR(fifth, IN(4));
                for (int c = 0; c < 4; c++)
                    m[c][j] = ~(uint32_t)OP(movemask_epi8, OP(cmpeq_epi8, IN(c), ZERO)) & (0xFFFFFFFFu >> (32 - W));
            }
            for (int c = 0; c < 4; c++) {
                unsigned __int128 two = 0;
                for (int j = 0; j < STEPS; j++) two |= (unsigned __int128)m[c][j] << (j * W);
                uint64_t *o = out + c * PLANE + (y + 1) * STRIDE + z + 1;
                o[0] = (uint64_t)two & ((1ull << SIDE) - 1);
                o[1] = (uint64_t)(two >> SIDE);
            }
        }
    return !NONE(fifth);
}

/* Four planes of bits to a byte per cell, 0..15; only rows z = 14..33,
 * the ones the flood works out (the other rows of `out` are left as they are). */
void NAME(kbx_bits_bytes)(const uint64_t *planes, int32_t layers, uint8_t *out) {
    static const uint8_t spread[32] = {0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3};
    const V sh = LOAD(spread), bit = ALL64(BIT_OF_BYTE);
    for (int r = 0; r < layers * 10; r++) {
        const int i = r / 10 * SIDE + 14 + r % 10 * 2;
        const uint64_t *p = planes + (i / SIDE + 1) * STRIDE + i % SIDE + 1;
        for (int at = 0; at < 96; at += W) {
            V o = ZERO;
            /* From the highest: what there is doubles and the next is added. */
            for (int k = 3; k >= 0; k--) {
                const uint64_t a = p[k * PLANE], b = p[k * PLANE + 1];
                const uint32_t w = at < 32 ? (uint32_t)a : at < 64 ? (uint32_t)(a >> 32) | (uint32_t)b << 16 : (uint32_t)(b >> 16);
                const V here = AND(OP(shuffle_epi8, ALL32(w >> at % 32), sh), bit);
                o = OP(sub_epi8, OP(add_epi8, o, o), OP(cmpeq_epi8, here, bit));
            }
            STORE(out + i * SIDE + at, o);
        }
    }
}
#endif
