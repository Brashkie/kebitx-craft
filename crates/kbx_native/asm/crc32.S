/* CRC-32 (IEEE 802.3, reflected) by carry-less multiplication folding,
 * 64 bytes per iteration (language-competition round 5). Method and
 * constants: Intel, "Fast CRC Computation for Generic Polynomials Using
 * PCLMULQDQ Instruction" (2009).
 *
 * uint32_t kbx_asm_crc32_fold(uint32_t state, const uint8_t *buf, size_t len)
 *   len >= 64 and a multiple of 16; `state` and the result are the raw
 *   CRC register (the caller applies the initial / final inversion).
 * Requires PCLMULQDQ + AVX (VEX encodings allow unaligned memory). */
#include "abi.h"
    .intel_syntax noprefix
    RODATA
    .balign 16
K_R2R1:   .quad 0x0000000154442bd4, 0x00000001c6e41596
K_R4R3:   .quad 0x00000001751997d0, 0x00000000ccaa009e
K_R5:     .quad 0x0000000163cd6124, 0
K_POLY:   .quad 0x00000001db710641, 0x00000001f7011641
K_MASK32: .quad 0x00000000ffffffff, 0

    .text
    .globl kbx_asm_crc32_fold
    .balign 16
kbx_asm_crc32_fold:
#ifdef _WIN32
    /* state = ecx, buf = rdx, len = r8; xmm6-xmm8 are callee-saved. */
    sub     rsp, 56
    vmovdqu xmmword ptr [rsp], xmm6
    vmovdqu xmmword ptr [rsp + 16], xmm7
    vmovdqu xmmword ptr [rsp + 32], xmm8
#else
    mov     r8, rdx
    mov     rdx, rsi
    mov     ecx, edi
#endif
    vmovdqu xmm1, xmmword ptr [rdx]
    vmovdqu xmm2, xmmword ptr [rdx + 16]
    vmovdqu xmm3, xmmword ptr [rdx + 32]
    vmovdqu xmm4, xmmword ptr [rdx + 48]
    vmovd   xmm0, ecx
    vpxor   xmm1, xmm1, xmm0
    sub     r8, 64
    add     rdx, 64
    vmovdqu xmm0, xmmword ptr [rip + K_R2R1]
.Lfold64:
    cmp     r8, 64
    jb      .Lless64
    vpclmulqdq xmm5, xmm1, xmm0, 0x11
    vpclmulqdq xmm6, xmm2, xmm0, 0x11
    vpclmulqdq xmm7, xmm3, xmm0, 0x11
    vpclmulqdq xmm8, xmm4, xmm0, 0x11
    vpclmulqdq xmm1, xmm1, xmm0, 0x00
    vpclmulqdq xmm2, xmm2, xmm0, 0x00
    vpclmulqdq xmm3, xmm3, xmm0, 0x00
    vpclmulqdq xmm4, xmm4, xmm0, 0x00
    vpxor   xmm1, xmm1, xmm5
    vpxor   xmm2, xmm2, xmm6
    vpxor   xmm3, xmm3, xmm7
    vpxor   xmm4, xmm4, xmm8
    vpxor   xmm1, xmm1, xmmword ptr [rdx]
    vpxor   xmm2, xmm2, xmmword ptr [rdx + 16]
    vpxor   xmm3, xmm3, xmmword ptr [rdx + 32]
    vpxor   xmm4, xmm4, xmmword ptr [rdx + 48]
    sub     r8, 64
    add     rdx, 64
    jmp     .Lfold64
.Lless64:
    /* Fold the four lanes into one. */
    vmovdqu xmm0, xmmword ptr [rip + K_R4R3]
    vpclmulqdq xmm5, xmm1, xmm0, 0x11
    vpclmulqdq xmm1, xmm1, xmm0, 0x00
    vpxor   xmm1, xmm1, xmm5
    vpxor   xmm1, xmm1, xmm2
    vpclmulqdq xmm5, xmm1, xmm0, 0x11
    vpclmulqdq xmm1, xmm1, xmm0, 0x00
    vpxor   xmm1, xmm1, xmm5
    vpxor   xmm1, xmm1, xmm3
    vpclmulqdq xmm5, xmm1, xmm0, 0x11
    vpclmulqdq xmm1, xmm1, xmm0, 0x00
    vpxor   xmm1, xmm1, xmm5
    vpxor   xmm1, xmm1, xmm4
.Lfold16:
    cmp     r8, 16
    jb      .Lfinal
    vpclmulqdq xmm5, xmm1, xmm0, 0x11
    vpclmulqdq xmm1, xmm1, xmm0, 0x00
    vpxor   xmm1, xmm1, xmm5
    vpxor   xmm1, xmm1, xmmword ptr [rdx]
    sub     r8, 16
    add     rdx, 16
    jmp     .Lfold16
.Lfinal:
    /* 128 -> 64 bits (also appends 32 zero bits). */
    vpclmulqdq xmm0, xmm0, xmm1, 0x01
    vpsrldq xmm1, xmm1, 8
    vpxor   xmm1, xmm1, xmm0
    /* 64 -> 32 bits. */
    vmovdqa xmm2, xmm1
    vmovdqu xmm0, xmmword ptr [rip + K_R5]
    vmovdqu xmm3, xmmword ptr [rip + K_MASK32]
    vpsrldq xmm2, xmm2, 4
    vpand   xmm1, xmm1, xmm3
    vpclmulqdq xmm1, xmm1, xmm0, 0x00
    vpxor   xmm1, xmm1, xmm2
    /* Barrett reduction to the 32-bit remainder. */
    vmovdqu xmm0, xmmword ptr [rip + K_POLY]
    vmovdqa xmm2, xmm1
    vpand   xmm1, xmm1, xmm3
    vpclmulqdq xmm1, xmm1, xmm0, 0x10
    vpand   xmm1, xmm1, xmm3
    vpclmulqdq xmm1, xmm1, xmm0, 0x00
    vpxor   xmm1, xmm1, xmm2
    vpextrd eax, xmm1, 1
#ifdef _WIN32
    vmovdqu xmm6, xmmword ptr [rsp]
    vmovdqu xmm7, xmmword ptr [rsp + 16]
    vmovdqu xmm8, xmmword ptr [rsp + 32]
    add     rsp, 56
#endif
    ret
