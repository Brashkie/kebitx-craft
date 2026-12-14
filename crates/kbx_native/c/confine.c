/* Linux: gives up, for good, what a mod has no business doing. In C because
 * the kernel's headers are: no number here is copied by hand.
 *
 * Afterwards the process can compute, read files and use what it already has
 * open, but not write or create files, start programs, use the network, or
 * touch other processes. Returns 0, or the errno of what failed. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/audit.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <sched.h>
#include <signal.h>
#include <stddef.h>
#include <sys/ioctl.h>
#include <sys/prctl.h>
#include <sys/resource.h>
#include <sys/syscall.h>
#include <unistd.h>

#define LOAD(field) BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, field))
/* The low half: the arguments looked at are 32 bits wide. */
#define ARG(n) LOAD(args[n])
#define RET(v) BPF_STMT(BPF_RET | BPF_K, (v))
#define FAIL(e) RET(SECCOMP_RET_ERRNO | (e))
#define IF_NOT(nr, skip) BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, (nr), 0, (skip))
#define NO(name) IF_NOT(__NR_##name, 1), FAIL(EPERM)
/* "Not in this kernel": the C library then takes the older way. */
#define MISSING(nr) IF_NOT((nr), 1), FAIL(ENOSYS)
/* An open may not write nor create. */
#define READ_ONLY(name, arg)                                                                             \
    IF_NOT(__NR_##name, 4), ARG(arg),                                                                    \
        BPF_JUMP(BPF_JMP | BPF_JSET | BPF_K, O_WRONLY | O_RDWR | O_CREAT | O_TRUNC | O_APPEND, 0, 1),    \
        FAIL(EPERM), RET(SECCOMP_RET_ALLOW)

#if defined(__x86_64__)
#define ARCH AUDIT_ARCH_X86_64
#elif defined(__aarch64__)
#define ARCH AUDIT_ARCH_AARCH64
#else
#error "kbx_confine: which AUDIT_ARCH is this CPU?"
#endif

int kbx_confine(void) {
    const pid_t me = getpid();
    struct sock_filter code[] = {
        LOAD(arch),
        IF_NOT(ARCH, 1),
        BPF_JUMP(BPF_JMP | BPF_JA, 1, 0, 0),
        RET(SECCOMP_RET_KILL_PROCESS),
        LOAD(nr),
#if defined(__x86_64__)
        /* The x32 numbers would be a way around all that follows. */
        BPF_JUMP(BPF_JMP | BPF_JGE | BPF_K, 0x40000000, 0, 1),
        RET(SECCOMP_RET_KILL_PROCESS),
        /* The old calls, that newer CPUs (ARM64) never had: there only
         * their `...at` forms exist, and those are below. */
        NO(fork), NO(vfork), READ_ONLY(open, 1), NO(creat), NO(unlink), NO(rename), NO(mkdir), NO(rmdir),
        NO(link), NO(symlink), NO(mknod), NO(chmod), NO(chown), NO(lchown), NO(utime), NO(utimes), NO(futimesat),
#endif
        MISSING(435 /* clone3 */),
        MISSING(437 /* openat2 */),
        MISSING(425 /* io_uring_setup */),
        MISSING(426 /* io_uring_enter */),
        MISSING(427 /* io_uring_register */),
        /* Programs and other processes. */
        NO(execve), NO(execveat), NO(ptrace), NO(process_vm_readv), NO(process_vm_writev),
        NO(kill), NO(tkill), NO(setpgid), NO(setsid), NO(bpf), NO(perf_event_open), NO(userfaultfd),
        IF_NOT(__NR_tgkill, 4), ARG(0), IF_NOT((unsigned)me, 1), RET(SECCOMP_RET_ALLOW), FAIL(EPERM),
        IF_NOT(__NR_clone, 4), ARG(0), BPF_JUMP(BPF_JMP | BPF_JSET | BPF_K, CLONE_THREAD, 0, 1), RET(SECCOMP_RET_ALLOW), FAIL(EPERM),
        /* The network, and talking to other programs. */
        NO(socket), NO(socketpair), NO(connect), NO(bind), NO(listen), NO(accept), NO(accept4),
        NO(shmget), NO(shmat), NO(msgget), NO(semget), NO(mq_open),
        /* Files. */
        READ_ONLY(openat, 2),
#ifdef __NR_renameat
        NO(renameat),
#endif
        NO(unlinkat), NO(renameat2), NO(mkdirat), NO(linkat), NO(symlinkat), NO(mknodat), NO(truncate), NO(ftruncate),
        NO(fchmod), NO(fchmodat), NO(fchown), NO(fchownat),
        NO(utimensat), NO(setxattr), NO(lsetxattr), NO(fsetxattr),
        NO(mount), NO(umount2), NO(pivot_root), NO(chroot), NO(unshare), NO(setns), NO(open_by_handle_at), NO(name_to_handle_at),
        /* Typing into the terminal the game was started from. */
        IF_NOT(__NR_ioctl, 4), ARG(1), IF_NOT(TIOCSTI, 1), FAIL(EPERM), RET(SECCOMP_RET_ALLOW),
        RET(SECCOMP_RET_ALLOW),
    };
    const struct sock_fprog prog = {.len = sizeof code / sizeof *code, .filter = code};
    const struct rlimit none = {0, 0}, memory = {4ull << 30, 4ull << 30};
    /* It dies with the game. */
    if (prctl(PR_SET_PDEATHSIG, SIGKILL, 0, 0, 0) || setrlimit(RLIMIT_CORE, &none) || setrlimit(RLIMIT_AS, &memory)) return errno;
    if (prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0)) return errno;
    /* For every thread there is, not just this one. */
    const long r = syscall(__NR_seccomp, SECCOMP_SET_MODE_FILTER, SECCOMP_FILTER_FLAG_TSYNC, &prog);
    return r < 0 ? errno : r > 0 ? EPERM : 0;
}
