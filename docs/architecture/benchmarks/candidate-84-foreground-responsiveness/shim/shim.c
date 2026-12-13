#define _GNU_SOURCE
#include <execinfo.h>
#include <time.h>
#include <malloc.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <fcntl.h>
#include <sys/syscall.h>
extern void *__libc_malloc(size_t);
extern void *__libc_calloc(size_t, size_t);
extern void *__libc_realloc(void *, size_t);
extern void *__libc_memalign(size_t, size_t);
extern void __libc_free(void *);
#define BIG (1u << 20)
static __thread int busy;
static int fd = -1;
static long events;
static int is_main(void) { return syscall(SYS_gettid) == getpid(); }
static void record(const char *op, size_t size) {
    if (busy || events > 20000 || !getenv("PIC_SHIM_OUT") || !is_main()) return;
    busy = 1;
    if (fd < 0) fd = open(getenv("PIC_SHIM_OUT"), O_WRONLY | O_CREAT | O_APPEND, 0644);
    void *frames[24];
    int n = backtrace(frames, 24);
    char head[96];
    struct timespec ts; clock_gettime(CLOCK_MONOTONIC, &ts);
    int len = snprintf(head, sizeof head, "EV %s %zu %ld.%03ld\n", op, size, (long)ts.tv_sec, ts.tv_nsec / 1000000);
    write(fd, head, len);
    backtrace_symbols_fd(frames, n, fd);
    events++;
    busy = 0;
}
void *malloc(size_t s) { if (s >= BIG) record("alloc", s); return __libc_malloc(s); }
void *calloc(size_t a, size_t b) { if (a * b >= BIG) record("alloc", a * b); return __libc_calloc(a, b); }
void *realloc(void *p, size_t s) { if (s >= BIG) record("realloc", s); return __libc_realloc(p, s); }
void *memalign(size_t a, size_t s) { if (s >= BIG) record("alloc", s); return __libc_memalign(a, s); }
void *aligned_alloc(size_t a, size_t s) { return memalign(a, s); }
int posix_memalign(void **out, size_t a, size_t s) { void *p = memalign(a, s); if (!p) return 12; *out = p; return 0; }
void free(void *p) { if (p && !busy && malloc_usable_size(p) >= BIG) record("free", malloc_usable_size(p)); __libc_free(p); }
#include <sys/mman.h>
void *mmap(void *a, size_t l, int p, int f, int fd2, off_t o) {
    if (l >= BIG) record(fd2 >= 0 ? "mmap_fd" : "mmap_anon", l);
    return (void *)syscall(SYS_mmap, a, l, p, f, fd2, o);
}
void *mmap64(void *a, size_t l, int p, int f, int fd2, off_t o) { return mmap(a, l, p, f, fd2, o); }
int munmap(void *a, size_t l) {
    if (l >= (1u << 16)) record("munmap", l);
    return syscall(SYS_munmap, a, l);
}
