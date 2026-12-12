/* Where the light of a lamp arrives, in a cube of 32^3 cells around it, AVX2.
 * Winner of language-competition round 20: sweep x1.22 over Fortran, x1.25
 * over Zig and C, x2.2 over Rust; merge x1.45 over C, x4.6 over Rust.
 *
 * void kbx_asm_light_sweep(u8 *vis, const u8 *air, const float frac[3],
 *                          i32 reach)
 * The light is `frac` inside cell (15, 15, 15); `air` is 255 where light
 * passes. Slab after slab away from the light (the slowest index), a cell
 * sees what its ray crosses one slab before: between four cells there, whose
 * mix is two separable blends in 8-bit steps. No ray is ever walked. */
#include "abi.h"
    .intel_syntax noprefix
    RODATA
    .balign 32
JJ: .float -14.5,-13.5,-12.5,-11.5,-10.5,-9.5,-8.5,-7.5,-6.5,-5.5,-4.5,-3.5,-2.5,-1.5,-0.5,0.5
    .float 1.5,2.5,3.5,4.5,5.5,6.5,7.5,8.5,9.5,10.5,11.5,12.5,13.5,14.5,15.5,16.5
IDS: .byte 15,14,13,12,11,10,9,8,7,6,5,4,3,2,1,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16
IDX: .byte 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
ABSF: .long 0x7FFFFFFF
C256: .float 256.0
HALF: .float 0.5
W256: .short 256,256
W128: .short 128,128
    .text
    .globl kbx_asm_light_sweep
/* frame: [rsp+0] cur rows 33*64 (first 16 bytes spare) ; 2112: h 32*64 ; 4160: wc 64 ; 4224: wb 64 ; 4288 saves */
    .balign 16
.Lweights: /* xmm0 = f, xmm1 = inv, rax = out (64 bytes) ; clobbers ymm2-5, r10 */
    vbroadcastss ymm0, xmm0
    vbroadcastss ymm1, xmm1
    lea r10, [rip + JJ]
    vbroadcastss ymm5, dword ptr [rip + ABSF]
    vbroadcastss ymm4, dword ptr [rip + C256]
    .irp o, 0, 64
    vmovaps ymm2, [r10 + \o]
    vmovaps ymm3, [r10 + \o + 32]
    vsubps ymm2, ymm2, ymm0
    vsubps ymm3, ymm3, ymm0
    vandps ymm2, ymm2, ymm5
    vandps ymm3, ymm3, ymm5
    vmulps ymm2, ymm2, ymm1
    vmulps ymm3, ymm3, ymm1
    vminps ymm2, ymm2, ymm4
    vminps ymm3, ymm3, ymm4
    vcvttps2dq ymm2, ymm2
    vcvttps2dq ymm3, ymm3
    vpackusdw ymm2, ymm2, ymm3
    vpermq ymm2, ymm2, 0xD8
    vmovdqa [rax + \o / 2], ymm2
    .endr
    ret
kbx_asm_light_sweep:
#ifndef _WIN32
    mov     r9, rcx
    mov     r8, rdx
    mov     rdx, rsi
    mov     rcx, rdi
#endif
    push rbp
    push rbx
    push rsi
    push rdi
    push r12
    push r13
    push r14
    push r15
    mov rbp, rsp
    or byte ptr [rsp - 4096], 0
    sub rsp, 4608
    and rsp, -64
    vmovups [rsp + 4288], xmm6
    vmovups [rsp + 4304], xmm7
    vmovups [rsp + 4320], xmm8
    vmovups [rsp + 4336], xmm9
    vmovups [rsp + 4352], xmm10
    vmovups [rsp + 4368], xmm11
    vmovups [rsp + 4384], xmm12
    mov rsi, rcx            /* vis */
    mov rdi, rdx            /* air */
    mov rbx, r8             /* fr */
    mov r15d, r9d           /* reach */
    /* sb in r14: rows >= sb look at b-1 */
    vmovss xmm0, [rip + HALF]
    mov r14d, 15
    mov eax, 16
    vucomiss xmm0, [rbx + 4]
    cmovbe r14d, eax
    /* ymm12: 0xFF in columns >= sc  ->  cmpgt(idx, sc-1) */
    mov ecx, 14
    mov eax, 15
    vucomiss xmm0, [rbx + 8]
    cmovbe ecx, eax
    vmovd xmm1, ecx
    vpbroadcastb ymm1, xmm1
    vmovdqa ymm12, [rip + IDX]
    vpcmpgtb ymm12, ymm12, ymm1
    vpbroadcastw ymm11, word ptr [rip + W128]
    vpbroadcastw ymm10, word ptr [rip + W256]
    mov r13d, 1             /* dir */
.Ldir:
    vpxor xmm0, xmm0, xmm0
    xor eax, eax
.Linit:
    vmovdqa [rsp + rax*2], ymm0
    vmovdqa [rsp + rax*2 + 32], ymm0
    vmovdqu ymm1, [rdi + rax + 15*1024]
    vmovdqu [rsp + rax*2 + 16], ymm1
    add eax, 32
    cmp eax, 1024
    jb .Linit
    mov byte ptr [rsp + 15*64 + 31], 255
    mov r12d, 1             /* s */
.Lslab:
    cmp r12d, r15d
    jg .Lnextdir
    mov eax, r13d
    add eax, 31
    shr eax, 1              /* 16 for +1, 15 for -1 */
    cmp r12d, eax
    jg .Lnextdir
    vmovss xmm1, [rip + HALF]
    vsubss xmm2, xmm1, [rbx]
    vmovss xmm3, [rbx]
    vsubss xmm3, xmm3, xmm1
    test r13d, r13d
    jns 1f
    vmovaps xmm2, xmm3
1:  vcvtsi2ss xmm3, xmm3, r12d
    vaddss xmm3, xmm3, xmm2
    vmovss xmm1, [rip + C256]
    vdivss xmm1, xmm1, xmm3
    vmovaps xmm6, xmm1
    vmovss xmm0, [rbx + 4]
    lea rax, [rsp + 4224]
    call .Lweights
    vmovaps xmm1, xmm6
    vmovss xmm0, [rbx + 8]
    lea rax, [rsp + 4160]
    call .Lweights
    /* Interleaved weights (256 - w, w) for pmaddwd would need 32 bits; the
     * sums fit in 16, so plain low products do. unpack order: lo/hi lanes. */
    vmovdqa ymm2, [rsp + 4160]
    vmovdqa ymm3, [rsp + 4192]
    vperm2i128 ymm8, ymm2, ymm3, 0x20      /* 0-7 | 16-23: as unpacklo of bytes */
    vperm2i128 ymm9, ymm2, ymm3, 0x31
    vpsubw ymm6, ymm10, ymm8
    vpsubw ymm7, ymm10, ymm9
    xor eax, eax
.Lh:
    vmovdqu ymm0, [rsp + rax + 16]
    vmovdqu ymm1, [rsp + rax + 17]
    vpblendvb ymm1, ymm1, [rsp + rax + 15], ymm12
    vpxor xmm5, xmm5, xmm5
    vpunpcklbw ymm2, ymm0, ymm5
    vpunpckhbw ymm3, ymm0, ymm5
    vpmullw ymm2, ymm2, ymm6
    vpmullw ymm3, ymm3, ymm7
    vpunpcklbw ymm4, ymm1, ymm5
    vpunpckhbw ymm1, ymm1, ymm5
    vpmullw ymm4, ymm4, ymm8
    vpmullw ymm1, ymm1, ymm9
    vpaddw ymm2, ymm2, ymm11
    vpaddw ymm3, ymm3, ymm11
    vpaddw ymm2, ymm2, ymm4
    vpaddw ymm3, ymm3, ymm1
    vpsrlw ymm2, ymm2, 8
    vpsrlw ymm3, ymm3, 8
    vmovdqa [rsp + rax + 2112], ymm2
    vmovdqa [rsp + rax + 2144], ymm3
    add eax, 64
    cmp eax, 2048
    jb .Lh
    /* Slab k of vis and air. */
    mov eax, r12d
    imul eax, r13d
    add eax, 15
    shl eax, 10
    movsxd rax, eax
    lea r8, [rsi + rax]
    lea r9, [rdi + rax]
    xor ecx, ecx
    lea rdx, [rsp + 2112]
.Lv:
    mov eax, 64
    mov r10, -64
    cmp ecx, r14d
    cmovge rax, r10
    vpbroadcastw ymm4, word ptr [rsp + rcx*2 + 4224]
    vpsubw ymm5, ymm10, ymm4
    vpmullw ymm0, ymm5, [rdx]
    vpmullw ymm1, ymm5, [rdx + 32]
    vpmullw ymm2, ymm4, [rdx + rax]
    vpmullw ymm3, ymm4, [rdx + rax + 32]
    vpaddw ymm0, ymm0, ymm11
    vpaddw ymm1, ymm1, ymm11
    vpaddw ymm0, ymm0, ymm2
    vpaddw ymm1, ymm1, ymm3
    vpsrlw ymm0, ymm0, 8
    vpsrlw ymm1, ymm1, 8
    vpackuswb ymm0, ymm0, ymm1
    vpand ymm0, ymm0, [r9]
    vmovdqu [r8], ymm0
    mov r10d, ecx
    shl r10d, 6
    vmovdqu [rsp + r10 + 16], ymm0
    add r8, 32
    add r9, 32
    add rdx, 64
    inc ecx
    cmp ecx, 32
    jb .Lv
    inc r12d
    jmp .Lslab
.Lnextdir:
    sub r13d, 2
    cmp r13d, -1
    jge .Ldir
    vmovups xmm6, [rsp + 4288]
    vmovups xmm7, [rsp + 4304]
    vmovups xmm8, [rsp + 4320]
    vmovups xmm9, [rsp + 4336]
    vmovups xmm10, [rsp + 4352]
    vmovups xmm11, [rsp + 4368]
    vmovups xmm12, [rsp + 4384]
    mov rsp, rbp
    pop r15
    pop r14
    pop r13
    pop r12
    pop rdi
    pop rsi
    pop rbx
    pop rbp
    vzeroupper
    ret

/* void kbx_asm_light_merge(u16 *out, const u8 *y, const u8 *z, const u8 *x,
 *                          const u8 *air)
 * One volume from the three: every cell takes the axis it is farthest along.
 * The slabs of x lie across: four rounds of interleaving bytes (a perfect
 * shuffle inside each lane) and a lane swap turn 32 x 32 of them over. */
    .globl kbx_asm_light_merge
    .balign 16
kbx_asm_light_merge:
#ifdef _WIN32
    mov     rax, [rsp + 40]
#else
    mov     rax, r8
    mov     r9, rcx
    mov     r8, rdx
    mov     rdx, rsi
    mov     rcx, rdi
#endif
    push rbp
    push rbx
    push rsi
    push rdi
    push r12
    push r13
    push r14
    push r15
    mov rbp, rsp
    sub rsp, 2048
    and rsp, -64
    mov r15, rax
    lea r14, [rip + IDS]
    xor r12d, r12d           /* y */
.Lmy:
    /* Load round 1 straight from X: rows x and x + 8 of each half. */
    mov eax, r12d
    shl eax, 5
    lea rsi, [r9 + rax]
    mov rdi, rsp
    mov ebx, 2
.Lm1:
    mov r10d, 8
.Lm1b:
    vmovdqu ymm0, [rsi]
    vmovdqu ymm1, [rsi + 8*1024]
    vpunpcklbw ymm2, ymm0, ymm1
    vpunpckhbw ymm3, ymm0, ymm1
    vmovdqa [rdi], ymm2
    vmovdqa [rdi + 32], ymm3
    add rsi, 1024
    add rdi, 64
    dec r10d
    jnz .Lm1b
    add rsi, 8*1024
    dec ebx
    jnz .Lm1
    /* Rounds 2 to 4, from one buffer to the other. */
    mov rsi, rsp
    lea rdi, [rsp + 1024]
    mov r11d, 3
.Lmr:
    xor eax, eax
.Lmr2:
    lea r10, [rsi + rax]
    lea r13, [rdi + rax]
    .irp o, 0, 1, 2, 3, 4, 5, 6, 7
    vmovdqa ymm0, [r10 + \o * 32]
    vpunpcklbw ymm2, ymm0, [r10 + \o * 32 + 256]
    vpunpckhbw ymm3, ymm0, [r10 + \o * 32 + 256]
    vmovdqa [r13 + \o * 64], ymm2
    vmovdqa [r13 + \o * 64 + 32], ymm3
    .endr
    add eax, 512
    cmp eax, 1024
    jb .Lmr2
    xchg rsi, rdi
    dec r11d
    jnz .Lmr
    /* rsi: 16 + 16 rows whose lanes are still apart. */
    movzx ebx, byte ptr [r14 + r12]  /* ay */
    xor r13d, r13d                   /* z */
.Lmz:
    mov eax, r13d
    and eax, 15
    shl eax, 5
    cmp r13d, 16
    jae 1f
    vmovdqa xmm0, [rsi + rax]
    vinserti128 ymm0, ymm0, xmmword ptr [rsi + rax + 512], 1
    jmp 2f
1:  vmovdqa xmm0, [rsi + rax + 16]
    vinserti128 ymm0, ymm0, xmmword ptr [rsi + rax + 528], 1
2:  movzx r10d, byte ptr [r14 + r13]
    mov eax, r13d
    shl eax, 10
    mov r11d, r12d
    shl r11d, 5
    add eax, r11d
    add rax, r8                      /* Z[z][y] */
    mov r11d, r12d
    shl r11d, 10
    mov edi, r13d
    shl edi, 5
    add r11d, edi                    /* (y, z) */
    lea rdi, [rdx + r11]
    cmp ebx, r10d
    cmovge rax, rdi
    cmovge r10d, ebx
    vmovd xmm1, r10d
    vpbroadcastb ymm1, xmm1
    vmovdqa ymm2, [r14]
    vpcmpgtb ymm2, ymm2, ymm1
    vmovdqu ymm1, [rax]
    vpblendvb ymm0, ymm1, ymm0, ymm2
    vpermq ymm0, ymm0, 0xD8
    vpermq ymm1, ymmword ptr [r15 + r11], 0xD8
    vpunpcklbw ymm2, ymm0, ymm1
    vpunpckhbw ymm3, ymm0, ymm1
    vmovdqu [rcx], ymm2
    vmovdqu [rcx + 32], ymm3
    add rcx, 64
    inc r13d
    cmp r13d, 32
    jb .Lmz
    inc r12d
    cmp r12d, 32
    jb .Lmy
    mov rsp, rbp
    pop r15
    pop r14
    pop r13
    pop r12
    pop rdi
    pop rsi
    pop rbx
    pop rbp
    vzeroupper
    ret
