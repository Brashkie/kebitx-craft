/* A row of 0x00RRGGBB pixels in the format of the screen, AVX2. Winner of
 * language-competition round 22: x1.08 to x1.3 over C, x2 over Zig and
 * Fortran, x3 to x7 over Rust.
 * void kbx_asm_pack_row(uint8_t *dst, const uint32_t *src, size_t n,
 *                       const struct pack *p)
 * struct pack { uint32_t right[3], left[3], mask[3], dither[8], bytes; }:
 * `dither` is added first (saturating), so that screens with few colours
 * show no steps; then each channel is shifted into its place. */
#include "abi.h"
    .intel_syntax noprefix
    .text
    .globl kbx_asm_pack_row
    .balign 16
kbx_asm_pack_row:
#ifndef _WIN32
    mov     r9, rcx
    mov     r8, rdx
    mov     rdx, rsi
    mov     rcx, rdi
#endif
    push rbx
    push rsi
    push rdi
    push r12
    mov eax, [r9 + 68]
    xor r10d, r10d
    cmp eax, 2
    je .Lp2
    cmp eax, 4
    je .Lp4
    jmp .Lptail
    .macro ONE off, dst
    vmovdqu ymm3, [rdx + r10*4 + \off]
    vpaddusb ymm3, ymm3, [r9 + 36]
    vmovd xmm4, dword ptr [r9]
    vpsrld \dst, ymm3, xmm4
    vmovd xmm4, dword ptr [r9 + 12]
    vpslld \dst, \dst, xmm4
    vpbroadcastd ymm4, dword ptr [r9 + 24]
    vpand \dst, \dst, ymm4
    .irp o, 4, 8
    vmovd xmm4, dword ptr [r9 + \o]
    vpsrld ymm5, ymm3, xmm4
    vmovd xmm4, dword ptr [r9 + 12 + \o]
    vpslld ymm5, ymm5, xmm4
    vpbroadcastd ymm4, dword ptr [r9 + 24 + \o]
    vpand ymm5, ymm5, ymm4
    vpor \dst, \dst, ymm5
    .endr
    .endm
.Lp2:
    lea r11, [r10 + 16]
    cmp r11, r8
    ja .Lptail
    ONE 0, ymm0
    ONE 32, ymm1
    vpackusdw ymm0, ymm0, ymm1
    vpermq ymm0, ymm0, 0xD8
    vmovdqu [rcx + r10*2], ymm0
    mov r10, r11
    jmp .Lp2
.Lp4:
    lea r11, [r10 + 8]
    cmp r11, r8
    ja .Lptail
    ONE 0, ymm0
    vmovdqu [rcx + r10*4], ymm0
    mov r10, r11
    jmp .Lp4
.Lptail:
    mov r11, r10
    imul r11, rax
    add r11, rcx
.Lpt:
    cmp r10, r8
    jae .Lpdone
    mov ebx, r10d
    and ebx, 7
    vmovd xmm0, dword ptr [rdx + r10*4]
    vmovd xmm1, dword ptr [r9 + rbx*4 + 36]
    vpaddusb xmm0, xmm0, xmm1
    vmovd esi, xmm0
    xor edi, edi
    .irp o, 0, 4, 8
    mov r12d, esi
    mov ecx, [r9 + \o]
    shr r12d, cl
    mov ecx, [r9 + 12 + \o]
    shl r12d, cl
    and r12d, [r9 + 24 + \o]
    or edi, r12d
    .endr
    mov ecx, eax
.Lpb:
    mov [r11], dil
    shr edi, 8
    inc r11
    dec ecx
    jnz .Lpb
    inc r10
    jmp .Lpt
.Lpdone:
    pop r12
    pop rdi
    pop rsi
    pop rbx
    vzeroupper
    ret
