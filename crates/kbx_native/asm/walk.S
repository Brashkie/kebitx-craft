/* Visibility walk over 16^3 sections, AVX + BMI. Winner of language-
 * competition round 12 (x1.17 over the best Rust, x1.25 over C, x1.35 over
 * Zig): a breadth-first search with no unpredictable branches in its inner
 * loop. Every neighbour is tested against the five frustum planes at once and
 * written at the end of the queue; the queue only grows if it counts.
 * size_t kbx_asm_walk(const Walk *w)
 *   Walk: px py pz conn filled visited queue out (8 bytes each), side, count
 * A node is 8 bytes: cell index (4), x, z, entered face, directions taken. */
#include "abi.h"
    .intel_syntax noprefix
    RODATA
    .balign 16
/* per face: what to add to x (bits 0-7) and z (bits 8-15) */
DXZ: .long 1, 0xFF, 0, 0, 0x100, 0xFF00
    .text
    .globl kbx_asm_walk
    .balign 16
kbx_asm_walk:
#ifndef _WIN32
    mov     rcx, rdi
#endif
    push    rbx
    push    rbp
    push    rsi
    push    rdi
    push    r12
    push    r13
    push    r14
    push    r15
    sub     rsp, 56
    /* step per face */
    mov     eax, dword ptr [rcx + 64]
    shl     eax, 4
    mov     dword ptr [rsp + 0], 16
    mov     dword ptr [rsp + 4], -16
    mov     dword ptr [rsp + 8], 1
    mov     dword ptr [rsp + 12], -1
    mov     dword ptr [rsp + 16], eax
    neg     eax
    mov     dword ptr [rsp + 20], eax
    mov     rsi, qword ptr [rcx + 48]           /* head */
    mov     eax, dword ptr [rcx + 68]
    lea     rdi, [rsi + rax*8]                  /* tail */
    mov     r8, qword ptr [rcx]                 /* px */
    mov     r9, qword ptr [rcx + 8]             /* py */
    mov     r10, qword ptr [rcx + 16]           /* pz */
    mov     r11, qword ptr [rcx + 40]           /* visited */
    mov     r15, qword ptr [rcx + 56]           /* out */
    jmp     .Lwalk_next
    .balign 32
.Lwalk_node:
    mov     rax, qword ptr [rsi]                /* dirs:entered:z:x:at */
    add     rsi, 8
    mov     qword ptr [r15], rax
    mov     edx, eax                            /* at */
    mov     ebp, eax
    shr     edx, 4                              /* column */
    and     ebp, 15
    dec     ebp                                 /* y */
    mov     r12, qword ptr [rcx + 32]
    movzx   r12d, byte ptr [r12 + rdx]
    bt      r12d, ebp
    setc    bl
    movzx   ebx, bl
    lea     r15, [r15 + rbx*8]
    mov     r12, qword ptr [rcx + 24]
    lea     rbp, [rbp + rdx*8]
    mov     r12, qword ptr [r12 + rbp*8]        /* connectivity */
    rorx    r13, rax, 48
    movzx   ebx, r13b                           /* entered */
    movzx   ebp, r13w
    shr     ebp, 8                              /* dirs */
    lea     edx, [rbx + rbx*2]
    add     edx, edx
    shrx    r12, r12, rdx
    mov     edx, 63
    cmp     ebx, 7
    cmove   r12d, edx
    mov     edx, ebp
    and     edx, 21
    add     edx, edx
    mov     ebx, ebp
    and     ebx, 42
    shr     ebx, 1
    or      edx, ebx
    and     r12d, 63
    andn    r12d, edx, r12d                     /* faces to try */
    jz      .Lwalk_next
    mov     r13, rax
    shr     r13, 32                             /* dirs:entered:z:x */
.Lwalk_face:
    tzcnt   ebx, r12d                           /* face */
    mov     edx, dword ptr [rsp + rbx*4]
    add     edx, eax                            /* at */
    lea     r14, [rip + DXZ]
    mov     r14d, dword ptr [r14 + rbx*4]
    add     r14b, r13b                          /* x */
    movzx   ebp, r14b
    shl     ebp, 5
    vmovups ymm0, ymmword ptr [r8 + rbp]
    mov     ebp, edx
    and     ebp, 15
    shl     ebp, 5
    vaddps  ymm0, ymm0, ymmword ptr [r9 + rbp]
    mov     ebp, r13d
    and     ebp, 0xFF00
    add     r14d, ebp                           /* z:x (z in bits 8-15) */
    movzx   ebp, r14w
    movzx   r14d, r14w
    shr     ebp, 8
    shl     ebp, 5
    vaddps  ymm0, ymm0, ymmword ptr [r10 + rbp]
    /* the new node */
    mov     ebp, ebx
    xor     ebp, 1
    shl     ebp, 16
    or      r14d, ebp
    mov     ebp, r13d
    and     ebp, 0xFF000000
    or      r14d, ebp
    add     ebx, 24
    bts     r14d, ebx
    mov     dword ptr [rdi], edx
    mov     dword ptr [rdi + 4], r14d
    vmovmskps ebx, ymm0
    movzx   ebp, byte ptr [r11 + rdx]
    mov     byte ptr [r11 + rdx], 1
    lea     r14, [rdi + 8]
    or      ebx, ebp
    cmovz   rdi, r14
    blsr    r12d, r12d
    jnz     .Lwalk_face
.Lwalk_next:
    cmp     rsi, rdi
    jb      .Lwalk_node
    mov     rax, r15
    sub     rax, qword ptr [rcx + 56]
    shr     rax, 3
    add     rsp, 56
    pop     r15
    pop     r14
    pop     r13
    pop     r12
    pop     rdi
    pop     rsi
    pop     rbp
    pop     rbx
    vzeroupper
    ret
