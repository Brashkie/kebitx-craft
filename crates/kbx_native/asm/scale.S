/* Nearest-neighbour enlargement of one pixel row, AVX2. Winner of
 * language-competition round 8 (x1.17 over C and Rust intrinsics): dst[i] = src[(i * step) >> 16].
 * void kbx_asm_scale_row(uint32_t *dst, size_t n, const uint32_t *src,
 *                        size_t src_w, uint32_t step)
 * step <= 65536 (enlarging): 8 output pixels come from at most 8 adjacent
 * input pixels, so one load and one vpermd replace 8 loads (no gather). */
#include "abi.h"
    .intel_syntax noprefix
    RODATA
    .balign 32
IOTA: .long 0, 1, 2, 3, 4, 5, 6, 7

    .text
    .globl kbx_asm_scale_row
    .balign 16
kbx_asm_scale_row:
#ifdef _WIN32
    mov     r10d, dword ptr [rsp + 40]
#else
    mov     r10d, r8d
    mov     r9, rcx
    mov     r8, rdx
    mov     rdx, rsi
    mov     rcx, rdi
#endif
    vmovd   xmm1, r10d
    vpbroadcastd ymm1, xmm1
    vpmulld ymm2, ymm1, ymmword ptr [rip + IOTA]  /* 16.16 positions */
    vpslld  ymm1, ymm1, 3                         /* 8 * step */
    sub     r9, 8                                 /* last base with 8 pixels */
.Lscale8:
    cmp     rdx, 8
    jb      .Lscale_tail
    vpsrld  ymm3, ymm2, 16
    vmovd   eax, xmm3
    cmp     rax, r9
    jg      .Lscale_tail
    vpbroadcastd ymm4, xmm3
    vpsubd  ymm3, ymm3, ymm4
    vpermd  ymm3, ymm3, ymmword ptr [r8 + rax*4]
    vmovdqu ymmword ptr [rcx], ymm3
    vpaddd  ymm2, ymm2, ymm1
    add     rcx, 32
    sub     rdx, 8
    jmp     .Lscale8
.Lscale_tail:
    vmovd   r11d, xmm2
    test    rdx, rdx
    jz      .Lscale_done
.Lscale1:
    mov     eax, r11d
    shr     eax, 16
    mov     eax, dword ptr [r8 + rax*4]
    mov     dword ptr [rcx], eax
    add     rcx, 4
    add     r11d, r10d
    dec     rdx
    jnz     .Lscale1
.Lscale_done:
    vzeroupper
    ret
