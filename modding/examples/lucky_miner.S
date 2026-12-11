/* Example mod in x86-64 assembly: every 10th block you break, you find a
 * lamp. One source for Windows (Win64) and Linux (System V). */

/* Offsets in KbxApi and KbxMod (see kebitx_mod.h). */
#define API_CTX   8
#define API_GIVE  72
#define API_SOUND 104
#define LAMP      14
#define EVERY     10

#ifdef _WIN32
#define ARG1  rcx
#define ARG2  edx
#define ARG3  r8d
#define FRAME 32                        /* shadow space */
#else
#define ARG1  rdi
#define ARG2  esi
#define ARG3  edx
#define FRAME 0
#endif

    .intel_syntax noprefix
    .text

/* void block_broken(const KbxApi *api, x, y, z, block) */
block_broken:
    inc     dword ptr [rip + count]
    cmp     dword ptr [rip + count], EVERY
    jb      1f
    mov     dword ptr [rip + count], 0
    push    rbx                         /* also re-aligns the stack to 16 */
    sub     rsp, FRAME
    mov     rbx, ARG1
    mov     ARG1, qword ptr [rbx + API_CTX]
    mov     ARG2, LAMP
    mov     ARG3, 1
    call    qword ptr [rbx + API_GIVE]
    mov     ARG1, qword ptr [rbx + API_CTX]
    mov     ARG2, 0                     /* KBX_SOUND_PICKUP */
    call    qword ptr [rbx + API_SOUND]
    add     rsp, FRAME
    pop     rbx
1:  ret

    .globl  kbx_mod
#ifndef _WIN32
    .type   kbx_mod, @function
#endif
kbx_mod:
    lea     rax, [rip + mod_info]
    ret

    .data
    .balign 8
mod_info:
    .long   1, 0                        /* api_version, padding */
    .quad   mod_name
    .quad   0, 0, 0, 0                  /* init, shutdown, tick, command */
    .quad   block_broken
    .quad   0                           /* block_placed */
count:
    .long   0
mod_name:
    .asciz  "lucky miner (ASM)"

#ifdef _WIN32
    .section .drectve,"yn"
    .ascii  " -export:kbx_mod"
#else
    .section .note.GNU-stack,"",@progbits
#endif
