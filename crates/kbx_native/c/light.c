/* Kebitx native: voxel light propagation (sky + block light) over a 3x3-column
 * region, 48 x 128 x 48 cells, layout x fastest, then z, then y.
 *
 * Same algorithm as the Rust reference (kbx_voxel::light): direct sunlight
 * columns, seeding where light can spread sideways, then a BFS flood with a
 * ring queue in which each cell appears at most once ("in queue" flags).
 * The result is the unique fixed point of the propagation, so it is
 * identical to the reference regardless of visiting order. */

#include <stdint.h>
#include <string.h>

#define RW 48
#define H 128
#define LAYER (RW * RW)
#define RVOL (LAYER * H)

typedef struct {
    uint32_t *q;
    uint8_t *inq;
    uint32_t head, len;
} Queue;

static inline void push(Queue *Q, uint32_t i) {
    if (!Q->inq[i]) {
        Q->inq[i] = 1;
        uint32_t t = Q->head + Q->len;
        if (t >= RVOL) t -= RVOL;
        Q->q[t] = i;
        Q->len++;
    }
}

static void flood(const uint8_t *restrict blocks, uint8_t *restrict light, Queue *Q,
                  const uint8_t *restrict opacity) {
    while (Q->len) {
        uint32_t i = Q->q[Q->head];
        if (++Q->head == RVOL) Q->head = 0;
        Q->len--;
        Q->inq[i] = 0;
        uint8_t l = light[i];
        if (l <= 1) continue;
        uint32_t x = i % RW, z = (i / RW) % RW, y = i / LAYER;
        uint32_t nb[6];
        int k = 0;
        if (x > 0) nb[k++] = i - 1;
        if (x + 1 < RW) nb[k++] = i + 1;
        if (z > 0) nb[k++] = i - RW;
        if (z + 1 < RW) nb[k++] = i + RW;
        if (y > 0) nb[k++] = i - LAYER;
        if (y + 1 < H) nb[k++] = i + LAYER;
        for (int j = 0; j < k; j++) {
            uint32_t n = nb[j];
            uint8_t op = opacity[blocks[n]];
            if (op >= 15) continue;
            int nl = (int)l - 1 - (int)op;
            if (nl > (int)light[n]) {
                light[n] = (uint8_t)nl;
                push(Q, n);
            }
        }
    }
}

void kbx_light_c(const uint8_t *restrict blocks, uint8_t *restrict sky, uint8_t *restrict blk,
                 uint32_t *queue, uint8_t *inq, const uint8_t *restrict opacity,
                 const uint8_t *restrict emission) {
    /* Invariant: `inq` is all zero on entry and on exit (every queued cell
     * is unflagged when popped, and each flood empties the queue), so it is
     * not cleared here: the caller zeroes it once when allocating. */
    Queue Q = {queue, inq, 0, 0};

    /* 1. Direct sunlight, layer by layer from the top: all 2304 columns
     * advance together, so memory is read sequentially (a column-by-column
     * walk touches a new cache line per cell). The same pass records the
     * highest non-air block of each column (`ctop`, -1 = none). */
    /* (a) Highest non-air block of every column (-1 = all air): rows from
     *     the top, branch-free so the compiler vectorizes it; stops once
     *     every column has been found. */
    int16_t ctop[LAYER];
    for (uint32_t c = 0; c < LAYER; c++) ctop[c] = -1;
    for (int y = H - 1; y >= 0; y--) {
        const uint8_t *row = blocks + (uint32_t)y * LAYER;
        int16_t missing = 0;
        for (uint32_t c = 0; c < LAYER; c++) {
            int16_t found = (int16_t)((ctop[c] < 0) & (row[c] != 0));
            ctop[c] = found ? (int16_t)y : ctop[c];
            missing |= (int16_t)(ctop[c] < 0);
        }
        if (!missing) break;
    }
    /* (b) Everything above a column's top is open sky: 15. Below: 0 for
     *     now. Whole layers at a time, branch-free (vectorized). */
    for (uint32_t y = 0; y < H; y++) {
        uint8_t *srow = sky + y * LAYER;
        for (uint32_t c = 0; c < LAYER; c++) srow[c] = ((int)y > ctop[c]) ? 15 : 0;
    }
    /* (c) From each column's top down, through see-through blocks (water,
     *     leaves, glass) until blocked. On land the top block is opaque and
     *     this stops at once. */
    int16_t lowlit[LAYER]; /* lowest directly lit cell of each column */
    for (uint32_t c = 0; c < LAYER; c++) {
        uint8_t l = 15;
        int low = ctop[c] + 1;
        for (int y = ctop[c]; y >= 0; y--) {
            uint32_t i = (uint32_t)y * LAYER + c;
            uint8_t op = opacity[blocks[i]];
            if (op >= 15) break;
            l = l > op ? (uint8_t)(l - op) : 0;
            if (l == 0) break;
            sky[i] = l;
            low = y;
        }
        lowlit[c] = (int16_t)low;
    }
    int top = -1;
    for (uint32_t c = 0; c < LAYER; c++)
        if (ctop[c] > top) top = ctop[c];

    /* 2. Seeds: lit cells next to darker open cells (sideways).
     * Exact pruning: a cell above the tops of its own column and of its 4
     * neighbours sees sky 15 all around, so it can never be a seed; each
     * column is scanned only up to that height. */
    uint32_t y_max = (uint32_t)(top + 1 < H - 1 ? top + 1 : H - 1);
    int16_t lim[LAYER];
    for (uint32_t z = 0; z < RW; z++) {
        for (uint32_t x = 0; x < RW; x++) {
            uint32_t c = z * RW + x;
            int m = ctop[c];
            if (x > 0 && ctop[c - 1] > m) m = ctop[c - 1];
            if (x + 1 < RW && ctop[c + 1] > m) m = ctop[c + 1];
            if (z > 0 && ctop[c - RW] > m) m = ctop[c - RW];
            if (z + 1 < RW && ctop[c + RW] > m) m = ctop[c + RW];
            lim[c] = (int16_t)m;
        }
    }
    /* Only cells between a column's lowest lit cell and its limit can be
     * seeds (below: sky 0 at this point; above: sky 15 all around). */
    for (uint32_t z = 0; z < RW; z++) {
        for (uint32_t x = 0; x < RW; x++) {
            uint32_t c = z * RW + x;
            for (int yy = lowlit[c]; yy <= lim[c]; yy++) {
                uint32_t y = (uint32_t)yy;
                uint32_t i = y * LAYER + c;
                uint8_t l = sky[i];
                if (l < 2) continue;
#define DARKER(n) (opacity[blocks[n]] < 15 && sky[n] + 1 < l)
                if ((x > 0 && DARKER(i - 1)) || (x + 1 < RW && DARKER(i + 1)) ||
                    (z > 0 && DARKER(i - RW)) || (z + 1 < RW && DARKER(i + RW)))
                    push(&Q, i);
#undef DARKER
            }
        }
    }
    flood(blocks, sky, &Q, opacity);

    /* 3. Block light from emitters (blocks only exist up to `top`).
     * Emitters are rare: first a vectorizable "is any emitter id present?"
     * sweep per emitting block type; the full scan runs only if one is. */
    memset(blk, 0, RVOL);
    uint32_t span = (y_max + 1) * LAYER;
    int any = 0;
    for (uint32_t id = 1; id < 256 && !any; id++) {
        if (!emission[id]) continue;
        uint8_t hit = 0;
        for (uint32_t i = 0; i < span; i++) hit |= (uint8_t)(blocks[i] == id);
        any = hit;
    }
    for (uint32_t i = 0; any && i < span; i++) {
        uint8_t e = emission[blocks[i]];
        if (e) {
            blk[i] = e;
            push(&Q, i);
        }
    }
    flood(blocks, blk, &Q, opacity);
}
