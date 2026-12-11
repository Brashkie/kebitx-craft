/* Kebitx assembly: shared helpers. Kernels are written once against the
 * Win64 argument registers (rcx, rdx, r8, r9, then the stack); on System V
 * (Linux) a short prologue moves rdi, rsi, rdx, rcx, r8 into them. Only
 * ymm0-ymm5 are used, so Win64's callee-saved xmm6-xmm15 are never touched. */
#ifdef _WIN32
#define RODATA .section .rdata,"dr"
#else
#define RODATA .section .rodata
/* Tell the linker this code does not need an executable stack. */
.section .note.GNU-stack,"",@progbits
#endif
