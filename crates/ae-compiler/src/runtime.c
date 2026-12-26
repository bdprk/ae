// glibc hides the POSIX surface (pthread, ucontext) under strict ISO modes;
// the generated C is compiled with -std=c11 -pedantic-errors on Linux, so
// the feature macros must precede every include.
#if !defined(_WIN32) && !defined(_XOPEN_SOURCE)
#define _XOPEN_SOURCE 700
#endif
#if !defined(_WIN32) && !defined(_DEFAULT_SOURCE)
#define _DEFAULT_SOURCE
#endif
#include <stdint.h>
#include <inttypes.h>
#include <stdbool.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <limits.h>
#include <time.h>
#if !defined(_WIN32) && (defined(__GLIBC__) || defined(__APPLE__))
#include <execinfo.h>
#endif

// Generated program functions keep internal linkage (two programs must not
// collide when their C is combined), but `static` alone lets gcc inline the
// only call site and keep a worse recursive body: a recursive function that
// is inlined into its caller loses the callee-saved-register allocation the
// standalone copy gets (fib(40): 0.340 s -> 0.199 s with `used`). `used`
// keeps the definition and its symbol without changing linkage. See
// ADR-0246 (docs/adr/0246-generated-functions-are-used.md).
#if defined(__GNUC__) || defined(__clang__)
#define AE_USED __attribute__((used))
#else
#define AE_USED
#endif

// ---- Raw pointer access (M2.4.03) -------------------------------------------
// Every unchecked read and write the language allows is emitted through these
// two macros, so generated C has one spelling for "the caller promised this
// address is valid" and grepping it lists every such promise. The
// preconditions are the caller's: the address must lie inside a live
// allocation (or a live local), be aligned for the pointee type, hold an
// initialized value before a read, and overlap no tracked borrow.
// spec/unsafe.md 2.4 states the contract; the compiler cannot check it.
#define AE_PTR_READ(place) (*(place))
#define AE_PTR_WRITE(place, ...) (*(place) = (__VA_ARGS__))
// ---- Generic sync bit transport (B7) ---------------------------------------
// `Chan[f64]` and `Mutex[f64]` ride the i64 runtime families: these helpers
// move the exact IEEE-754 bit pattern, where a numeric cast would round.
static inline int64_t ae_f64_bits(double value) {
    int64_t bits;
    memcpy(&bits, &value, sizeof bits);
    return bits;
}
static inline double ae_bits_f64(int64_t bits) {
    double value;
    memcpy(&value, &bits, sizeof value);
    return value;
}
// ---- Output (ADR-55) --------------------------------------------------------
// A console decodes the bytes it receives with its own output code page (936 on
// a Chinese Windows), so raw UTF-8 showed up there as unrelated characters.
#ifdef _WIN32
static void *ae_console(void) { /* win32-declared */
    // Declared here, not through <windows.h>: the header costs about half a
    // second of build time, and a declaration inside a function is pruned with
    // it, where top-level text is always kept. The types match the header, so
    // both coexist where a program needs the header for something else (ADR-55).
    extern void *GetStdHandle(unsigned long index);
    extern int GetConsoleMode(void *handle, unsigned long *mode);
    // GetConsoleMode fails on a pipe or a file: exactly when bytes must pass
    // through untouched. Resolved once, so a redirected run pays two calls.
    static void *handle = NULL;
    static int resolved = 0;
    if (!resolved) {
        unsigned long mode = 0;
        handle = GetStdHandle((unsigned long)-11);
        if (!handle || handle == (void *)-1 || !GetConsoleMode(handle, &mode)) handle = NULL;
        resolved = 1;
    }
    return handle;
}
// WriteConsoleW accepts fewer units than asked for; retry rather than drop.
static bool ae_write_units(void *handle, const wchar_t *text, int count) { /* win32-declared */
    extern int WriteConsoleW(void *handle, const void *text, unsigned long count, unsigned long *written, void *reserved);
    while (count > 0) {
        unsigned long written = 0;
        if (!WriteConsoleW(handle, text, (unsigned long)count, &written, NULL) || written == 0) return false;
        text += written;
        count -= (int)written;
    }
    return true;
}
static bool ae_write_console(void *handle, const char *ptr, int64_t len, int newline) { /* win32-declared */
    extern int MultiByteToWideChar(unsigned page, unsigned long flags, const char *text, int bytes, wchar_t *wide, int units);
    // Converts in 1 KiB chunks, so printing a multi-megabyte string costs a 2 KiB
    // stack frame rather than a heap buffer the size of the text. A chunk never
    // ends inside a character, an invalid sequence becomes U+FFFD (a console
    // decodes, it does not validate), and the newline joins the last chunk
    // because one console write costs microseconds: a printed line is one call.
    wchar_t buffer[1024];
    const int capacity = newline ? 1023 : 1024;
    int units = 0;
    for (;;) {
        int chunk = len > capacity ? capacity : (int)len;
        while (chunk > 1 && (int64_t)chunk < len && ((unsigned char)ptr[chunk] & 0xC0) == 0x80) chunk -= 1;
        units = chunk > 0 ? MultiByteToWideChar(65001, 0, ptr, chunk, buffer, capacity) : 0;
        if (chunk > 0 && units <= 0) return false;
        ptr += chunk;
        len -= chunk;
        if (len <= 0) break;
        if (units > 0 && !ae_write_units(handle, buffer, units)) return false;
    }
    if (newline) buffer[units++] = L'\n';
    return units == 0 || ae_write_units(handle, buffer, units);
}
#endif
static bool ae_emit(const char *ptr, int64_t len, int newline) {
#ifdef _WIN32
    void *console = ae_console();
    if (console) return ae_write_console(console, ptr, len, newline);
#endif
    if (fwrite(ptr, 1, (size_t)len, stdout) != (size_t)len) return false;
    return !newline || fputc('\n', stdout) != EOF;
}

// Deliberate termination with a status. Buffered output is flushed first, so a
// program that prints and then exits does not lose the last line to a pipe. The
// code is truncated to int: POSIX shells only see the low eight bits, and
// pretending otherwise in the language would be worse than documenting it.
_Noreturn static void ae_exit(int64_t code) {
    fflush(stdout);
    exit((int)code);
}
// Runtime messages are fixed ASCII text (an operation that quotes user data
// returns an Err the program prints itself, through the console sink), so stderr
// keeps plain fprintf and a program that never prints carries none of it.
// A thread records its own failure and ends, instead of aborting the process at
// the failure point (ADR-0217); the thread unit installs this sink. With no
// sink installed — or on a thread without a record — the failure is fatal
// immediately, exactly as before.
#define AE_BACKTRACE_FRAMES 64
static int ae_backtrace_requested(void) {
    const char *trace = getenv("AE_BACKTRACE");
    return trace && *trace && *trace != '0';
}

static void ae_backtrace_capture(void **frames, unsigned short *count) { /* win32-declared */
#ifdef _WIN32
    extern unsigned short __stdcall RtlCaptureStackBackTrace(unsigned long frames_to_skip, unsigned long frames_to_capture, void **frames, unsigned long *hash);
    *count = RtlCaptureStackBackTrace(0, AE_BACKTRACE_FRAMES, frames, NULL);
#elif defined(__GLIBC__) || defined(__APPLE__)
    const int got = backtrace(frames, AE_BACKTRACE_FRAMES);
    *count = got < 0 ? 0 : (unsigned short)got;
#else
    (void)frames;
    *count = 0;
#endif
}

static void ae_backtrace_write(void *const *frames, unsigned short count) {
    if (count == 0) return;
    fprintf(stderr, "ae: backtrace:\n");
#ifdef _WIN32
    for (unsigned short i = 0; i < count; i++) fprintf(stderr, "  %p\n", frames[i]);
#elif defined(__GLIBC__) || defined(__APPLE__)
    backtrace_symbols_fd(frames, (int)count, 2);
#else
    (void)frames;
#endif
}

typedef void (*ae_fail_sink_fn)(const char *message, size_t line, size_t column);
static ae_fail_sink_fn ae_fail_sink = NULL;
_Noreturn static void ae_fail(const char *message, size_t line, size_t column) {
    if (ae_fail_sink) ae_fail_sink(message, line, column);
    fprintf(stderr, "ae:%zu:%zu: %s\n", line, column, message);
    if (ae_backtrace_requested()) {
        void *frames[AE_BACKTRACE_FRAMES];
        unsigned short count = 0;
        ae_backtrace_capture(frames, &count);
        ae_backtrace_write(frames, count);
    }
    exit(1);
}
// unit: ae_allocator_impl
// ---- Allocation interface (ADR-16) ------------------------------------------
// Every buffer the runtime owns is obtained through one of these three
// pointers, so a host (future embed API, a test harness, a tracing allocator)
// can substitute its own backend without touching generated code. Failure is
// fatal and carries the location of the operation that needed the memory:
// there is no meaningful way to continue with a half-built value, and no
// unwinding machinery to run destructors through. The whole interface is one
// prune unit: a program whose kept functions never allocate carries none of
// it (charter rule 8, M3.1.01), so a substituting host necessarily runs a
// program that allocates and keeps this unit.
// Every buffer the runtime owns is obtained through one of these three
// pointers, so a host (future embed API, a test harness, a tracing allocator)
// can substitute its own backend without touching generated code. Failure is
// fatal and carries the location of the operation that needed the memory:
// there is no meaningful way to continue with a half-built value, and no
// unwinding machinery to run destructors through.
typedef struct {
    void *(*alloc)(size_t size);
    void *(*resize)(void *block, size_t size);
    void (*release)(void *block);
} ae_allocator;
static void *ae_os_alloc(size_t size) { return malloc(size); }
static void *ae_os_resize(void *block, size_t size) { return realloc(block, size); }
static void ae_os_release(void *block) { free(block); }
static ae_allocator ae_allocator_impl = { ae_os_alloc, ae_os_resize, ae_os_release };
// `AE_ALLOC_LIMIT` caps the cumulative number of bytes handed out, which is
// how the test suite reaches the out-of-memory path on purpose. It is a
// diagnostic, not a policy knob: the default is unlimited. The counters are
// C11 atomics (ADR-0214): threads share one heap and one budget, and a data
// race on plain globals would be undefined behavior even where a torn read is
// impossible on x86-64.
static _Atomic uint64_t ae_alloc_budget = UINT64_MAX;
static _Atomic uint64_t ae_alloc_total = 0;
static _Atomic bool ae_alloc_ready = false;
// unit: -
// The lazy environment read is guarded by an exchange so concurrent first
// allocations cannot race getenv; the winner initializes, everyone else
// proceeds.
static void ae_alloc_env(void) {
    const char *limit = getenv("AE_ALLOC_LIMIT");
    if (!limit || !*limit) return;
    char *end = NULL;
    unsigned long long value = strtoull(limit, &end, 10);
    if (end == limit || *end) return;
    atomic_store(&ae_alloc_budget, (uint64_t)value);
}
// NULL-returning variant for helpers that report failure through their own
// return value (path widening, for instance) instead of terminating.
// The budget check charges first and rolls back, so two threads cannot both
// pass a check against the same stale total: the limit may trip marginally
// earlier than a serial run, but never overshot (ADR-0214).
static void *ae_alloc_try(size_t size) {
    if (!atomic_exchange(&ae_alloc_ready, true)) ae_alloc_env();
    if ((uint64_t)size > atomic_load(&ae_alloc_budget)) return NULL;
    uint64_t previous = atomic_fetch_add(&ae_alloc_total, (uint64_t)size);
    if (previous > atomic_load(&ae_alloc_budget) - (uint64_t)size) {
        atomic_fetch_sub(&ae_alloc_total, (uint64_t)size);
        return NULL;
    }
    void *block = ae_allocator_impl.alloc(size);
    if (!block) {
        atomic_fetch_sub(&ae_alloc_total, (uint64_t)size);
        return NULL;
    }
    return block;
}
static void *ae_alloc(size_t size, size_t line, size_t column) {
    void *block = ae_alloc_try(size);
    if (!block) ae_fail("out of memory", line, column);
    return block;
}
static void *ae_alloc_resize(void *block, size_t size, size_t line, size_t column) {
    if (!atomic_exchange(&ae_alloc_ready, true)) ae_alloc_env();
    // The budget is charged for the whole new size: the accounting is a coarse
    // "how much did this program ask for" measure, not a live byte count.
    if ((uint64_t)size > atomic_load(&ae_alloc_budget) ||
        atomic_fetch_add(&ae_alloc_total, (uint64_t)size) > atomic_load(&ae_alloc_budget) - (uint64_t)size) {
        ae_allocator_impl.release(block);
        ae_fail("out of memory", line, column);
    }
    void *resized = ae_allocator_impl.resize(block, size);
    if (!resized) ae_fail("out of memory", line, column);
    return resized;
}
static void ae_free(void *block) { if (block) ae_allocator_impl.release(block); }
static void ae_set_allocator(ae_allocator impl) { ae_allocator_impl = impl; }


// `i64` is the default integer, so these three carry most of the checked
// arithmetic in a program. The builtin lowers to the hardware overflow flag
// (`add`/`sub`/`imul` plus `jo` on x86-64); the portable pre-check costs
// several compares. The fallback keeps the same condition for compilers
// without the builtin.
#if defined(__clang__) || (defined(__GNUC__) && __GNUC__ >= 5)
#define AE_HAS_OVERFLOW_BUILTIN 1
#endif

static int64_t ae_add(int64_t a, int64_t b, size_t line, size_t column) {
#ifdef AE_HAS_OVERFLOW_BUILTIN
    int64_t r;
    if (__builtin_add_overflow(a, b, &r)) ae_fail("integer overflow", line, column);
    return r;
#else
    if ((b > 0 && a > INT64_MAX - b) || (b < 0 && a < INT64_MIN - b)) ae_fail("integer overflow", line, column);
    return a + b;
#endif
}
static int64_t ae_sub(int64_t a, int64_t b, size_t line, size_t column) {
#ifdef AE_HAS_OVERFLOW_BUILTIN
    int64_t r;
    if (__builtin_sub_overflow(a, b, &r)) ae_fail("integer overflow", line, column);
    return r;
#else
    if ((b < 0 && a > INT64_MAX + b) || (b > 0 && a < INT64_MIN + b)) ae_fail("integer overflow", line, column);
    return a - b;
#endif
}
static int64_t ae_mul(int64_t a, int64_t b, size_t line, size_t column) {
#ifdef AE_HAS_OVERFLOW_BUILTIN
    int64_t r;
    if (__builtin_mul_overflow(a, b, &r)) ae_fail("integer overflow", line, column);
    return r;
#else
    if (a > 0 ? (b > 0 ? a > INT64_MAX / b : b < INT64_MIN / a)
              : (a < 0 ? (b > 0 ? a < INT64_MIN / b : b < 0 && a < INT64_MAX / b) : 0))
        ae_fail("integer overflow", line, column);
    return a * b;
#endif
}
static int64_t ae_div(int64_t a, int64_t b, size_t line, size_t column) {
    if (b == 0) ae_fail("division by zero", line, column);
    if (a == INT64_MIN && b == -1) ae_fail("integer overflow", line, column);
    return a / b;
}
static int64_t ae_mod(int64_t a, int64_t b, size_t line, size_t column) {
    if (b == 0) ae_fail("division by zero", line, column);
    if (a == INT64_MIN && b == -1) ae_fail("integer overflow", line, column);
    return a % b;
}
static int64_t ae_neg(int64_t a, size_t line, size_t column) {
    if (a == INT64_MIN) ae_fail("integer overflow", line, column);
    return -a;
}

// Integer math builtins (min/max/abs) on i64, distinct from the f64
// MathCall surface: `abs` reports overflow on INT64_MIN, `min`/`max` are
// branch-free comparisons.
static int64_t ae_int_abs(int64_t value, size_t line, size_t column) {
    if (value == INT64_MIN) ae_fail("integer overflow", line, column);
    return value < 0 ? -value : value;
}
static int64_t ae_int_min(int64_t a, int64_t b) {
    return a < b ? a : b;
}
static int64_t ae_int_max(int64_t a, int64_t b) {
    return a > b ? a : b;
}

static int8_t ae_add_i8(int8_t a, int8_t b, size_t line, size_t column) {
#if defined(__clang__) || (defined(__GNUC__) && __GNUC__ >= 5)
    int8_t r;
    if (__builtin_add_overflow(a, b, &r)) ae_fail("integer overflow", line, column);
    return r;
#else
    int16_t r = (int16_t)a + (int16_t)b;
    if (r < INT8_MIN || r > INT8_MAX) ae_fail("integer overflow", line, column);
    return (int8_t)r;
#endif
}
static int8_t ae_sub_i8(int8_t a, int8_t b, size_t line, size_t column) {
#if defined(__clang__) || (defined(__GNUC__) && __GNUC__ >= 5)
    int8_t r;
    if (__builtin_sub_overflow(a, b, &r)) ae_fail("integer overflow", line, column);
    return r;
#else
    int16_t r = (int16_t)a - (int16_t)b;
    if (r < INT8_MIN || r > INT8_MAX) ae_fail("integer overflow", line, column);
    return (int8_t)r;
#endif
}
static int8_t ae_mul_i8(int8_t a, int8_t b, size_t line, size_t column) {
#if defined(__clang__) || (defined(__GNUC__) && __GNUC__ >= 5)
    int8_t r;
    if (__builtin_mul_overflow(a, b, &r)) ae_fail("integer overflow", line, column);
    return r;
#else
    int16_t r = (int16_t)a * (int16_t)b;
    if (r < INT8_MIN || r > INT8_MAX) ae_fail("integer overflow", line, column);
    return (int8_t)r;
#endif
}
static int8_t ae_div_i8(int8_t a, int8_t b, size_t line, size_t column) {
    if (b == 0) ae_fail("division by zero", line, column);
    if (a == INT8_MIN && b == -1) ae_fail("integer overflow", line, column);
    return (int8_t)(a / b);
}
static int8_t ae_mod_i8(int8_t a, int8_t b, size_t line, size_t column) {
    if (b == 0) ae_fail("division by zero", line, column);
    if (a == INT8_MIN && b == -1) ae_fail("integer overflow", line, column);
    return (int8_t)(a % b);
}
static int8_t ae_neg_i8(int8_t a, size_t line, size_t column) {
    if (a == INT8_MIN) ae_fail("integer overflow", line, column);
    return (int8_t)(-a);
}
static int8_t ae_shl_i8(int8_t a, int8_t b, size_t line, size_t column) {
    if (b < 0 || b >= 8) ae_fail("shift count out of range", line, column);
    uint8_t u = (uint8_t)((uint8_t)a << b);
    int8_t r;
    memcpy(&r, &u, 1);
    return r;
}
static int8_t ae_shr_i8(int8_t a, int8_t b, size_t line, size_t column) {
    if (b < 0 || b >= 8) ae_fail("shift count out of range", line, column);
    return (int8_t)(a >> b);
}

static uint8_t ae_add_u8(uint8_t a, uint8_t b, size_t line, size_t column) {
#if defined(__clang__) || (defined(__GNUC__) && __GNUC__ >= 5)
    uint8_t r;
    if (__builtin_add_overflow(a, b, &r)) ae_fail("integer overflow", line, column);
    return r;
#else
    uint16_t r = (uint16_t)a + (uint16_t)b;
    if (r > UINT8_MAX) ae_fail("integer overflow", line, column);
    return (uint8_t)r;
#endif
}
static uint8_t ae_sub_u8(uint8_t a, uint8_t b, size_t line, size_t column) {
#if defined(__clang__) || (defined(__GNUC__) && __GNUC__ >= 5)
    uint8_t r;
    if (__builtin_sub_overflow(a, b, &r)) ae_fail("integer overflow", line, column);
    return r;
#else
    if (a < b) ae_fail("integer overflow", line, column);
    return (uint8_t)(a - b);
#endif
}
static uint8_t ae_mul_u8(uint8_t a, uint8_t b, size_t line, size_t column) {
#if defined(__clang__) || (defined(__GNUC__) && __GNUC__ >= 5)
    uint8_t r;
    if (__builtin_mul_overflow(a, b, &r)) ae_fail("integer overflow", line, column);
    return r;
#else
    uint16_t r = (uint16_t)a * (uint16_t)b;
    if (r > UINT8_MAX) ae_fail("integer overflow", line, column);
    return (uint8_t)r;
#endif
}
static uint8_t ae_div_u8(uint8_t a, uint8_t b, size_t line, size_t column) {
    if (b == 0) ae_fail("division by zero", line, column);
    return (uint8_t)(a / b);
}
static uint8_t ae_mod_u8(uint8_t a, uint8_t b, size_t line, size_t column) {
    if (b == 0) ae_fail("division by zero", line, column);
    return (uint8_t)(a % b);
}
static uint8_t ae_shl_u8(uint8_t a, uint8_t b, size_t line, size_t column) {
    if (b >= 8) ae_fail("shift count out of range", line, column);
    return (uint8_t)(a << b);
}
static uint8_t ae_shr_u8(uint8_t a, uint8_t b, size_t line, size_t column) {
    if (b >= 8) ae_fail("shift count out of range", line, column);
    return (uint8_t)(a >> b);
}

// unit: ae_int_macros
#if defined(__clang__) || (defined(__GNUC__) && __GNUC__ >= 5)
#define AE_CHK_ADD_S(T, MIN, MAX, a, b, l, c) do { T r; if (__builtin_add_overflow((a), (b), &r)) ae_fail("integer overflow", (l), (c)); return r; } while (0)
#define AE_CHK_SUB_S(T, MIN, MAX, a, b, l, c) do { T r; if (__builtin_sub_overflow((a), (b), &r)) ae_fail("integer overflow", (l), (c)); return r; } while (0)
#define AE_CHK_MUL_S(T, MIN, MAX, a, b, l, c) do { T r; if (__builtin_mul_overflow((a), (b), &r)) ae_fail("integer overflow", (l), (c)); return r; } while (0)
#define AE_CHK_ADD_U(T, MAX, a, b, l, c) do { T r; if (__builtin_add_overflow((a), (b), &r)) ae_fail("integer overflow", (l), (c)); return r; } while (0)
#define AE_CHK_SUB_U(T, a, b, l, c) do { T r; if (__builtin_sub_overflow((a), (b), &r)) ae_fail("integer overflow", (l), (c)); return r; } while (0)
#define AE_CHK_MUL_U(T, MAX, a, b, l, c) do { T r; if (__builtin_mul_overflow((a), (b), &r)) ae_fail("integer overflow", (l), (c)); return r; } while (0)
#else
#define AE_CHK_ADD_S(T, MIN, MAX, a, b, l, c) do { if (((b) > 0 && (a) > (MAX) - (b)) || ((b) < 0 && (a) < (MIN) - (b))) ae_fail("integer overflow", (l), (c)); return (T)((a) + (b)); } while (0)
#define AE_CHK_SUB_S(T, MIN, MAX, a, b, l, c) do { if (((b) < 0 && (a) > (MAX) + (b)) || ((b) > 0 && (a) < (MIN) + (b))) ae_fail("integer overflow", (l), (c)); return (T)((a) - (b)); } while (0)
#define AE_CHK_MUL_S(T, MIN, MAX, a, b, l, c) do { if ((a) > 0 ? ((b) > 0 ? (a) > (MAX) / (b) : (b) < (MIN) / (a)) : ((a) < 0 ? ((b) > 0 ? (a) < (MIN) / (b) : (b) < 0 && (a) < (MAX) / (b)) : 0)) ae_fail("integer overflow", (l), (c)); return (T)((a) * (b)); } while (0)
#define AE_CHK_ADD_U(T, MAX, a, b, l, c) do { if ((a) > (MAX) - (b)) ae_fail("integer overflow", (l), (c)); return (T)((a) + (b)); } while (0)
#define AE_CHK_SUB_U(T, a, b, l, c) do { if ((a) < (b)) ae_fail("integer overflow", (l), (c)); return (T)((a) - (b)); } while (0)
#define AE_CHK_MUL_U(T, MAX, a, b, l, c) do { if ((b) != 0 && (a) > (MAX) / (b)) ae_fail("integer overflow", (l), (c)); return (T)((a) * (b)); } while (0)
#endif
#define AE_CHK_DIV_S(T, MIN, a, b, l, c) do { if ((b) == 0) ae_fail("division by zero", (l), (c)); if ((a) == (MIN) && (b) == -1) ae_fail("integer overflow", (l), (c)); return (T)((a) / (b)); } while (0)
#define AE_CHK_MOD_S(T, MIN, a, b, l, c) do { if ((b) == 0) ae_fail("division by zero", (l), (c)); if ((a) == (MIN) && (b) == -1) ae_fail("integer overflow", (l), (c)); return (T)((a) % (b)); } while (0)
#define AE_CHK_NEG_S(T, MIN, a, l, c) do { if ((a) == (MIN)) ae_fail("integer overflow", (l), (c)); return (T)(-(a)); } while (0)
#define AE_CHK_SHL_S(T, U, BITS, a, b, l, c) do { if ((b) < 0 || (b) >= (BITS)) ae_fail("shift count out of range", (l), (c)); U u = (U)((U)(a) << (b)); T r; memcpy(&r, &u, sizeof(r)); return r; } while (0)
#define AE_CHK_SHR_S(T, BITS, a, b, l, c) do { if ((b) < 0 || (b) >= (BITS)) ae_fail("shift count out of range", (l), (c)); return (T)((a) >> (b)); } while (0)
#define AE_CHK_DIV_U(T, a, b, l, c) do { if ((b) == 0) ae_fail("division by zero", (l), (c)); return (T)((a) / (b)); } while (0)
#define AE_CHK_MOD_U(T, a, b, l, c) do { if ((b) == 0) ae_fail("division by zero", (l), (c)); return (T)((a) % (b)); } while (0)
#define AE_CHK_SHL_U(T, BITS, a, b, l, c) do { if ((b) >= (BITS)) ae_fail("shift count out of range", (l), (c)); return (T)((a) << (b)); } while (0)
#define AE_CHK_SHR_U(T, BITS, a, b, l, c) do { if ((b) >= (BITS)) ae_fail("shift count out of range", (l), (c)); return (T)((a) >> (b)); } while (0)
#define AE_WRAP_BIN_S(T, U, op, a, b) do { U u = (U)((U)(a) op (U)(b)); T r; memcpy(&r, &u, sizeof(r)); return r; } while (0)
#define AE_WRAP_NEG_S(T, U, a) do { U u = (U)(0 - (U)(a)); T r; memcpy(&r, &u, sizeof(r)); return r; } while (0)
#if defined(__clang__) || (defined(__GNUC__) && __GNUC__ >= 5)
#define AE_SAT_ADD_S(T, MIN, MAX, a, b) do { T r; if (__builtin_add_overflow((a), (b), &r)) return (b) > 0 ? (MAX) : (MIN); return r; } while (0)
#define AE_SAT_SUB_S(T, MIN, MAX, a, b) do { T r; if (__builtin_sub_overflow((a), (b), &r)) return (b) < 0 ? (MAX) : (MIN); return r; } while (0)
#define AE_SAT_MUL_S(T, MIN, MAX, a, b) do { T r; if (__builtin_mul_overflow((a), (b), &r)) return (((a) > 0) == ((b) > 0)) ? (MAX) : (MIN); return r; } while (0)
#define AE_SAT_ADD_U(T, MAX, a, b) do { T r; if (__builtin_add_overflow((a), (b), &r)) return (MAX); return r; } while (0)
#define AE_SAT_SUB_U(T, a, b) do { T r; if (__builtin_sub_overflow((a), (b), &r)) return 0; return r; } while (0)
#define AE_SAT_MUL_U(T, MAX, a, b) do { T r; if (__builtin_mul_overflow((a), (b), &r)) return (MAX); return r; } while (0)
#define AE_OPT_ADD_S(T, MIN, MAX, a, b, out) return !__builtin_add_overflow((a), (b), (out))
#define AE_OPT_SUB_S(T, MIN, MAX, a, b, out) return !__builtin_sub_overflow((a), (b), (out))
#define AE_OPT_MUL_S(T, MIN, MAX, a, b, out) return !__builtin_mul_overflow((a), (b), (out))
#define AE_OPT_ADD_U(T, MAX, a, b, out) return !__builtin_add_overflow((a), (b), (out))
#define AE_OPT_SUB_U(T, a, b, out) return !__builtin_sub_overflow((a), (b), (out))
#define AE_OPT_MUL_U(T, MAX, a, b, out) return !__builtin_mul_overflow((a), (b), (out))
#else
#define AE_SAT_ADD_S(T, MIN, MAX, a, b) do { if ((b) > 0 && (a) > (MAX) - (b)) return (MAX); if ((b) < 0 && (a) < (MIN) - (b)) return (MIN); return (T)((a) + (b)); } while (0)
#define AE_SAT_SUB_S(T, MIN, MAX, a, b) do { if ((b) < 0 && (a) > (MAX) + (b)) return (MAX); if ((b) > 0 && (a) < (MIN) + (b)) return (MIN); return (T)((a) - (b)); } while (0)
#define AE_SAT_MUL_S(T, MIN, MAX, a, b) do { if ((a) > 0 ? ((b) > 0 ? (a) > (MAX) / (b) : (b) < (MIN) / (a)) : ((a) < 0 ? ((b) > 0 ? (a) < (MIN) / (b) : (b) < 0 && (a) < (MAX) / (b)) : 0)) return (((a) > 0) == ((b) > 0)) ? (MAX) : (MIN); return (T)((a) * (b)); } while (0)
#define AE_SAT_ADD_U(T, MAX, a, b) return ((a) > (MAX) - (b)) ? (MAX) : (T)((a) + (b))
#define AE_SAT_SUB_U(T, a, b) return ((a) < (b)) ? 0 : (T)((a) - (b))
#define AE_SAT_MUL_U(T, MAX, a, b) return ((b) != 0 && (a) > (MAX) / (b)) ? (MAX) : (T)((a) * (b))
#define AE_OPT_ADD_S(T, MIN, MAX, a, b, out) do { if (((b) > 0 && (a) > (MAX) - (b)) || ((b) < 0 && (a) < (MIN) - (b))) return false; *(out) = (T)((a) + (b)); return true; } while (0)
#define AE_OPT_SUB_S(T, MIN, MAX, a, b, out) do { if (((b) < 0 && (a) > (MAX) + (b)) || ((b) > 0 && (a) < (MIN) + (b))) return false; *(out) = (T)((a) - (b)); return true; } while (0)
#define AE_OPT_MUL_S(T, MIN, MAX, a, b, out) do { if ((a) > 0 ? ((b) > 0 ? (a) > (MAX) / (b) : (b) < (MIN) / (a)) : ((a) < 0 ? ((b) > 0 ? (a) < (MIN) / (b) : (b) < 0 && (a) < (MAX) / (b)) : 0)) return false; *(out) = (T)((a) * (b)); return true; } while (0)
#define AE_OPT_ADD_U(T, MAX, a, b, out) do { if ((a) > (MAX) - (b)) return false; *(out) = (T)((a) + (b)); return true; } while (0)
#define AE_OPT_SUB_U(T, a, b, out) do { if ((a) < (b)) return false; *(out) = (T)((a) - (b)); return true; } while (0)
#define AE_OPT_MUL_U(T, MAX, a, b, out) do { if ((b) != 0 && (a) > (MAX) / (b)) return false; *(out) = (T)((a) * (b)); return true; } while (0)
#endif
#define AE_OPT_DIV_S(T, MIN, a, b, out) do { if ((b) == 0 || ((a) == (MIN) && (b) == -1)) return false; *(out) = (T)((a) / (b)); return true; } while (0)
#define AE_OPT_MOD_S(T, MIN, a, b, out) do { if ((b) == 0 || ((a) == (MIN) && (b) == -1)) return false; *(out) = (T)((a) % (b)); return true; } while (0)
#define AE_OPT_NEG_S(T, MIN, a, out) do { if ((a) == (MIN)) return false; *(out) = (T)(-(a)); return true; } while (0)
#define AE_OPT_DIV_U(T, a, b, out) do { if ((b) == 0) return false; *(out) = (T)((a) / (b)); return true; } while (0)
#define AE_OPT_MOD_U(T, a, b, out) do { if ((b) == 0) return false; *(out) = (T)((a) % (b)); return true; } while (0)
// unit: -

static int16_t ae_add_i16(int16_t a, int16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_ADD_S(int16_t, INT16_MIN, INT16_MAX, a, b, line, column); }
static int16_t ae_sub_i16(int16_t a, int16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SUB_S(int16_t, INT16_MIN, INT16_MAX, a, b, line, column); }
static int16_t ae_mul_i16(int16_t a, int16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MUL_S(int16_t, INT16_MIN, INT16_MAX, a, b, line, column); }
static int16_t ae_div_i16(int16_t a, int16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_DIV_S(int16_t, INT16_MIN, a, b, line, column); }
static int16_t ae_mod_i16(int16_t a, int16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MOD_S(int16_t, INT16_MIN, a, b, line, column); }
static int16_t ae_neg_i16(int16_t a, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_NEG_S(int16_t, INT16_MIN, a, line, column); }
// Checked 64-bit shifts: the count must be in 0..63 (a negative or too-large
// count traps). The other widths use the ae_shl_<width> family; i64 keeps the
// shorter names because its arithmetic does too.
static int64_t ae_shl(int64_t a, int64_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHL_S(int64_t, uint64_t, 64, a, b, line, column); }
static int64_t ae_shr(int64_t a, int64_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHR_S(int64_t, 64, a, b, line, column); }
static int16_t ae_shl_i16(int16_t a, int16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHL_S(int16_t, uint16_t, 16, a, b, line, column); }
static int16_t ae_shr_i16(int16_t a, int16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHR_S(int16_t, 16, a, b, line, column); }

static int32_t ae_add_i32(int32_t a, int32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_ADD_S(int32_t, INT32_MIN, INT32_MAX, a, b, line, column); }
static int32_t ae_sub_i32(int32_t a, int32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SUB_S(int32_t, INT32_MIN, INT32_MAX, a, b, line, column); }
static int32_t ae_mul_i32(int32_t a, int32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MUL_S(int32_t, INT32_MIN, INT32_MAX, a, b, line, column); }
static int32_t ae_div_i32(int32_t a, int32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_DIV_S(int32_t, INT32_MIN, a, b, line, column); }
static int32_t ae_mod_i32(int32_t a, int32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MOD_S(int32_t, INT32_MIN, a, b, line, column); }
static int32_t ae_neg_i32(int32_t a, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_NEG_S(int32_t, INT32_MIN, a, line, column); }
static int32_t ae_shl_i32(int32_t a, int32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHL_S(int32_t, uint32_t, 32, a, b, line, column); }
static int32_t ae_shr_i32(int32_t a, int32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHR_S(int32_t, 32, a, b, line, column); }

static intptr_t ae_add_isize(intptr_t a, intptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_ADD_S(intptr_t, INTPTR_MIN, INTPTR_MAX, a, b, line, column); }
static intptr_t ae_sub_isize(intptr_t a, intptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SUB_S(intptr_t, INTPTR_MIN, INTPTR_MAX, a, b, line, column); }
static intptr_t ae_mul_isize(intptr_t a, intptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MUL_S(intptr_t, INTPTR_MIN, INTPTR_MAX, a, b, line, column); }
static intptr_t ae_div_isize(intptr_t a, intptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_DIV_S(intptr_t, INTPTR_MIN, a, b, line, column); }
static intptr_t ae_mod_isize(intptr_t a, intptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MOD_S(intptr_t, INTPTR_MIN, a, b, line, column); }
static intptr_t ae_neg_isize(intptr_t a, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_NEG_S(intptr_t, INTPTR_MIN, a, line, column); }
static intptr_t ae_shl_isize(intptr_t a, intptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHL_S(intptr_t, uintptr_t, (intptr_t)(sizeof(intptr_t) * 8), a, b, line, column); }
static intptr_t ae_shr_isize(intptr_t a, intptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHR_S(intptr_t, (intptr_t)(sizeof(intptr_t) * 8), a, b, line, column); }

static uint16_t ae_add_u16(uint16_t a, uint16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_ADD_U(uint16_t, UINT16_MAX, a, b, line, column); }
static uint16_t ae_sub_u16(uint16_t a, uint16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SUB_U(uint16_t, a, b, line, column); }
static uint16_t ae_mul_u16(uint16_t a, uint16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MUL_U(uint16_t, UINT16_MAX, a, b, line, column); }
static uint16_t ae_div_u16(uint16_t a, uint16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_DIV_U(uint16_t, a, b, line, column); }
static uint16_t ae_mod_u16(uint16_t a, uint16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MOD_U(uint16_t, a, b, line, column); }
static uint16_t ae_shl_u16(uint16_t a, uint16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHL_U(uint16_t, 16, a, b, line, column); }
static uint16_t ae_shr_u16(uint16_t a, uint16_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHR_U(uint16_t, 16, a, b, line, column); }

static uint32_t ae_add_u32(uint32_t a, uint32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_ADD_U(uint32_t, UINT32_MAX, a, b, line, column); }
static uint32_t ae_sub_u32(uint32_t a, uint32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SUB_U(uint32_t, a, b, line, column); }
static uint32_t ae_mul_u32(uint32_t a, uint32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MUL_U(uint32_t, UINT32_MAX, a, b, line, column); }
static uint32_t ae_div_u32(uint32_t a, uint32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_DIV_U(uint32_t, a, b, line, column); }
static uint32_t ae_mod_u32(uint32_t a, uint32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MOD_U(uint32_t, a, b, line, column); }
static uint32_t ae_shl_u32(uint32_t a, uint32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHL_U(uint32_t, 32, a, b, line, column); }
static uint32_t ae_shr_u32(uint32_t a, uint32_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHR_U(uint32_t, 32, a, b, line, column); }

static uint64_t ae_add_u64(uint64_t a, uint64_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_ADD_U(uint64_t, UINT64_MAX, a, b, line, column); }
static uint64_t ae_sub_u64(uint64_t a, uint64_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SUB_U(uint64_t, a, b, line, column); }
static uint64_t ae_mul_u64(uint64_t a, uint64_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MUL_U(uint64_t, UINT64_MAX, a, b, line, column); }
static uint64_t ae_div_u64(uint64_t a, uint64_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_DIV_U(uint64_t, a, b, line, column); }
static uint64_t ae_mod_u64(uint64_t a, uint64_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MOD_U(uint64_t, a, b, line, column); }
static uint64_t ae_shl_u64(uint64_t a, uint64_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHL_U(uint64_t, 64, a, b, line, column); }
static uint64_t ae_shr_u64(uint64_t a, uint64_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHR_U(uint64_t, 64, a, b, line, column); }

static uintptr_t ae_add_usize(uintptr_t a, uintptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_ADD_U(uintptr_t, UINTPTR_MAX, a, b, line, column); }
static uintptr_t ae_sub_usize(uintptr_t a, uintptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SUB_U(uintptr_t, a, b, line, column); }
static uintptr_t ae_mul_usize(uintptr_t a, uintptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MUL_U(uintptr_t, UINTPTR_MAX, a, b, line, column); }
static uintptr_t ae_div_usize(uintptr_t a, uintptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_DIV_U(uintptr_t, a, b, line, column); }
static uintptr_t ae_mod_usize(uintptr_t a, uintptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_MOD_U(uintptr_t, a, b, line, column); }
static uintptr_t ae_shl_usize(uintptr_t a, uintptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHL_U(uintptr_t, (uintptr_t)(sizeof(uintptr_t) * 8), a, b, line, column); }
static uintptr_t ae_shr_usize(uintptr_t a, uintptr_t b, size_t line, size_t column) { /* ae_int_macros */ AE_CHK_SHR_U(uintptr_t, (uintptr_t)(sizeof(uintptr_t) * 8), a, b, line, column); }

static int8_t ae_wrap_add_i8(int8_t a, int8_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(int8_t, uint8_t, +, a, b); }
static int8_t ae_wrap_sub_i8(int8_t a, int8_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(int8_t, uint8_t, -, a, b); }
static int8_t ae_wrap_mul_i8(int8_t a, int8_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(int8_t, uint8_t, *, a, b); }
static int8_t ae_wrap_neg_i8(int8_t a) { /* ae_int_macros */ AE_WRAP_NEG_S(int8_t, uint8_t, a); }
static int8_t ae_sat_add_i8(int8_t a, int8_t b) { /* ae_int_macros */ AE_SAT_ADD_S(int8_t, INT8_MIN, INT8_MAX, a, b); }
static int8_t ae_sat_sub_i8(int8_t a, int8_t b) { /* ae_int_macros */ AE_SAT_SUB_S(int8_t, INT8_MIN, INT8_MAX, a, b); }
static int8_t ae_sat_mul_i8(int8_t a, int8_t b) { /* ae_int_macros */ AE_SAT_MUL_S(int8_t, INT8_MIN, INT8_MAX, a, b); }
static bool ae_opt_add_i8(int8_t a, int8_t b, int8_t *out) { /* ae_int_macros */ AE_OPT_ADD_S(int8_t, INT8_MIN, INT8_MAX, a, b, out); }
static bool ae_opt_sub_i8(int8_t a, int8_t b, int8_t *out) { /* ae_int_macros */ AE_OPT_SUB_S(int8_t, INT8_MIN, INT8_MAX, a, b, out); }
static bool ae_opt_mul_i8(int8_t a, int8_t b, int8_t *out) { /* ae_int_macros */ AE_OPT_MUL_S(int8_t, INT8_MIN, INT8_MAX, a, b, out); }
static bool ae_opt_div_i8(int8_t a, int8_t b, int8_t *out) { /* ae_int_macros */ AE_OPT_DIV_S(int8_t, INT8_MIN, a, b, out); }
static bool ae_opt_mod_i8(int8_t a, int8_t b, int8_t *out) { /* ae_int_macros */ AE_OPT_MOD_S(int8_t, INT8_MIN, a, b, out); }
static bool ae_opt_neg_i8(int8_t a, int8_t *out) { /* ae_int_macros */ AE_OPT_NEG_S(int8_t, INT8_MIN, a, out); }

static int16_t ae_wrap_add_i16(int16_t a, int16_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(int16_t, uint16_t, +, a, b); }
static int16_t ae_wrap_sub_i16(int16_t a, int16_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(int16_t, uint16_t, -, a, b); }
static int16_t ae_wrap_mul_i16(int16_t a, int16_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(int16_t, uint16_t, *, a, b); }
static int16_t ae_wrap_neg_i16(int16_t a) { /* ae_int_macros */ AE_WRAP_NEG_S(int16_t, uint16_t, a); }
static int16_t ae_sat_add_i16(int16_t a, int16_t b) { /* ae_int_macros */ AE_SAT_ADD_S(int16_t, INT16_MIN, INT16_MAX, a, b); }
static int16_t ae_sat_sub_i16(int16_t a, int16_t b) { /* ae_int_macros */ AE_SAT_SUB_S(int16_t, INT16_MIN, INT16_MAX, a, b); }
static int16_t ae_sat_mul_i16(int16_t a, int16_t b) { /* ae_int_macros */ AE_SAT_MUL_S(int16_t, INT16_MIN, INT16_MAX, a, b); }
static bool ae_opt_add_i16(int16_t a, int16_t b, int16_t *out) { /* ae_int_macros */ AE_OPT_ADD_S(int16_t, INT16_MIN, INT16_MAX, a, b, out); }
static bool ae_opt_sub_i16(int16_t a, int16_t b, int16_t *out) { /* ae_int_macros */ AE_OPT_SUB_S(int16_t, INT16_MIN, INT16_MAX, a, b, out); }
static bool ae_opt_mul_i16(int16_t a, int16_t b, int16_t *out) { /* ae_int_macros */ AE_OPT_MUL_S(int16_t, INT16_MIN, INT16_MAX, a, b, out); }
static bool ae_opt_div_i16(int16_t a, int16_t b, int16_t *out) { /* ae_int_macros */ AE_OPT_DIV_S(int16_t, INT16_MIN, a, b, out); }
static bool ae_opt_mod_i16(int16_t a, int16_t b, int16_t *out) { /* ae_int_macros */ AE_OPT_MOD_S(int16_t, INT16_MIN, a, b, out); }
static bool ae_opt_neg_i16(int16_t a, int16_t *out) { /* ae_int_macros */ AE_OPT_NEG_S(int16_t, INT16_MIN, a, out); }

static int32_t ae_wrap_add_i32(int32_t a, int32_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(int32_t, uint32_t, +, a, b); }
static int32_t ae_wrap_sub_i32(int32_t a, int32_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(int32_t, uint32_t, -, a, b); }
static int32_t ae_wrap_mul_i32(int32_t a, int32_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(int32_t, uint32_t, *, a, b); }
static int32_t ae_wrap_neg_i32(int32_t a) { /* ae_int_macros */ AE_WRAP_NEG_S(int32_t, uint32_t, a); }
static int32_t ae_sat_add_i32(int32_t a, int32_t b) { /* ae_int_macros */ AE_SAT_ADD_S(int32_t, INT32_MIN, INT32_MAX, a, b); }
static int32_t ae_sat_sub_i32(int32_t a, int32_t b) { /* ae_int_macros */ AE_SAT_SUB_S(int32_t, INT32_MIN, INT32_MAX, a, b); }
static int32_t ae_sat_mul_i32(int32_t a, int32_t b) { /* ae_int_macros */ AE_SAT_MUL_S(int32_t, INT32_MIN, INT32_MAX, a, b); }
static bool ae_opt_add_i32(int32_t a, int32_t b, int32_t *out) { /* ae_int_macros */ AE_OPT_ADD_S(int32_t, INT32_MIN, INT32_MAX, a, b, out); }
static bool ae_opt_sub_i32(int32_t a, int32_t b, int32_t *out) { /* ae_int_macros */ AE_OPT_SUB_S(int32_t, INT32_MIN, INT32_MAX, a, b, out); }
static bool ae_opt_mul_i32(int32_t a, int32_t b, int32_t *out) { /* ae_int_macros */ AE_OPT_MUL_S(int32_t, INT32_MIN, INT32_MAX, a, b, out); }
static bool ae_opt_div_i32(int32_t a, int32_t b, int32_t *out) { /* ae_int_macros */ AE_OPT_DIV_S(int32_t, INT32_MIN, a, b, out); }
static bool ae_opt_mod_i32(int32_t a, int32_t b, int32_t *out) { /* ae_int_macros */ AE_OPT_MOD_S(int32_t, INT32_MIN, a, b, out); }
static bool ae_opt_neg_i32(int32_t a, int32_t *out) { /* ae_int_macros */ AE_OPT_NEG_S(int32_t, INT32_MIN, a, out); }

static int64_t ae_wrap_add_i64(int64_t a, int64_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(int64_t, uint64_t, +, a, b); }
static int64_t ae_wrap_sub_i64(int64_t a, int64_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(int64_t, uint64_t, -, a, b); }
static int64_t ae_wrap_mul_i64(int64_t a, int64_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(int64_t, uint64_t, *, a, b); }
static int64_t ae_wrap_neg_i64(int64_t a) { /* ae_int_macros */ AE_WRAP_NEG_S(int64_t, uint64_t, a); }
static int64_t ae_sat_add_i64(int64_t a, int64_t b) { /* ae_int_macros */ AE_SAT_ADD_S(int64_t, INT64_MIN, INT64_MAX, a, b); }
static int64_t ae_sat_sub_i64(int64_t a, int64_t b) { /* ae_int_macros */ AE_SAT_SUB_S(int64_t, INT64_MIN, INT64_MAX, a, b); }
static int64_t ae_sat_mul_i64(int64_t a, int64_t b) { /* ae_int_macros */ AE_SAT_MUL_S(int64_t, INT64_MIN, INT64_MAX, a, b); }
static bool ae_opt_add_i64(int64_t a, int64_t b, int64_t *out) { /* ae_int_macros */ AE_OPT_ADD_S(int64_t, INT64_MIN, INT64_MAX, a, b, out); }
static bool ae_opt_sub_i64(int64_t a, int64_t b, int64_t *out) { /* ae_int_macros */ AE_OPT_SUB_S(int64_t, INT64_MIN, INT64_MAX, a, b, out); }
static bool ae_opt_mul_i64(int64_t a, int64_t b, int64_t *out) { /* ae_int_macros */ AE_OPT_MUL_S(int64_t, INT64_MIN, INT64_MAX, a, b, out); }
static bool ae_opt_div_i64(int64_t a, int64_t b, int64_t *out) { /* ae_int_macros */ AE_OPT_DIV_S(int64_t, INT64_MIN, a, b, out); }
static bool ae_opt_mod_i64(int64_t a, int64_t b, int64_t *out) { /* ae_int_macros */ AE_OPT_MOD_S(int64_t, INT64_MIN, a, b, out); }
static bool ae_opt_neg_i64(int64_t a, int64_t *out) { /* ae_int_macros */ AE_OPT_NEG_S(int64_t, INT64_MIN, a, out); }

static intptr_t ae_wrap_add_isize(intptr_t a, intptr_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(intptr_t, uintptr_t, +, a, b); }
static intptr_t ae_wrap_sub_isize(intptr_t a, intptr_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(intptr_t, uintptr_t, -, a, b); }
static intptr_t ae_wrap_mul_isize(intptr_t a, intptr_t b) { /* ae_int_macros */ AE_WRAP_BIN_S(intptr_t, uintptr_t, *, a, b); }
static intptr_t ae_wrap_neg_isize(intptr_t a) { /* ae_int_macros */ AE_WRAP_NEG_S(intptr_t, uintptr_t, a); }
static intptr_t ae_sat_add_isize(intptr_t a, intptr_t b) { /* ae_int_macros */ AE_SAT_ADD_S(intptr_t, INTPTR_MIN, INTPTR_MAX, a, b); }
static intptr_t ae_sat_sub_isize(intptr_t a, intptr_t b) { /* ae_int_macros */ AE_SAT_SUB_S(intptr_t, INTPTR_MIN, INTPTR_MAX, a, b); }
static intptr_t ae_sat_mul_isize(intptr_t a, intptr_t b) { /* ae_int_macros */ AE_SAT_MUL_S(intptr_t, INTPTR_MIN, INTPTR_MAX, a, b); }
static bool ae_opt_add_isize(intptr_t a, intptr_t b, intptr_t *out) { /* ae_int_macros */ AE_OPT_ADD_S(intptr_t, INTPTR_MIN, INTPTR_MAX, a, b, out); }
static bool ae_opt_sub_isize(intptr_t a, intptr_t b, intptr_t *out) { /* ae_int_macros */ AE_OPT_SUB_S(intptr_t, INTPTR_MIN, INTPTR_MAX, a, b, out); }
static bool ae_opt_mul_isize(intptr_t a, intptr_t b, intptr_t *out) { /* ae_int_macros */ AE_OPT_MUL_S(intptr_t, INTPTR_MIN, INTPTR_MAX, a, b, out); }
static bool ae_opt_div_isize(intptr_t a, intptr_t b, intptr_t *out) { /* ae_int_macros */ AE_OPT_DIV_S(intptr_t, INTPTR_MIN, a, b, out); }
static bool ae_opt_mod_isize(intptr_t a, intptr_t b, intptr_t *out) { /* ae_int_macros */ AE_OPT_MOD_S(intptr_t, INTPTR_MIN, a, b, out); }
static bool ae_opt_neg_isize(intptr_t a, intptr_t *out) { /* ae_int_macros */ AE_OPT_NEG_S(intptr_t, INTPTR_MIN, a, out); }

static uint8_t ae_wrap_add_u8(uint8_t a, uint8_t b) { return (uint8_t)(a + b); }
static uint8_t ae_wrap_sub_u8(uint8_t a, uint8_t b) { return (uint8_t)(a - b); }
static uint8_t ae_wrap_mul_u8(uint8_t a, uint8_t b) { return (uint8_t)(a * b); }
static uint8_t ae_wrap_neg_u8(uint8_t a) { return (uint8_t)(0 - a); }
static uint8_t ae_sat_add_u8(uint8_t a, uint8_t b) { /* ae_int_macros */ AE_SAT_ADD_U(uint8_t, UINT8_MAX, a, b); }
static uint8_t ae_sat_sub_u8(uint8_t a, uint8_t b) { /* ae_int_macros */ AE_SAT_SUB_U(uint8_t, a, b); }
static uint8_t ae_sat_mul_u8(uint8_t a, uint8_t b) { /* ae_int_macros */ AE_SAT_MUL_U(uint8_t, UINT8_MAX, a, b); }
static bool ae_opt_add_u8(uint8_t a, uint8_t b, uint8_t *out) { /* ae_int_macros */ AE_OPT_ADD_U(uint8_t, UINT8_MAX, a, b, out); }
static bool ae_opt_sub_u8(uint8_t a, uint8_t b, uint8_t *out) { /* ae_int_macros */ AE_OPT_SUB_U(uint8_t, a, b, out); }
static bool ae_opt_mul_u8(uint8_t a, uint8_t b, uint8_t *out) { /* ae_int_macros */ AE_OPT_MUL_U(uint8_t, UINT8_MAX, a, b, out); }
static bool ae_opt_div_u8(uint8_t a, uint8_t b, uint8_t *out) { /* ae_int_macros */ AE_OPT_DIV_U(uint8_t, a, b, out); }
static bool ae_opt_mod_u8(uint8_t a, uint8_t b, uint8_t *out) { /* ae_int_macros */ AE_OPT_MOD_U(uint8_t, a, b, out); }

static uint16_t ae_wrap_add_u16(uint16_t a, uint16_t b) { return (uint16_t)(a + b); }
static uint16_t ae_wrap_sub_u16(uint16_t a, uint16_t b) { return (uint16_t)(a - b); }
static uint16_t ae_wrap_mul_u16(uint16_t a, uint16_t b) { return (uint16_t)(a * b); }
static uint16_t ae_wrap_neg_u16(uint16_t a) { return (uint16_t)(0 - a); }
static uint16_t ae_sat_add_u16(uint16_t a, uint16_t b) { /* ae_int_macros */ AE_SAT_ADD_U(uint16_t, UINT16_MAX, a, b); }
static uint16_t ae_sat_sub_u16(uint16_t a, uint16_t b) { /* ae_int_macros */ AE_SAT_SUB_U(uint16_t, a, b); }
static uint16_t ae_sat_mul_u16(uint16_t a, uint16_t b) { /* ae_int_macros */ AE_SAT_MUL_U(uint16_t, UINT16_MAX, a, b); }
static bool ae_opt_add_u16(uint16_t a, uint16_t b, uint16_t *out) { /* ae_int_macros */ AE_OPT_ADD_U(uint16_t, UINT16_MAX, a, b, out); }
static bool ae_opt_sub_u16(uint16_t a, uint16_t b, uint16_t *out) { /* ae_int_macros */ AE_OPT_SUB_U(uint16_t, a, b, out); }
static bool ae_opt_mul_u16(uint16_t a, uint16_t b, uint16_t *out) { /* ae_int_macros */ AE_OPT_MUL_U(uint16_t, UINT16_MAX, a, b, out); }
static bool ae_opt_div_u16(uint16_t a, uint16_t b, uint16_t *out) { /* ae_int_macros */ AE_OPT_DIV_U(uint16_t, a, b, out); }
static bool ae_opt_mod_u16(uint16_t a, uint16_t b, uint16_t *out) { /* ae_int_macros */ AE_OPT_MOD_U(uint16_t, a, b, out); }

static uint32_t ae_wrap_add_u32(uint32_t a, uint32_t b) { return (uint32_t)(a + b); }
static uint32_t ae_wrap_sub_u32(uint32_t a, uint32_t b) { return (uint32_t)(a - b); }
static uint32_t ae_wrap_mul_u32(uint32_t a, uint32_t b) { return (uint32_t)(a * b); }
static uint32_t ae_wrap_neg_u32(uint32_t a) { return (uint32_t)(0 - a); }
static uint32_t ae_sat_add_u32(uint32_t a, uint32_t b) { /* ae_int_macros */ AE_SAT_ADD_U(uint32_t, UINT32_MAX, a, b); }
static uint32_t ae_sat_sub_u32(uint32_t a, uint32_t b) { /* ae_int_macros */ AE_SAT_SUB_U(uint32_t, a, b); }
static uint32_t ae_sat_mul_u32(uint32_t a, uint32_t b) { /* ae_int_macros */ AE_SAT_MUL_U(uint32_t, UINT32_MAX, a, b); }
static bool ae_opt_add_u32(uint32_t a, uint32_t b, uint32_t *out) { /* ae_int_macros */ AE_OPT_ADD_U(uint32_t, UINT32_MAX, a, b, out); }
static bool ae_opt_sub_u32(uint32_t a, uint32_t b, uint32_t *out) { /* ae_int_macros */ AE_OPT_SUB_U(uint32_t, a, b, out); }
static bool ae_opt_mul_u32(uint32_t a, uint32_t b, uint32_t *out) { /* ae_int_macros */ AE_OPT_MUL_U(uint32_t, UINT32_MAX, a, b, out); }
static bool ae_opt_div_u32(uint32_t a, uint32_t b, uint32_t *out) { /* ae_int_macros */ AE_OPT_DIV_U(uint32_t, a, b, out); }
static bool ae_opt_mod_u32(uint32_t a, uint32_t b, uint32_t *out) { /* ae_int_macros */ AE_OPT_MOD_U(uint32_t, a, b, out); }

static uint64_t ae_wrap_add_u64(uint64_t a, uint64_t b) { return (uint64_t)(a + b); }
static uint64_t ae_wrap_sub_u64(uint64_t a, uint64_t b) { return (uint64_t)(a - b); }
static uint64_t ae_wrap_mul_u64(uint64_t a, uint64_t b) { return (uint64_t)(a * b); }
static uint64_t ae_wrap_neg_u64(uint64_t a) { return (uint64_t)(0 - a); }
static uint64_t ae_sat_add_u64(uint64_t a, uint64_t b) { /* ae_int_macros */ AE_SAT_ADD_U(uint64_t, UINT64_MAX, a, b); }
static uint64_t ae_sat_sub_u64(uint64_t a, uint64_t b) { /* ae_int_macros */ AE_SAT_SUB_U(uint64_t, a, b); }
static uint64_t ae_sat_mul_u64(uint64_t a, uint64_t b) { /* ae_int_macros */ AE_SAT_MUL_U(uint64_t, UINT64_MAX, a, b); }
static bool ae_opt_add_u64(uint64_t a, uint64_t b, uint64_t *out) { /* ae_int_macros */ AE_OPT_ADD_U(uint64_t, UINT64_MAX, a, b, out); }
static bool ae_opt_sub_u64(uint64_t a, uint64_t b, uint64_t *out) { /* ae_int_macros */ AE_OPT_SUB_U(uint64_t, a, b, out); }
static bool ae_opt_mul_u64(uint64_t a, uint64_t b, uint64_t *out) { /* ae_int_macros */ AE_OPT_MUL_U(uint64_t, UINT64_MAX, a, b, out); }
static bool ae_opt_div_u64(uint64_t a, uint64_t b, uint64_t *out) { /* ae_int_macros */ AE_OPT_DIV_U(uint64_t, a, b, out); }
static bool ae_opt_mod_u64(uint64_t a, uint64_t b, uint64_t *out) { /* ae_int_macros */ AE_OPT_MOD_U(uint64_t, a, b, out); }

static uintptr_t ae_wrap_add_usize(uintptr_t a, uintptr_t b) { return (uintptr_t)(a + b); }
static uintptr_t ae_wrap_sub_usize(uintptr_t a, uintptr_t b) { return (uintptr_t)(a - b); }
static uintptr_t ae_wrap_mul_usize(uintptr_t a, uintptr_t b) { return (uintptr_t)(a * b); }
static uintptr_t ae_wrap_neg_usize(uintptr_t a) { return (uintptr_t)(0 - a); }
static uintptr_t ae_sat_add_usize(uintptr_t a, uintptr_t b) { /* ae_int_macros */ AE_SAT_ADD_U(uintptr_t, UINTPTR_MAX, a, b); }
static uintptr_t ae_sat_sub_usize(uintptr_t a, uintptr_t b) { /* ae_int_macros */ AE_SAT_SUB_U(uintptr_t, a, b); }
static uintptr_t ae_sat_mul_usize(uintptr_t a, uintptr_t b) { /* ae_int_macros */ AE_SAT_MUL_U(uintptr_t, UINTPTR_MAX, a, b); }
static bool ae_opt_add_usize(uintptr_t a, uintptr_t b, uintptr_t *out) { /* ae_int_macros */ AE_OPT_ADD_U(uintptr_t, UINTPTR_MAX, a, b, out); }
static bool ae_opt_sub_usize(uintptr_t a, uintptr_t b, uintptr_t *out) { /* ae_int_macros */ AE_OPT_SUB_U(uintptr_t, a, b, out); }
static bool ae_opt_mul_usize(uintptr_t a, uintptr_t b, uintptr_t *out) { /* ae_int_macros */ AE_OPT_MUL_U(uintptr_t, UINTPTR_MAX, a, b, out); }
static bool ae_opt_div_usize(uintptr_t a, uintptr_t b, uintptr_t *out) { /* ae_int_macros */ AE_OPT_DIV_U(uintptr_t, a, b, out); }
static bool ae_opt_mod_usize(uintptr_t a, uintptr_t b, uintptr_t *out) { /* ae_int_macros */ AE_OPT_MOD_U(uintptr_t, a, b, out); }

static size_t ae_index(int64_t index, size_t len, size_t line, size_t column) {
    if (index < 0 || (uint64_t)index >= len) ae_fail("array index out of bounds", line, column);
    return (size_t)index;
}

// Owned length-carrying strings (ADR-8): len/slice are O(1); buffers stay
// NUL-terminated for C interop. Concatenation consumes both operands; moves
// copy the struct and forfeit the slot; releases are idempotent so
// overlapping release paths can never double-free.
typedef struct { char *ptr; int64_t len; } ae_string;
static const char ae_missing_key_text[] = "key not found";
static void ae_str_release(ae_string *slot) {
    // The miss text is read-only data, so release skips it by identity instead
    // of freeing it. Equality is defined for unrelated pointers; a range test
    // with < or > would not be.
    if (slot->ptr && slot->ptr != ae_missing_key_text) ae_free(slot->ptr);
    slot->ptr = NULL;
    slot->len = 0;
}
// Borrowed string view (ADR-8): zero-copy, never released. Views point into
// an owning buffer; the compile-time borrow tracker keeps the base alive.
typedef struct { const char *ptr; int64_t len; } ae_strview;
#define AE_VIEW(s) ((ae_strview){(s).ptr, (s).len})

// `print`'s shapes, all ending in a newline and all through one sink, so output
// keeps the order the program wrote it in.
static void ae_print_view(ae_strview text) {
    if (!ae_emit(text.ptr, text.len, 1)) ae_fail("output error", 0, 0);
}
// Raw console writes: the text goes out byte for byte without a trailing
// newline, which `print` cannot express. `ae_write_stdout` reuses the console
// sink so Windows UTF-8 output keeps the same handling as `print`; stderr has
// no console sink and uses the C stream directly.
static int64_t ae_write_stdout(ae_strview text) {
    if (text.len > 0 && !ae_emit(text.ptr, text.len, 0)) return -1;
    if (fflush(stdout) != 0) return -1;
    return text.len;
}
static int64_t ae_write_stderr(ae_strview text) {
    if (text.len > 0 && fwrite(text.ptr, 1, (size_t)text.len, stderr) != (size_t)text.len) return -1;
    fflush(stderr);
    return text.len;
}
// Block the current thread for `ms` milliseconds (negative or zero is a
// no-op) and return the requested duration. Backoff loops and CLI retry
// scheduling use this instead of spinning on the clock.
static int64_t ae_sleep_ms(int64_t ms) {
    if (ms <= 0) return 0;
#ifdef _WIN32
    extern void Sleep(unsigned long ms); /* win32-declared */
    Sleep((unsigned long)ms);
#else
    struct timespec ts;
    ts.tv_sec = (time_t)(ms / 1000);
    ts.tv_nsec = (long)((ms % 1000) * 1000000L);
    nanosleep(&ts, NULL);
#endif
    return ms;
}
static void ae_print_i64(int64_t value) {
    char buffer[32];
    const int length = snprintf(buffer, sizeof buffer, "%" PRId64, value);
    if (length <= 0 || !ae_emit(buffer, length, 1)) ae_fail("output error", 0, 0);
}
static void ae_print_u64(uint64_t value) {
    char buffer[32];
    const int length = snprintf(buffer, sizeof buffer, "%" PRIu64, value);
    if (length <= 0 || !ae_emit(buffer, length, 1)) ae_fail("output error", 0, 0);
}
static void ae_print_cstr(const char *text) {
    ae_print_view((ae_strview){ text, (int64_t)strlen(text) });
}
static void ae_print_bool(bool value) {
    if (!ae_emit(value ? "true" : "false", value ? 4 : 5, 1)) ae_fail("output error", 0, 0);
}
static size_t ae_utf8_encode(uint32_t cp, char out[4]) {
    if (cp <= 0x7Fu) {
        out[0] = (char)cp;
        return 1;
    } else if (cp <= 0x7FFu) {
        out[0] = (char)(0xC0u | (cp >> 6));
        out[1] = (char)(0x80u | (cp & 0x3Fu));
        return 2;
    } else if (cp <= 0xFFFFu) {
        out[0] = (char)(0xE0u | (cp >> 12));
        out[1] = (char)(0x80u | ((cp >> 6) & 0x3Fu));
        out[2] = (char)(0x80u | (cp & 0x3Fu));
        return 3;
    } else {
        out[0] = (char)(0xF0u | (cp >> 18));
        out[1] = (char)(0x80u | ((cp >> 12) & 0x3Fu));
        out[2] = (char)(0x80u | ((cp >> 6) & 0x3Fu));
        out[3] = (char)(0x80u | (cp & 0x3Fu));
        return 4;
    }
}
static void ae_print_char(uint32_t value) {
    char buf[4];
    const size_t len = ae_utf8_encode(value, buf);
    if (!ae_emit(buf, (int64_t)len, 1)) ae_fail("output error", 0, 0);
}
static uint32_t ae_u32_to_char(uint32_t value, size_t line, size_t column) {
    if (value > 0x10FFFFu || (value >= 0xD800u && value <= 0xDFFFu)) {
        ae_fail("invalid Unicode scalar value", line, column);
    }
    return value;
}
static ae_string ae_str_from(const char *text, size_t line, size_t column) {
    size_t n = strlen(text);
    char *copy = ae_alloc(n + 1, line, column);
    memcpy(copy, text, n + 1);
    ae_string s = { copy, (int64_t)n };
    return s;
}
static ae_string ae_str_cat(ae_string a, ae_string b, size_t line, size_t column) {
    if (a.len > INT64_MAX - b.len) { ae_str_release(&a); ae_str_release(&b); ae_fail("string too long", line, column); }
    const int64_t total = a.len + b.len;
    char *out = ae_alloc((size_t)total + 1, line, column);
    memcpy(out, a.ptr, (size_t)a.len);
    memcpy(out + a.len, b.ptr, (size_t)b.len + 1);
    ae_str_release(&a); ae_str_release(&b);
    ae_string s = { out, total };
    return s;
}
// Concatenations with a literal keep the program text out of the allocator:
// a literal is not an owned value, so it is neither copied into the heap
// first nor freed afterwards; the result owns one new buffer. strlen on a
// literal folds to a constant, so the length costs nothing.
// Formats an i64 into a caller-owned buffer (always >= 24 bytes) and returns
// the length. Same formatter as ae_to_string, minus the heap round-trip:
// a temp that dies inside one expression never needs to own memory.
static int64_t ae_int_to_buf(int64_t value, char *buffer, size_t line, size_t column) {
    const int length = snprintf(buffer, 24, "%" PRId64, value);
    if (length < 0 || length >= 24) ae_fail("cannot format integer", line, column);
    return length;
}
static int64_t ae_u64_to_buf(uint64_t value, char *buffer, size_t line, size_t column) {
    const int length = snprintf(buffer, 24, "%" PRIu64, value);
    if (length < 0 || length >= 24) ae_fail("cannot format integer", line, column);
    return length;
}
// `"lit" + to_string(n)` with the digits formatted on the stack: the result
// owns one buffer, and neither the literal nor the digits touch the allocator.
static ae_string ae_str_cat_lit_buf(const char *lit, const char *digits, int64_t len, size_t line, size_t column) {
    const size_t n = strlen(lit);
    if (len > INT64_MAX - (int64_t)n) ae_fail("string too long", line, column);
    char *out = ae_alloc(n + (size_t)len + 1, line, column);
    memcpy(out, lit, n);
    memcpy(out + n, digits, (size_t)len);
    out[n + len] = 0;
    ae_string s = { out, (int64_t)n + len };
    return s;
}
// `to_string(n) + "lit"`: the digits go in front, same zero-alloc rule.
static ae_string ae_str_cat_buf_lit(const char *digits, int64_t len, const char *lit, size_t line, size_t column) {
    const size_t n = strlen(lit);
    if (len > INT64_MAX - (int64_t)n) ae_fail("string too long", line, column);
    char *out = ae_alloc((size_t)len + n + 1, line, column);
    memcpy(out, digits, (size_t)len);
    memcpy(out + len, lit, n + 1);
    ae_string s = { out, len + (int64_t)n };
    return s;
}
static ae_string ae_str_cat_lit_left(const char *lit, ae_string b, size_t line, size_t column) {
    const size_t n = strlen(lit);
    if (b.len > (int64_t)(INT64_MAX - (int64_t)n)) { ae_str_release(&b); ae_fail("string too long", line, column); }
    const int64_t total = (int64_t)n + b.len;
    char *out = ae_alloc((size_t)total + 1, line, column);
    memcpy(out, lit, n);
    memcpy(out + n, b.ptr, (size_t)b.len + 1);
    ae_str_release(&b);
    ae_string s = { out, total };
    return s;
}
static ae_string ae_str_cat_lit_right(ae_string a, const char *lit, size_t line, size_t column) {
    const size_t n = strlen(lit);
    if ((int64_t)n > INT64_MAX - a.len) { ae_str_release(&a); ae_fail("string too long", line, column); }
    const int64_t total = a.len + (int64_t)n;
    char *out = ae_alloc((size_t)total + 1, line, column);
    memcpy(out, a.ptr, (size_t)a.len);
    memcpy(out + a.len, lit, n + 1);
    ae_str_release(&a);
    ae_string s = { out, total };
    return s;
}
static void ae_str_forfeit(ae_string *slot) { slot->ptr = NULL; slot->len = 0; }
static bool ae_str_eq(ae_strview a, ae_strview b) {
    if (a.len != b.len) return false;
    // Map keys are short ("k1234"): a byte loop inlines and beats a memcmp call
    // whose fixed cost is several times the comparison itself (ADR-56).
    if (a.len <= 8) {
        for (int64_t i = 0; i < a.len; i++) {
            if (a.ptr[i] != b.ptr[i]) return false;
        }
        return true;
    }
    return memcmp(a.ptr, b.ptr, (size_t)a.len) == 0;
}
static int64_t ae_str_len(ae_strview s, size_t line, size_t column) {
    (void)line; (void)column;
    return s.len;
}
// UTF-8 (ADR-17): len/slice count bytes, but a slice may not end in the middle
// of a character. Every byte of a multi-byte sequence except the first has the
// pattern 10xxxxxx, so checking that one byte is O(1) and cannot be fooled by
// the slice length. Strings that already contain malformed bytes are left
// alone: the rule forbids introducing broken sequences, it does not validate
// input (read_file and argv are byte streams, and forcing a validation pass
// would make every load O(n) for a guarantee callers rarely want).
static bool ae_utf8_continue(unsigned char byte) { return (byte & 0xC0) == 0x80; }
static void ae_utf8_check(ae_strview s, int64_t start, int64_t end, size_t line, size_t column) {
    if ((start > 0 && start < s.len && ae_utf8_continue((unsigned char)s.ptr[start]))
        || (end > 0 && end < s.len && ae_utf8_continue((unsigned char)s.ptr[end]))) {
        ae_fail("string index splits a UTF-8 character", line, column);
    }
}
static ae_strview ae_slice_view(ae_strview s, int64_t start, int64_t end, size_t line, size_t column) {
    if (start < 0 || end < start || end > s.len) ae_fail("string index out of bounds", line, column);
    ae_utf8_check(s, start, end, line, column);
    ae_strview r = { s.ptr + start, end - start };
    return r;
}
static ae_string ae_str_slice(ae_strview s, int64_t start, int64_t end, size_t line, size_t column) {
    if (start < 0 || end < start || end > s.len) ae_fail("string index out of bounds", line, column);
    ae_utf8_check(s, start, end, line, column);
    char *out = ae_alloc((size_t)(end - start) + 1, line, column);
    memcpy(out, s.ptr + start, (size_t)(end - start));
    out[end - start] = 0;
    ae_string r = { out, end - start };
    return r;
}
// ASCII whitespace, matching what a text file usually contains. Trimming is
// deliberately byte-oriented: it never removes part of a multi-byte character
// (no UTF-8 continuation byte is whitespace).
static bool ae_is_space(unsigned char byte) {
    return byte == ' ' || byte == '\t' || byte == '\n' || byte == '\r' || byte == '\v' || byte == '\f';
}
// Prefix/suffix tests compare bytes, so a suffix check like ends_with(name,
// ".txt") cannot be fooled by a name such as "a.txt.bak" the way contains() can.
static bool ae_starts_with(ae_strview s, ae_strview prefix) {
    return prefix.len <= s.len && (prefix.len == 0 || memcmp(s.ptr, prefix.ptr, (size_t)prefix.len) == 0);
}
static bool ae_ends_with(ae_strview s, ae_strview suffix) {
    return suffix.len <= s.len && (suffix.len == 0 || memcmp(s.ptr + (s.len - suffix.len), suffix.ptr, (size_t)suffix.len) == 0);
}
static bool ae_contains(ae_strview haystack, ae_strview needle, size_t line, size_t column) {
    // strstr carries the platform's optimized substring search; buffers are
    // NUL-terminated so embedded-NUL truncation matches len/bytes semantics.
    (void)line; (void)column;
    if (needle.len == 0) return true;
    if (haystack.len < needle.len) return false;
    return strstr(haystack.ptr, needle.ptr) != NULL;
}

static ae_string ae_str_from_len(const char *p, int64_t n, size_t line, size_t column) {
    char *copy = ae_alloc((size_t)n + 1, line, column);
    memcpy(copy, p, (size_t)n);
    copy[n] = 0;
    ae_string out = { copy, n };
    return out;
}
// Concatenation may not consume a borrowed view, so views are copied into the
// new buffer first. The view itself stays valid and untouched.
static ae_string ae_str_copy_view(ae_strview s, size_t line, size_t column) {
    return ae_str_from_len(s.ptr, s.len, line, column);
}
// Number of characters, i.e. number of bytes that are not continuations. For
// well-formed text that is the codepoint count; for stray continuation bytes
// the count is still monotone and never exceeds the byte length.
static int64_t ae_utf8_len(ae_strview s, size_t line, size_t column) {
    (void)line; (void)column;
    int64_t count = 0;
    for (int64_t i = 0; i < s.len; i++) {
        if (!ae_utf8_continue((unsigned char)s.ptr[i])) count = count + 1;
    }
    return count;
}
// First `n` characters as an owned string: the character-safe way to truncate
// text without computing byte offsets by hand. `n` beyond the end copies
// everything, so a caller can clamp with utf8_len or just ask for a big number.
static ae_string ae_utf8_prefix(ae_strview s, int64_t n, size_t line, size_t column) {
    if (n < 0) ae_fail("character index out of bounds", line, column);
    int64_t at = 0;
    int64_t seen = 0;
    while (at < s.len && seen < n) {
        at = at + 1;
        while (at < s.len && ae_utf8_continue((unsigned char)s.ptr[at])) at = at + 1;
        seen = seen + 1;
    }
    return ae_str_from_len(s.ptr, at, line, column);
}
// Leading and trailing whitespace removed, as a fresh owned string. The result
// is always a valid slice of the input, so it cannot split a character.
static ae_string ae_trim(ae_strview s, size_t line, size_t column) {
    int64_t start = 0;
    int64_t end = s.len;
    while (start < end && ae_is_space((unsigned char)s.ptr[start])) start = start + 1;
    while (end > start && ae_is_space((unsigned char)s.ptr[end - 1])) end = end - 1;
    return ae_str_from_len(s.ptr + start, end - start, line, column);
}
// Replace every non-overlapping occurrence of `from` with `to`, returning a
// fresh owned string. An empty `from` reports the call site; a stream of
// replacements that would overflow the length reports "string too long".
static ae_string ae_replace(ae_strview s, ae_strview from, ae_strview to, size_t line, size_t column) {
    if (from.len == 0) ae_fail("empty separator", line, column);
    int64_t count = 0;
    int64_t at = 0;
    while (at <= s.len - from.len) {
        const char *hit = (const char *)memchr(s.ptr + at, from.ptr[0], (size_t)(s.len - at - from.len + 1));
        if (!hit) break;
        const int64_t i = (int64_t)(hit - s.ptr);
        if (memcmp(s.ptr + i, from.ptr, (size_t)from.len) == 0) {
            count = count + 1;
            at = i + from.len;
        } else {
            at = i + 1;
        }
    }
    if (count == 0) return ae_str_from_len(s.ptr, s.len, line, column);
    if (to.len > from.len && count > (INT64_MAX - s.len) / (to.len - from.len)) {
        ae_fail("string too long", line, column);
    }
    const int64_t out_len = s.len + count * (to.len - from.len);
    char *out = ae_alloc((size_t)out_len + 1, line, column);
    int64_t cursor = 0;
    at = 0;
    while (at <= s.len - from.len) {
        const char *hit = (const char *)memchr(s.ptr + at, from.ptr[0], (size_t)(s.len - at - from.len + 1));
        if (!hit) break;
        const int64_t i = (int64_t)(hit - s.ptr);
        if (memcmp(s.ptr + i, from.ptr, (size_t)from.len) == 0) {
            const int64_t n = i - at;
            if (n > 0) memcpy(out + cursor, s.ptr + at, (size_t)n);
            cursor = cursor + n;
            if (to.len > 0) memcpy(out + cursor, to.ptr, (size_t)to.len);
            cursor = cursor + to.len;
            at = i + from.len;
        } else {
            at = i + 1;
        }
    }
    if (at < s.len) memcpy(out + cursor, s.ptr + at, (size_t)(s.len - at));
    cursor = cursor + (s.len - at);
    out[cursor] = 0;
    ae_string r = { out, cursor };
    return r;
}
static ae_string ae_repeat(ae_strview s, int64_t count, size_t line, size_t column) {
    if (count < 0) ae_fail("negative repeat count", line, column);
    if (s.len > 0 && count > INT64_MAX / s.len) ae_fail("string too long", line, column);
    const int64_t out_len = s.len * count;
    char *out = ae_alloc((size_t)out_len + 1, line, column);
    for (int64_t i = 0; i < count; i++) {
        if (s.len > 0) memcpy(out + i * s.len, s.ptr, (size_t)s.len);
    }
    out[out_len] = 0;
    ae_string rep = { out, out_len };
    return rep;
}

// Owned vector of owned strings. Elements are borrow-only reads.
//
// `arena` is NULL for vectors built element by element (`push`, `args`, `keys`):
// every element owns its own buffer and is released individually. `split` and
// `lines` instead copy all tokens into one arena and point every element into
// it, so N tokens cost two allocations instead of N (ADR-49). Elements whose
// pointer lies inside the arena are cleared without freeing; the arena is
// released with the vector.
typedef struct { ae_string *data; int64_t len; int64_t cap; char *arena; int64_t arena_len; } ae_strvec;
static int ae_strvec_borrowed(const ae_strvec *v, const ae_string *s) {
    // Compare as integers: two pointers into unrelated objects have no defined
    // ordering in ISO C, but their uintptr_t values are comparable here.
    return v->arena != NULL
        && s->ptr != NULL
        && (uintptr_t)s->ptr >= (uintptr_t)v->arena
        && (uintptr_t)s->ptr < (uintptr_t)v->arena + (uintptr_t)v->arena_len;
}
static ae_strvec ae_strvec_new(size_t line, size_t column) {
    ae_strvec v;
    v.len = 0;
    v.cap = 4;
    v.data = ae_alloc((size_t)v.cap * sizeof(ae_string), line, column);
    v.arena = NULL;
    v.arena_len = 0;
    return v;
}
static void ae_strvec_push(ae_strvec *v, ae_string s, size_t line, size_t column) {
    if (v->len == v->cap) {
        // A fused `lines("")` vector starts at capacity 0, so growth must have a
        // floor; doubling from zero would ask for zero bytes and then write
        // past it.
        if (v->cap > INT64_MAX / 2) ae_fail("vector too large", line, column);
        int64_t ncap = v->cap < 4 ? 4 : v->cap * 2;
        ae_string *nd = ae_alloc_resize(v->data, (size_t)ncap * sizeof(ae_string), line, column);
        v->data = nd;
        v->cap = ncap;
    }
    v->data[v->len] = s;
    v->len = v->len + 1;
}
// `insert(v, i, x)`: open a slot at `i` (0..=len) and move `x` in. Growth
// mirrors push's floor-at-four rule.
static void ae_strvec_insert(ae_strvec *v, int64_t index, ae_string s, size_t line, size_t column) {
    if (index < 0 || index > v->len) ae_fail("vector insert index out of bounds", line, column);
    if (v->len == v->cap) {
        if (v->cap > INT64_MAX / 2) ae_fail("vector too large", line, column);
        const int64_t ncap = v->cap < 4 ? 4 : v->cap * 2;
        ae_string *nd = ae_alloc_resize(v->data, (size_t)ncap * sizeof(ae_string), line, column);
        v->data = nd;
        v->cap = ncap;
    }
    if (index < v->len) {
        memmove(&v->data[index + 1], &v->data[index], (size_t)(v->len - index) * sizeof(ae_string));
    }
    v->data[index] = s;
    v->len = v->len + 1;
}
static void ae_strvec_pop(ae_strvec *v, size_t line, size_t column) {
    if (v->len == 0) ae_fail("pop from empty vector", line, column);
    v->len = v->len - 1;
    if (ae_strvec_borrowed(v, &v->data[v->len])) {
        v->data[v->len].ptr = NULL;
        v->data[v->len].len = 0;
    } else {
        ae_str_release(&v->data[v->len]);
    }
}
static int64_t ae_strvec_len(ae_strvec v, size_t line, size_t column) {
    (void)line; (void)column;
    return v.len;
}
static int64_t ae_strvec_index(int64_t index, int64_t len, size_t line, size_t column) {
    if (index < 0 || index >= len) ae_fail("array index out of bounds", line, column);
    return index;
}
// ADR-0250 vector rung: move one string element out of the vector. An
// element inside the vector's own arena cannot leave (the vector still frees
// the arena), so its bytes are copied into a fresh owned buffer; a slot that
// owns its buffer transfers it directly. Either way the source slot is
// cleared, so the vector's release skips it and the destination is the only
// owner.
static ae_string ae_strvec_take(ae_strvec *v, int64_t index, size_t line, size_t column) {
    ae_strvec_index(index, v->len, line, column);
    ae_string value = v->data[index];
    if (ae_strvec_borrowed(v, &v->data[index])) {
        value = ae_str_copy_view(AE_VIEW(value), line, column);
    }
    v->data[index].ptr = NULL;
    v->data[index].len = 0;
    return value;
}
static ae_string *ae_strvec_get(ae_strvec *v, int64_t index, size_t line, size_t column) {
    ae_strvec_index(index, v->len, line, column);
    return &v->data[index];
}
// Borrowed string vectors (&vec[string]) read elements through this accessor.
static const ae_string *ae_strvec_get_const(const ae_strvec *v, int64_t index, size_t line, size_t column) {
    ae_strvec_index(index, v->len, line, column);
    return &v->data[index];
}
// `swap(v, i, j)`: exchange two string headers. Each element keeps its own
// buffer (or its share of the vector's arena), so the swap moves no ownership
// and releases nothing.
static void ae_strvec_swap(ae_strvec *v, int64_t first, int64_t second, size_t line, size_t column) {
    ae_strvec_index(first, v->len, line, column);
    ae_strvec_index(second, v->len, line, column);
    if (first == second) return;
    const ae_string temporary = v->data[first];
    v->data[first] = v->data[second];
    v->data[second] = temporary;
}
// `remove_at(v, i)`: release the element at `i` (an arena element frees
// nothing by design) and close the hole. The removed value is not returned:
// handing it out would alias storage the vector just released.
static void ae_strvec_remove_at(ae_strvec *v, int64_t index, size_t line, size_t column) {
    ae_strvec_index(index, v->len, line, column);
    if (ae_strvec_borrowed(v, &v->data[index])) {
        v->data[index].ptr = NULL;
        v->data[index].len = 0;
    } else {
        ae_str_release(&v->data[index]);
    }
    if (index + 1 < v->len) {
        memmove(&v->data[index], &v->data[index + 1], (size_t)(v->len - index - 1) * sizeof(ae_string));
    }
    v->len = v->len - 1;
}
static void ae_strvec_copy_copy(void *dst, const void *src, size_t line, size_t column) {
    const ae_strvec *from = src;
    ae_strvec *to = dst;
    *to = ae_strvec_new(line, column);
    for (int64_t i = 0; i < from->len; i++) {
        ae_strvec_push(to, ae_str_copy_view(AE_VIEW(from->data[i]), line, column), line, column);
    }
}
static void ae_strvec_release(ae_strvec *v) {
    for (int64_t i = 0; i < v->len; i++) {
        if (ae_strvec_borrowed(v, &v->data[i])) {
            v->data[i].ptr = NULL;
            v->data[i].len = 0;
        } else {
            ae_str_release(&v->data[i]);
        }
    }
    ae_free(v->data);
    ae_free(v->arena);
    v->data = NULL;
    v->arena = NULL;
    v->arena_len = 0;
    v->len = 0;
    v->cap = 0;
}
// Overwriting an element releases the old value first; an element inside the
// vector's own arena is cleared without freeing (ADR-49).
static void ae_strvec_clear_slot(ae_strvec *v, int64_t index, size_t line, size_t column) {
    ae_strvec_index(index, v->len, line, column);
    if (ae_strvec_borrowed(v, &v->data[index])) {
        v->data[index].ptr = NULL;
        v->data[index].len = 0;
    } else {
        ae_str_release(&v->data[index]);
    }
}
static void ae_strvec_forfeit(ae_strvec *v) {
    v->data = NULL;
    v->arena = NULL;
    v->arena_len = 0;
    v->len = 0;
    v->cap = 0;
}
// Next separator position at or after `from`, or -1 when none is left. A
// one-byte separator (the common `" "` and `"\n"` shapes) goes through memchr,
// which is SIMD-optimised in both libc implementations, instead of comparing
// byte by byte (ADR-49).
static int64_t ae_find_sep(const char *base, int64_t from, int64_t len, ae_strview sep) {
    if (from >= len || sep.len > len - from) return -1;
    if (sep.len == 1) {
        const char *hit = memchr(base + from, sep.ptr[0], (size_t)(len - from));
        return hit == NULL ? -1 : (int64_t)(hit - base);
    }
    const char first = sep.ptr[0];
    for (int64_t i = from; i + sep.len <= len; ) {
        const char *hit = memchr(base + i, first, (size_t)(len - sep.len - i + 1));
        if (!hit) return -1;
        i = (int64_t)(hit - base);
        if (memcmp(hit, sep.ptr, (size_t)sep.len) == 0) return i;
        i += 1;
    }
    return -1;
}

// Views only: splitting never takes ownership of its operands, so a borrowed
// `&string` argument works exactly like an owned one.
//
// Two passes (ADR-49): the first counts tokens and the bytes they carry, so the
// pointer array and the byte arena are allocated once at their exact size.
// Each token keeps its terminator, so `ptr` stays usable with C string APIs.
static ae_strvec ae_split(ae_strview s, ae_strview sep, size_t line, size_t column) {
    if (sep.len == 0) ae_fail("empty separator", line, column);
    int64_t count = 1;
    for (int64_t at = ae_find_sep(s.ptr, 0, s.len, sep); at >= 0; at = ae_find_sep(s.ptr, at + sep.len, s.len, sep)) {
        count += 1;
    }
    if (count > INT64_MAX / (int64_t)sizeof(ae_string)) ae_fail("vector too large", line, column);
    // Input bytes minus the separators, plus one terminator per token.
    int64_t bytes = (s.len - (count - 1) * sep.len) + count;
    ae_strvec out;
    out.data = ae_alloc((size_t)count * sizeof(ae_string), line, column);
    out.len = 0;
    out.cap = count;
    out.arena = ae_alloc((size_t)bytes, line, column);
    out.arena_len = bytes;
    char *cursor = out.arena;
    int64_t start = 0;
    for (int64_t at = ae_find_sep(s.ptr, 0, s.len, sep); at >= 0; at = ae_find_sep(s.ptr, at + sep.len, s.len, sep)) {
        int64_t n = at - start;
        if (n > 0) memcpy(cursor, s.ptr + start, (size_t)n);
        cursor[n] = 0;
        out.data[out.len].ptr = cursor;
        out.data[out.len].len = n;
        out.len += 1;
        cursor += n + 1;
        start = at + sep.len;
    }
    int64_t n = s.len - start;
    if (n > 0) memcpy(cursor, s.ptr + start, (size_t)n);
    cursor[n] = 0;
    out.data[out.len].ptr = cursor;
    out.data[out.len].len = n;
    out.len += 1;
    return out;
}

static ae_string ae_join(const ae_strvec *v, ae_strview sep, size_t line, size_t column) {
    if (v->len == 0) {
        char *empty = ae_alloc(1, line, column);
        empty[0] = 0;
        ae_string out = { empty, 0 };
        return out;
    }
    if (sep.len != 0 && v->len - 1 > INT64_MAX / sep.len) ae_fail("string too long", line, column);
    int64_t total = sep.len * (v->len - 1);
    for (int64_t i = 0; i < v->len; i++) {
        if (total > INT64_MAX - v->data[i].len) ae_fail("string too long", line, column);
        total += v->data[i].len;
    }
    char *out = ae_alloc((size_t)total + 1, line, column);
    int64_t at = 0;
    for (int64_t i = 0; i < v->len; i++) {
        if (i > 0) { memcpy(out + at, sep.ptr, (size_t)sep.len); at += sep.len; }
        memcpy(out + at, v->data[i].ptr, (size_t)v->data[i].len);
        at += v->data[i].len;
    }
    out[at] = 0;
    ae_string result = { out, total };
    return result;
}

#define AE_TOKENS_SEP_MAX 16
typedef struct { ae_strview text; char sep[AE_TOKENS_SEP_MAX]; int64_t sep_len; int64_t pos; int64_t done; } ae_tokens;
// Lazy token cursor (ADR-53): the same token stream as `split`, but produced
// one token at a time. It holds a view of the base string and an inline copy of
// the separator, and allocates nothing, so iterating a 2.6 MB file costs no
// per-token memory. The token boundaries match `split` exactly, including the
// trailing empty token after a final separator and the single empty token for
// empty input. The separator is copied into the cursor rather than pointed at:
// the argument is usually a temporary that is released at the end of the
// statement, and the cursor must stay valid for the whole loop. Sixteen bytes
// cover every realistic delimiter, so the cursor owns no memory and a longer
// one is rejected instead of allocated.
static ae_tokens ae_tokens_new(ae_strview text, ae_strview sep, size_t line, size_t column) {
    if (sep.len == 0) ae_fail("empty separator", line, column);
    if (sep.len > AE_TOKENS_SEP_MAX) ae_fail("token separator longer than 16 bytes", line, column);
    ae_tokens cursor;
    cursor.text = text;
    memcpy(cursor.sep, sep.ptr, (size_t)sep.len);
    cursor.sep_len = sep.len;
    cursor.pos = 0;
    cursor.done = 0;
    return cursor;
}
// Rewinds to the first token, so a second loop over the same binding sees the
// same stream instead of an empty one.
static void ae_tokens_reset(ae_tokens *cursor) { cursor->pos = 0; cursor->done = 0; }
// Returns false once the stream is exhausted; `out` points into the base text.
static bool ae_tokens_next(ae_tokens *cursor, ae_strview *out) {
    if (cursor->done) return false;
    int64_t start = cursor->pos;
    int64_t at = -1;
    if (cursor->sep_len == 1) {
        const char *hit = memchr(cursor->text.ptr + start, cursor->sep[0], (size_t)(cursor->text.len - start));
        if (hit) at = (int64_t)(hit - cursor->text.ptr);
    } else {
        const char first = cursor->sep[0];
        for (int64_t i = start; i + cursor->sep_len <= cursor->text.len; ) {
            const char *hit = memchr(cursor->text.ptr + i, first, (size_t)(cursor->text.len - cursor->sep_len - i + 1));
            if (!hit) break;
            i = (int64_t)(hit - cursor->text.ptr);
            if (memcmp(hit, cursor->sep, (size_t)cursor->sep_len) == 0) { at = i; break; }
            i += 1;
        }
    }
    if (at < 0) {
        out->ptr = cursor->text.ptr + start;
        out->len = cursor->text.len - start;
        cursor->pos = cursor->text.len;
        cursor->done = 1;
    } else {
        out->ptr = cursor->text.ptr + start;
        out->len = at - start;
        cursor->pos = at + cursor->sep_len;
    }
    return true;
}

// lines(): split on newlines. A `\r\n` pair is one line break and the `\r`
// is not part of the line, so Windows text yields the same lines as Unix text.
// Trailing newlines do not produce a final empty line, matching common stdlib
// lines(). Two passes with memchr (ADR-49): count lines first, then fill one
// exact-size pointer array and one byte arena.
static ae_strvec ae_lines(ae_strview s, size_t line, size_t column) {
    int64_t newlines = 0;
    const char *p = s.ptr;
    int64_t rem = s.len;
    while (rem > 0) {
        const char *hit = memchr(p, '\n', (size_t)rem);
        if (hit == NULL) break;
        newlines += 1;
        rem -= (int64_t)(hit - p) + 1;
        p = hit + 1;
    }
    int64_t count = newlines + ((s.len > 0 && s.ptr[s.len - 1] != '\n') ? 1 : 0);
    if (count > INT64_MAX / (int64_t)sizeof(ae_string)) ae_fail("vector too large", line, column);
    int64_t bytes = (s.len - newlines) + count;
    ae_strvec out;
    out.data = ae_alloc((size_t)(count > 0 ? count : 1) * sizeof(ae_string), line, column);
    out.len = 0;
    out.cap = count;
    out.arena = ae_alloc((size_t)(bytes > 0 ? bytes : 1), line, column);
    out.arena_len = bytes > 0 ? bytes : 1;
    char *cursor = out.arena;
    p = s.ptr;
    rem = s.len;
    while (rem > 0) {
        const char *hit = memchr(p, '\n', (size_t)rem);
        if (hit == NULL) break;
        int64_t n = (int64_t)(hit - p);
        if (n > 0) memcpy(cursor, p, (size_t)n);
        cursor[n] = 0;
        out.data[out.len].ptr = cursor;
        out.data[out.len].len = (n > 0 && cursor[n - 1] == '\r') ? n - 1 : n;
        out.len += 1;
        cursor += n + 1;
        rem -= n + 1;
        p = hit + 1;
    }
    if (rem > 0) {
        if (rem > 0) memcpy(cursor, p, (size_t)rem);
        cursor[rem] = 0;
        out.data[out.len].ptr = cursor;
        out.data[out.len].len = (rem > 0 && cursor[rem - 1] == '\r') ? rem - 1 : rem;
        out.len += 1;
    }
    return out;
}

// count_lines_with(text, pattern): newline-delimited line count where the
// line contains the pattern. Single pass, zero allocations; line search
// uses memchr for first-byte skipping.
static int ae_line_contains(const char *h, int64_t hl, ae_strview pat) {
    if (pat.len == 0) return 1;
    if (pat.len > hl) return 0;
    const char first = pat.ptr[0];
    int64_t i = 0;
    while (i + pat.len <= hl) {
        const char *hit = memchr(h + i, first, (size_t)(hl - i - pat.len + 1));
        if (!hit) return 0;
        i = (int64_t)(hit - h);
        if (memcmp(h + i, pat.ptr, (size_t)pat.len) == 0) return 1;
        i = i + 1;
    }
    return 0;
}
static int64_t ae_count_lines_with(ae_strview s, ae_strview pat, size_t line, size_t column) {
    if (s.len == 0) return 0;
    int64_t count = 0;
    const char *p = s.ptr;
    int64_t remain = s.len;
    while (remain > 0) {
        const char *nl = memchr(p, 0x0a, (size_t)remain);
        int64_t llen = nl ? (int64_t)(nl - p) : remain;
        if (ae_line_contains(p, llen, pat)) count = count + 1;
        if (!nl) break;
        remain -= llen + 1;
        p += llen + 1;
    }
    return count;
}

// Program arguments bridge: the generated main records argc/argv here.
static int64_t ae_argc_g = 0;
static char **ae_argv_g = NULL;

// Shared bounds check for every vector family (ADR-0235): the element
// index is the same contract whatever the storage shape.
static int64_t ae_vec_index(int64_t index, int64_t len, size_t line, size_t column) {
    if (index < 0 || index >= len) ae_fail("array index out of bounds", line, column);
    return index;
}

// A generic vector stores element bytes and, for owned elements, the drop
// routine that releases one element in place. Copy elements pass NULL: the
// vector then only moves bytes and frees its buffer. The drop routine is what
// makes `pop`, overwrite and scope release run each element's own release
// exactly once (ADR-0235 slice 4).
typedef struct { void *data; int64_t len; int64_t cap; int64_t elem_size; void (*drop)(void *); } ae_gvec; // ADR-0235
static ae_gvec ae_gvec_new(int64_t elem_size, void (*drop)(void *), size_t line, size_t column) {
    ae_gvec v;
    v.len = 0;
    v.cap = 4;
    v.elem_size = elem_size > 0 ? elem_size : 1;
    v.drop = drop;
    if ((size_t)v.cap > SIZE_MAX / (size_t)v.elem_size) ae_fail("vector too large", line, column);
    v.data = ae_alloc((size_t)v.cap * (size_t)v.elem_size, line, column);
    return v;
}
static void ae_gvec_push(ae_gvec *v, const void *elem, size_t line, size_t column) {
    if (v->len == v->cap) {
        if (v->cap > INT64_MAX / 2) ae_fail("vector too large", line, column);
        // A zero-capacity header (seeded by a fresh helper) must start at a
        // real block: cap*2 would stay 0 and realloc(NULL, 0) hands back a
        // minimal/1-byte block that the element memcpy overruns (ASan's
        // heap-buffer-overflow; masked on Windows by allocator slack).
        int64_t ncap = v->cap == 0 ? 4 : v->cap * 2;
        if ((size_t)ncap > SIZE_MAX / (size_t)v->elem_size) ae_fail("vector too large", line, column);
        void *nd = ae_alloc_resize(v->data, (size_t)ncap * (size_t)v->elem_size, line, column);
        v->data = nd;
        v->cap = ncap;
    }
    memcpy((char *)v->data + (size_t)v->len * (size_t)v->elem_size, elem, (size_t)v->elem_size);
    v->len = v->len + 1;
}
static void ae_gvec_pop(ae_gvec *v, size_t line, size_t column) {
    if (v->len == 0) ae_fail("pop from empty vector", line, column);
    v->len = v->len - 1;
    if (v->drop) v->drop((char *)v->data + (size_t)v->len * (size_t)v->elem_size);
}
static int64_t ae_gvec_len(ae_gvec v, size_t line, size_t column) {
    (void)line; (void)column;
    return v.len;
}
static const void *ae_gvec_at(const ae_gvec *v, int64_t index, size_t line, size_t column) {
    ae_vec_index(index, v->len, line, column);
    return (const char *)v->data + (size_t)index * (size_t)v->elem_size;
}
// ADR-0250 vector rung: copy one owned element into `out` and zero its slot.
// The header moves as bytes (a nested vector/map/struct travels with its
// pointers); the vector's release skips the zeroed slot and the destination
// owns the value. The size check keeps the element layout and the caller's
// destination in agreement.
static void ae_gvec_take_elem(ae_gvec *v, int64_t index, void *out, size_t size, size_t line, size_t column) {
    const void *slot = ae_gvec_at(v, index, line, column);
    if (size != (size_t)v->elem_size) ae_fail("internal: vector element size mismatch", line, column);
    memcpy(out, slot, (size_t)v->elem_size);
    memset((void *)slot, 0, (size_t)v->elem_size);
}
static void ae_gvec_set(ae_gvec *v, int64_t index, const void *elem, size_t line, size_t column) {
    ae_vec_index(index, v->len, line, column);
    void *slot = (char *)v->data + (size_t)index * (size_t)v->elem_size;
    if (v->drop) v->drop(slot);
    memcpy(slot, elem, (size_t)v->elem_size);
}
// `swap(v, i, j)` for the generic family: the element bytes trade places, so
// the operation works for every element kind (a struct's owned fields travel
// with their element; both slots stay valid, nothing is released).
static void ae_gvec_swap(ae_gvec *v, int64_t first, int64_t second, size_t line, size_t column) {
    ae_vec_index(first, v->len, line, column);
    ae_vec_index(second, v->len, line, column);
    if (first == second) return;
    char *a = (char *)v->data + (size_t)first * (size_t)v->elem_size;
    char *b = (char *)v->data + (size_t)second * (size_t)v->elem_size;
    for (size_t at = 0; at < (size_t)v->elem_size; at++) {
        const char temporary = a[at];
        a[at] = b[at];
        b[at] = temporary;
    }
}
// `insert(v, i, x)` for the generic family: element bytes open a slot at
// `i` (0..=len) and the new element's bytes move in. Capacity grows by the
// same floor-at-four rule as push.
static void ae_gvec_insert(ae_gvec *v, int64_t index, const void *elem, size_t line, size_t column) {
    if (index < 0 || index > v->len) ae_fail("vector insert index out of bounds", line, column);
    if (v->len == v->cap) {
        if (v->cap > INT64_MAX / 2) ae_fail("vector too large", line, column);
        const int64_t ncap = v->cap == 0 ? 4 : v->cap * 2;
        if ((size_t)ncap > SIZE_MAX / (size_t)v->elem_size) ae_fail("vector too large", line, column);
        void *nd = ae_alloc_resize(v->data, (size_t)ncap * (size_t)v->elem_size, line, column);
        v->data = nd;
        v->cap = ncap;
    }
    char *base = (char *)v->data;
    if (index < v->len) {
        memmove(base + (size_t)(index + 1) * (size_t)v->elem_size,
                base + (size_t)index * (size_t)v->elem_size,
                (size_t)(v->len - index) * (size_t)v->elem_size);
    }
    memcpy(base + (size_t)index * (size_t)v->elem_size, elem, (size_t)v->elem_size);
    v->len = v->len + 1;
}
// `remove_at(v, i)`: release the element's own state once (the drop hook),
// then shift the tail left. The duplicated tail bytes beyond the new length
// are never released.
static void ae_gvec_remove_at(ae_gvec *v, int64_t index, size_t line, size_t column) {
    ae_vec_index(index, v->len, line, column);
    char *base = (char *)v->data;
    if (v->drop) v->drop(base + (size_t)index * (size_t)v->elem_size);
    if (index + 1 < v->len) {
        memmove(base + (size_t)index * (size_t)v->elem_size,
                base + (size_t)(index + 1) * (size_t)v->elem_size,
                (size_t)(v->len - index - 1) * (size_t)v->elem_size);
    }
    v->len = v->len - 1;
}
static void ae_gvec_release(ae_gvec *v) {
    if (v->drop) {
        for (int64_t i = 0; i < v->len; i++) {
            v->drop((char *)v->data + (size_t)i * (size_t)v->elem_size);
        }
    }
    ae_free(v->data);
    v->data = NULL;
    v->len = 0;
    v->cap = 0;
    v->elem_size = 0;
    v->drop = NULL;
}
static void ae_gvec_forfeit(ae_gvec *v) {
    v->data = NULL;
    v->len = 0;
    v->cap = 0;
    v->elem_size = 0;
    v->drop = NULL;
}

// ADR-0236: a read-only slice over contiguous elements owned elsewhere. The
// fat pointer carries the visible length and the element size, so one struct
// serves every element kind; accessors bounds-check like the vector index.
typedef struct { const void *data; int64_t len; int64_t elem_size; } ae_slice;
static int64_t ae_slice_len(ae_slice s, size_t line, size_t column) {
    (void)line; (void)column;
    return s.len;
}
static const void *ae_slice_at(ae_slice s, int64_t index, size_t line, size_t column) {
    ae_vec_index(index, s.len, line, column);
    return (const char *)s.data + (size_t)index * (size_t)s.elem_size;
}
// ADR-0236 rung 4: the mutable accessor. The caller granted an exclusive
// borrow, so the const on `data` only marks the read-only slice type; the
// write is sound for the call's duration.
static void *ae_slice_mut_at(ae_slice s, int64_t index, size_t line, size_t column) {
    ae_vec_index(index, s.len, line, column);
    return (char *)s.data + (size_t)index * (size_t)s.elem_size;
}
// ADR-0236 rung 3: `&v[start..end]`. The window keeps the owner's element
// size and starts at the offset, so index/length/iteration need no change.
static ae_slice ae_slice_sub(ae_slice s, int64_t start, int64_t end, size_t line, size_t column) {
    if (start < 0 || end < start || end > s.len) ae_fail("slice range out of bounds", line, column);
    // A full window is the slice itself. Returning it unchanged also keeps an
    // empty slice's NULL data out of pointer arithmetic (ADR-0236).
    if (start == 0 && end == s.len) return s;
    ae_slice r = { (const char *)s.data + (size_t)start * (size_t)s.elem_size, end - start, s.elem_size };
    return r;
}

// In-place orderings for i64 vectors. qsort's comparator is an indirect call
// per comparison, which dominates a large sort; this quicksort (median of
// three, insertion sort below sixteen elements, the larger partition looped)
// keeps every comparison inline. Recursion is on the smaller partition only,
// so the depth is bounded by log2(len). Equal keys are interchangeable, which
// is all the language promises for `sort`.
static void ae_sort_i64_between(int64_t *a, int64_t lo, int64_t hi) {
    while (hi - lo > 15) {
        const int64_t mid = lo + (hi - lo) / 2;
        if (a[mid] < a[lo]) { const int64_t t = a[mid]; a[mid] = a[lo]; a[lo] = t; }
        if (a[hi] < a[lo]) { const int64_t t = a[hi]; a[hi] = a[lo]; a[lo] = t; }
        if (a[hi] < a[mid]) { const int64_t t = a[hi]; a[hi] = a[mid]; a[mid] = t; }
        const int64_t pivot = a[mid];
        int64_t i = lo;
        int64_t j = hi;
        while (i <= j) {
            while (a[i] < pivot) i++;
            while (a[j] > pivot) j--;
            if (i <= j) {
                const int64_t t = a[i];
                a[i] = a[j];
                a[j] = t;
                i++;
                j--;
            }
        }
        if (j - lo < hi - i) {
            ae_sort_i64_between(a, lo, j);
            lo = i;
        } else {
            ae_sort_i64_between(a, i, hi);
            hi = j;
        }
    }
    for (int64_t i = lo + 1; i <= hi; i++) {
        const int64_t value = a[i];
        int64_t j = i - 1;
        while (j >= lo && a[j] > value) {
            a[j + 1] = a[j];
            j--;
        }
        a[j + 1] = value;
    }
}
static void ae_gvec_sort_i64(ae_gvec *v) {
    if (v->len > 1) ae_sort_i64_between(v->data, 0, v->len - 1);
}
// The f64 total order: NaN sorts after every number (two NaNs compare equal)
// and -0.0 sorts before +0.0. qsort's indirect comparator is acceptable here;
// f64 sorts are not the histogram hot path of i64 sorts.
static int ae_cmp_f64_total(const void *a, const void *b) {
    const double x = *(const double *)a;
    const double y = *(const double *)b;
    const int x_nan = x != x;
    const int y_nan = y != y;
    if (x_nan || y_nan) {
        if (x_nan && y_nan) return 0;
        return x_nan ? 1 : -1;
    }
    if (x < y) return -1;
    if (x > y) return 1;
    if (x == 0.0 && y == 0.0) {
        const int x_neg = 1.0 / x < 0.0;
        const int y_neg = 1.0 / y < 0.0;
        return x_neg == y_neg ? 0 : (x_neg ? -1 : 1);
    }
    return 0;
}
static void ae_gvec_sort_f64(ae_gvec *v) {
    if (v->len > 1) qsort(v->data, (size_t)v->len, (size_t)v->elem_size, ae_cmp_f64_total);
}
static void ae_gvec_reverse_i64(ae_gvec *v) {
    int64_t *data = v->data;
    for (int64_t i = 0, j = v->len - 1; i < j; i = i + 1, j = j - 1) {
        const int64_t swap = data[i];
        data[i] = data[j];
        data[j] = swap;
    }
}

// File I/O. Paths are UTF-8; on Windows they are widened for _wfopen so
// non-ASCII paths behave like the rest of the platform layer.
#ifdef _WIN32
// The full windows.h pulls in winsock, RPC, GDI and shell declarations that
// this runtime never uses. Measured on WinLibs GCC 16.2: parsing the plain
// header costs ~690 ms, with this define ~520 ms. The runtime pruner drops
// this include entirely when no retained function needs a Win32 declaration,
// so pure-computation programs do not pay for it at build time.
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
// UTF-8 to UTF-16 for the wide-character Win32 APIs; callers free the result.
static wchar_t *ae_widen(const char *text) { /* win32-header */
    const int len = MultiByteToWideChar(CP_UTF8, 0, text, -1, NULL, 0);
    if (len <= 0) return NULL;
    wchar_t *wide = ae_alloc_try((size_t)len * sizeof(wchar_t));
    if (!wide) return NULL;
    MultiByteToWideChar(CP_UTF8, 0, text, -1, wide, len);
    return wide;
}
// UTF-16 to a fresh UTF-8 buffer of `len` units; returns NULL on failure.
static char *ae_narrow(const wchar_t *text, int len) { /* win32-header */
    if (len <= 0) return NULL;
    const int size = WideCharToMultiByte(CP_UTF8, 0, text, len, NULL, 0, NULL, NULL);
    if (size <= 0) return NULL;
    char *narrow = ae_alloc_try((size_t)size + 1);
    if (!narrow) return NULL;
    WideCharToMultiByte(CP_UTF8, 0, text, len, narrow, size, NULL, NULL);
    narrow[size] = 0;
    return narrow;
}
static FILE *ae_fopen(const char *path, const char *mode) { /* win32-header */
    wchar_t *wpath = ae_widen(path);
    wchar_t *wmode = ae_widen(mode);
    if (!wpath || !wmode) { ae_free(wpath); ae_free(wmode); return NULL; }
    FILE *f = _wfopen(wpath, wmode);
    ae_free(wpath);
    ae_free(wmode);
    return f;
}
#else
static FILE *ae_fopen(const char *path, const char *mode) { return fopen(path, mode); }
#endif

#ifdef _WIN32
// Windows hands `main` the command line in the ANSI code page, so a path typed
// on a Chinese system arrives as GBK bytes while every file API expects UTF-8 --
// the program could not open its own arguments (ADR-54). Convert each argument
// through UTF-16 once, here, so `args()` matches the rest of the language.
// This keeps <windows.h> in programs that read their arguments; programs that
// do not still prune it (ADR-39).
static char *ae_utf8_from_acp(const char *text) { /* win32-header */
    const int wide_len = MultiByteToWideChar(CP_ACP, 0, text, -1, NULL, 0);
    if (wide_len <= 0) return NULL;
    wchar_t *wide = ae_alloc_try((size_t)wide_len * sizeof(wchar_t));
    if (!wide) return NULL;
    char *utf8 = NULL;
    if (MultiByteToWideChar(CP_ACP, 0, text, -1, wide, wide_len) > 0) {
        const int size = WideCharToMultiByte(CP_UTF8, 0, wide, wide_len - 1, NULL, 0, NULL, NULL);
        if (size > 0) {
            utf8 = ae_alloc_try((size_t)size + 1);
            if (utf8) {
                WideCharToMultiByte(CP_UTF8, 0, wide, wide_len - 1, utf8, size, NULL, NULL);
                utf8[size] = 0;
            }
        }
    }
    ae_free(wide);
    return utf8;
}
#endif
// The CRT hands `main` the command line decoded into the ANSI code page, so on
// a machine whose code page cannot represent the text (437 on a CI runner,
// say) a path typed as UTF-16 arrives with '?' placeholders and every later
// widen() sees the corruption. The command line itself is always UTF-16, so
// the arguments are re-derived from it once, in UTF-8, and the process uses
// those instead — the intent of ADR-54 without the ACP round trip. The
// replacement entries live for the program's whole run, like argv itself.
// Command-line arguments are converted only when the program actually reads
// them, by the string-vector accessor further below, so a program that never
// allocates carries none of the conversion's allocator (M3.1.01). The
// generated main still calls this and stores argc/argv in the globals below.
// Comments here deliberately avoid naming runtime symbols: the pruner walks
// identifiers in unit bodies, comments included, and this function is kept
// for every program.
static void ae_args_init(int argc, char **argv) {
    (void)argc;
    (void)argv;
}
// The converted argv is cached for the process lifetime, but exit returns the
// blocks it owns so a leak check reports only the allocator's retained state.
static char **ae_args_cached = NULL;
static char *ae_args_text = NULL;
static void ae_args_release_cache(void) {
    ae_free(ae_args_text);
    ae_free(ae_args_cached);
    ae_args_text = NULL;
    ae_args_cached = NULL;
}
static ae_strvec ae_args(size_t line, size_t column) { /* win32-declared */
    ae_strvec out = ae_strvec_new(line, column);
#ifdef _WIN32
    // Each declaration matches <windows.h> exactly, so a program that keeps
    // the header for something else (a file API) still compiles. The
    // `dllimport` storage matches the header's declaration too; without it
    // MinGW warns that the earlier dllimport is ignored, and that warning
    // lands on a program's stderr whenever the runtime is built with -W.
    extern __declspec(dllimport) wchar_t *GetCommandLineW(void);
    extern __declspec(dllimport) wchar_t **CommandLineToArgvW(const wchar_t *text, int *count);
    extern __declspec(dllimport) void *LocalFree(void *mem);
    extern __declspec(dllimport) int lstrlenW(const wchar_t *text);
    // CP_UTF8 is 65001; the literal avoids pulling <windows.h> for the macro.
    extern __declspec(dllimport) int WideCharToMultiByte(unsigned page, unsigned long flags, const wchar_t *wide, int units, char *narrow, int bytes, const char *default_char, int *used_default);
    // The UTF-16 command line is converted here, on first read: a program
    // that never reads arguments allocates nothing for them (M3.1.01).
    // Until this runs, ae_argv_g holds the narrow argv main received,
    // which stays the fallback when conversion is impossible.
    static int converted = 0;
    if (!converted) {
        converted = 1;
        int count = 0;
        wchar_t **tokens = CommandLineToArgvW(GetCommandLineW(), &count);
        if (tokens && count == (int)ae_argc_g) {
            // One block holds every converted string, so the cache is two
            // allocations that exit can return (nulls stay the fallback).
            size_t total = 0;
            for (int i = 0; i < count; i++) {
                const int units = lstrlenW(tokens[i]);
                const int bytes = WideCharToMultiByte(65001, 0, tokens[i], units, NULL, 0, NULL, NULL);
                total += (size_t)(bytes > 0 ? bytes : 0) + 1;
            }
            char **utf8 = ae_alloc((size_t)count * sizeof(char *), line, column);
            char *text_block = ae_alloc(total, line, column);
            char *cursor = text_block;
            for (int i = 0; i < count; i++) {
                const int units = lstrlenW(tokens[i]);
                const int bytes = WideCharToMultiByte(65001, 0, tokens[i], units, NULL, 0, NULL, NULL);
                if (bytes <= 0) { utf8[i] = ae_argv_g[i]; continue; }
                WideCharToMultiByte(65001, 0, tokens[i], units, cursor, bytes, NULL, NULL);
                cursor[bytes] = 0;
                utf8[i] = cursor;
                cursor += (size_t)bytes + 1;
            }
            ae_argv_g = utf8;
            ae_args_cached = utf8;
            ae_args_text = text_block;
            atexit(ae_args_release_cache);
        }
        if (tokens) LocalFree(tokens);
    }
#endif
    // argv is UTF-8 on every platform by the time this runs: POSIX main
    // receives UTF-8 directly and the Windows branch above converts the
    // UTF-16 command line once, on first read.
    for (int64_t i = 0; i < ae_argc_g; i++) {
        ae_strvec_push(&out, ae_str_from(ae_argv_g[i], line, column), line, column);
    }
    return out;
}

static ae_string ae_read_file(const char *path, size_t line, size_t column) {
    FILE *f = ae_fopen(path, "rb");
    if (!f) ae_fail("cannot read file", line, column);
    if (fseek(f, 0, SEEK_END) != 0) { fclose(f); ae_fail("cannot read file", line, column); }
    long size = ftell(f);
    if (size < 0) { fclose(f); ae_fail("cannot read file", line, column); }
    rewind(f);
    size_t wanted = (size_t)size + 1;
    char *buffer = ae_alloc(wanted, line, column);
    size_t read = fread(buffer, 1, (size_t)size, f);
    fclose(f);
    if (read != (size_t)size) { ae_free(buffer); ae_fail("cannot read file", line, column); }
    buffer[size] = 0;    ae_string out = { buffer, (int64_t)size };
    return out;
}
// Bounded binary reads: seek to `offset`, read up to `limit` bytes. The
// `_into` form reports failures through its return value (NULL on success)
// so the try-form can build an Ok/Err enum instead of terminating; the
// caller releases a partially-read vector when the return is not NULL.
static const char *ae_read_file_bytes_into(const char *path, int64_t offset, int64_t limit, ae_gvec *result) {
    *result = (ae_gvec){ NULL, 0, 0, 0, NULL };
    if (offset < 0) return "negative file read offset";
    if (limit < 0) return "negative file read limit";
    FILE *f = ae_fopen(path, "rb");
    if (!f) return "cannot open file";
#ifdef _WIN32
    const bool seek_failed = _fseeki64(f, offset, SEEK_SET) != 0;
#else
    const bool seek_failed = offset > LONG_MAX || fseek(f, (long)offset, SEEK_SET) != 0;
#endif
    if (seek_failed) {
        fclose(f);
        return "cannot seek file";
    }
    ae_gvec out = { NULL, 0, 0, sizeof(int64_t), NULL };
    const char *failure = NULL;
    int64_t remaining = limit;
    unsigned char buffer[4096];
    while (remaining > 0) {
        size_t want = sizeof(buffer);
        if ((int64_t)want > remaining) want = (size_t)remaining;
        size_t read = fread(buffer, 1, want, f);
        for (size_t i = 0; i < read; i++) {
            int64_t byte = buffer[i];
            ae_gvec_push(&out, &byte, 0, 0);
        }
        remaining -= (int64_t)read;
        if (read < want) { break; }
    }
    if (ferror(f)) failure = "cannot read file";
    fclose(f);
    if (failure) { ae_gvec_release(&out); return failure; }
    if (!out.data) {
        // Match the capacity of an ordinary empty vector so it stays pushable.
        out.cap = 4;
        out.data = ae_alloc_try((size_t)out.cap * sizeof(*out.data));
        if (!out.data) return "out of memory";
    }
    *result = out;
    return NULL;
}
static ae_gvec ae_read_file_bytes(const char *path, int64_t offset, int64_t limit, size_t line, size_t column) {
    ae_gvec out;
    const char *failure = ae_read_file_bytes_into(path, offset, limit, &out);
    if (failure) ae_fail(failure, line, column);
    return out;
}
static int64_t ae_write_file(ae_string path, ae_strview content, size_t line, size_t column) {
    FILE *f = ae_fopen(path.ptr, "wb");
    if (!f) ae_fail("cannot write file", line, column);
    size_t written = fwrite(content.ptr, 1, (size_t)content.len, f);
    if (fclose(f) != 0 || written != (size_t)content.len) ae_fail("cannot write file", line, column);
    return (int64_t)written;
}
static ae_gvec ae_bytes(ae_strview s, size_t line, size_t column) {
    if (s.len > INT64_MAX / (int64_t)sizeof(int64_t)) ae_fail("vector too large", line, column);
    ae_gvec v;
    v.len = s.len;
    v.cap = s.len > 4 ? s.len : 4;
    v.elem_size = (int64_t)sizeof(int64_t);
    v.drop = NULL;
    v.data = ae_alloc((size_t)v.cap * sizeof(int64_t), line, column);
    for (int64_t i = 0; i < s.len; i++) {
        ((int64_t *)v.data)[i] = (int64_t)(unsigned char)s.ptr[i];
    }
    return v;
}

// ---- Hash map: string keys -> i64 values ------------------------------------
// Open addressing with linear probing. A slot holds the key and the value; the
// empty (0), full (1) or deleted (2) byte lives in a parallel array (ADR-57), so
// slots stay 24 bytes and a probe usually settles on packed state bytes without
// touching one. A deleted slot keeps probing alive until the next rehash, so
// removing a key never breaks a chain.
typedef struct { ae_string key; int64_t value; } ae_map_slot;
typedef struct { ae_map_slot *slots; unsigned char *states; int64_t cap; int64_t len; int64_t used; } ae_map;

#define AE_MAP_EMPTY 0
#define AE_MAP_FULL 1
#define AE_MAP_DELETED 2

static ae_map ae_map_new(size_t line, size_t column) {
    (void)line; (void)column;
    ae_map m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
// FNV-1a: fixed and platform independent, so iteration order is reproducible.
static uint64_t ae_map_hash(ae_strview key) {
    uint64_t hash = UINT64_C(1469598103934665603);
    for (int64_t i = 0; i < key.len; i++) {
        hash ^= (uint64_t)(unsigned char)key.ptr[i];
        hash *= UINT64_C(1099511628211);
    }
    return hash;
}
static int64_t ae_map_slot_of(ae_strview key, int64_t cap) {
    return (int64_t)(ae_map_hash(key) & (uint64_t)(cap - 1));
}
// Index of the matching full slot, or -1. Stops only at an empty slot.
static int64_t ae_map_find(const ae_map *m, ae_strview key) {
    if (m->cap == 0) return -1;
    int64_t at = ae_map_slot_of(key, m->cap);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == AE_MAP_FULL && ae_str_eq(AE_VIEW(m->slots[at].key), key)) return at;
        at = (at + 1) & (m->cap - 1);
    }
    return -1;
}
static void ae_map_grow(ae_map *m, size_t line, size_t column) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    // Rehash into a table twice as large once live entries fill half of it,
    // which also drops every tombstone. Half rather than three quarters: linear
    // probing walks one slot at a time, so the average probe count is what the
    // load factor really buys (ADR-56: measured 1.17x on the map workload for
    // one extra table, against 1.03x at five eighths).
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_fail("map too large", line, column);
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    // Both arrays are allocated and cleared by hand rather than with a
    // calloc-style interface: every state byte must start EMPTY, and keeping one
    // allocation primitive makes the allocator interface a single
    // implementation instead of two.
    ae_map_slot *slots = ae_alloc((size_t)cap * sizeof(ae_map_slot), line, column);
    unsigned char *states = ae_alloc((size_t)cap, line, column);
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        int64_t at = ae_map_slot_of(AE_VIEW(m->slots[i].key), cap);
        while (states[at] == AE_MAP_FULL) at = (at + 1) & (cap - 1);
        slots[at] = m->slots[i];
        states[at] = AE_MAP_FULL;
    }
    ae_free(m->slots);
    ae_free(m->states);
    m->slots = slots;
    m->states = states;
    m->cap = cap;
    m->used = m->len;
}
// Inserts or overwrites. The key is copied; the caller keeps its own string.
static void ae_map_put(ae_map *m, ae_strview key, int64_t value, size_t line, size_t column) {
    ae_map_grow(m, line, column);
    int64_t at = ae_map_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (ae_str_eq(AE_VIEW(m->slots[at].key), key)) {
            m->slots[at].value = value;
            return;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used = m->used + 1;
    m->slots[at].key = ae_str_from_len(key.ptr, key.len, line, column);
    m->slots[at].value = value;
    m->states[at] = AE_MAP_FULL;
    m->len = m->len + 1;
}
// `map_inc(m, key, delta)`: the canonical counting operation. One hash
// locates the slot, the delta is added in place, and the new value comes
// back; a missing key starts from zero, which is what every histogram wants
// (Go's `m[k] += d`, Rust's `entry(k).or_insert(0) += d`). Unlike
// ae_map_get there is no error value: absence is part of the semantics.
// An existing key is never copied; only a first sighting allocates.
static int64_t ae_map_inc(ae_map *m, ae_strview key, int64_t delta, size_t line, size_t column) {
    ae_map_grow(m, line, column);
    int64_t at = ae_map_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (ae_str_eq(AE_VIEW(m->slots[at].key), key)) {
            m->slots[at].value = m->slots[at].value + delta;
            return m->slots[at].value;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used = m->used + 1;
    m->slots[at].key = ae_str_from_len(key.ptr, key.len, line, column);
    m->slots[at].value = delta;
    m->states[at] = AE_MAP_FULL;
    m->len = m->len + 1;
    return delta;
}
static bool ae_map_lookup(const ae_map *m, ae_strview key, int64_t *out) {
    const int64_t at = ae_map_find(m, key);
    if (at < 0) return false;
    if (out) *out = m->slots[at].value;
    return true;
}
static bool ae_map_has(const ae_map *m, ae_strview key, size_t line, size_t column) {
    (void)line; (void)column;
    return ae_map_find(m, key) >= 0;
}
static bool ae_map_remove(ae_map *m, ae_strview key, size_t line, size_t column) {
    (void)line; (void)column;
    const int64_t at = ae_map_find(m, key);
    if (at < 0) return false;
    ae_str_release(&m->slots[at].key);
    m->slots[at].value = 0;
    m->states[at] = AE_MAP_DELETED;
    m->len = m->len - 1;
    return true;
}
static int64_t ae_map_len(const ae_map *m, size_t line, size_t column) {
    (void)line; (void)column;
    return m->len;
}
static void ae_map_release(ae_map *m) {
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] == AE_MAP_FULL) ae_str_release(&m->slots[i].key);
    }
    ae_free(m->slots);
    ae_free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static void ae_map_forfeit(ae_map *m) {
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static void ae_map_copy_copy(void *dst, const void *src, size_t line, size_t column) {
    const ae_map *from = src;
    ae_map *to = dst;
    *to = ae_map_new(line, column);
    for (int64_t i = 0; i < from->cap; i++) {
        if (from->states[i] != AE_MAP_FULL) continue;
        ae_map_put(to, AE_VIEW(from->slots[i].key), from->slots[i].value, line, column);
    }
}

// ---- Hash map: i64 keys -> i64 values ---------------------------------------
// The same open-addressing table as the string-keyed map, keyed by an int64.
// keys() sorts numerically, matching the interpreter.
typedef struct { int64_t key; int64_t value; } ae_imap_slot;
typedef struct { ae_imap_slot *slots; unsigned char *states; int64_t cap; int64_t len; int64_t used; } ae_imap;

static ae_imap ae_imap_new(size_t line, size_t column) {
    (void)line; (void)column;
    ae_imap m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
static uint64_t ae_imap_hash(int64_t key) {
    uint64_t x = (uint64_t)key;
    x ^= x >> 33;
    x *= UINT64_C(0xff51afd7ed558ccd);
    x ^= x >> 33;
    x *= UINT64_C(0xc4ceb9fe1a85ec53);
    x ^= x >> 33;
    return x;
}
static int64_t ae_imap_slot_of(int64_t key, int64_t cap) {
    return (int64_t)(ae_imap_hash(key) & (uint64_t)(cap - 1));
}
static int64_t ae_imap_find(const ae_imap *m, int64_t key) {
    if (m->cap == 0) return -1;
    int64_t at = ae_imap_slot_of(key, m->cap);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == AE_MAP_FULL && m->slots[at].key == key) return at;
        at = (at + 1) & (m->cap - 1);
    }
    return -1;
}
static void ae_imap_grow(ae_imap *m, size_t line, size_t column) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_fail("map too large", line, column);
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    ae_imap_slot *slots = ae_alloc((size_t)cap * sizeof(ae_imap_slot), line, column);
    unsigned char *states = ae_alloc((size_t)cap, line, column);
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        int64_t at = ae_imap_slot_of(m->slots[i].key, cap);
        while (states[at] == AE_MAP_FULL) at = (at + 1) & (cap - 1);
        slots[at] = m->slots[i];
        states[at] = AE_MAP_FULL;
    }
    ae_free(m->slots);
    ae_free(m->states);
    m->slots = slots;
    m->states = states;
    m->cap = cap;
    m->used = m->len;
}
static void ae_imap_put(ae_imap *m, int64_t key, int64_t value, size_t line, size_t column) {
    ae_imap_grow(m, line, column);
    int64_t at = ae_imap_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (m->slots[at].key == key) {
            m->slots[at].value = value;
            return;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used = m->used + 1;
    m->slots[at].key = key;
    m->slots[at].value = value;
    m->states[at] = AE_MAP_FULL;
    m->len = m->len + 1;
}
static int64_t ae_imap_inc(ae_imap *m, int64_t key, int64_t delta, size_t line, size_t column) {
    ae_imap_grow(m, line, column);
    int64_t at = ae_imap_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (m->slots[at].key == key) {
            m->slots[at].value = m->slots[at].value + delta;
            return m->slots[at].value;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used = m->used + 1;
    m->slots[at].key = key;
    m->slots[at].value = delta;
    m->states[at] = AE_MAP_FULL;
    m->len = m->len + 1;
    return delta;
}
static bool ae_imap_lookup(const ae_imap *m, int64_t key, int64_t *out) {
    const int64_t at = ae_imap_find(m, key);
    if (at < 0) return false;
    if (out) *out = m->slots[at].value;
    return true;
}
static bool ae_imap_has(const ae_imap *m, int64_t key, size_t line, size_t column) {
    (void)line; (void)column;
    return ae_imap_find(m, key) >= 0;
}
static bool ae_imap_remove(ae_imap *m, int64_t key, size_t line, size_t column) {
    (void)line; (void)column;
    const int64_t at = ae_imap_find(m, key);
    if (at < 0) return false;
    m->slots[at].value = 0;
    m->states[at] = AE_MAP_DELETED;
    m->len = m->len - 1;
    return true;
}
static int64_t ae_imap_len(const ae_imap *m, size_t line, size_t column) {
    (void)line; (void)column;
    return m->len;
}
static int ae_imap_cmp_key(const void *a, const void *b) {
    const int64_t x = *(const int64_t *)a;
    const int64_t y = *(const int64_t *)b;
    return (x > y) - (x < y);
}
static ae_gvec ae_imap_keys(const ae_imap *m, size_t line, size_t column) {
    ae_gvec out = ae_gvec_new((int64_t)sizeof(int64_t), NULL, line, column);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        ae_gvec_push(&out, &m->slots[i].key, line, column);
    }
    if (out.len > 1) qsort(out.data, (size_t)out.len, sizeof(int64_t), ae_imap_cmp_key);
    return out;
}
static void ae_imap_release(ae_imap *m) {
    ae_free(m->slots);
    ae_free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static void ae_imap_forfeit(ae_imap *m) {
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static void ae_imap_copy_copy(void *dst, const void *src, size_t line, size_t column) {
    const ae_imap *from = src;
    ae_imap *to = dst;
    *to = ae_imap_new(line, column);
    for (int64_t i = 0; i < from->cap; i++) {
        if (from->states[i] != AE_MAP_FULL) continue;
        ae_imap_put(to, from->slots[i].key, from->slots[i].value, line, column);
    }
}

// ---- Hash map: i64 keys -> f64 values ---------------------------------------
// The i64-key table with IEEE-754 doubles stored as their 64-bit image in the
// shared int64 slot; the get/values wrappers convert back on the way out.
typedef ae_imap ae_imapf;
static ae_imapf ae_imapf_new(size_t line, size_t column) { return ae_imap_new(line, column); }
static void ae_imapf_put(ae_imapf *m, int64_t key, double value, size_t line, size_t column) {
    int64_t bits;
    memcpy(&bits, &value, sizeof bits);
    ae_imap_put(m, key, bits, line, column);
}
static double ae_imapf_inc_f64(ae_imapf *m, int64_t key, double delta, size_t line, size_t column) {
    int64_t bits = 0;
    double current = 0.0;
    if (ae_imap_lookup(m, key, &bits)) memcpy(&current, &bits, sizeof current);
    current += delta;
    memcpy(&bits, &current, sizeof bits);
    ae_imap_put(m, key, bits, line, column);
    return current;
}
static ae_gvec ae_imapf_values_f64(const ae_imapf *m, size_t line, size_t column) {
    ae_gvec out = ae_gvec_new((int64_t)sizeof(double), NULL, line, column);
    ae_gvec keys = ae_imap_keys(m, line, column);
    for (int64_t i = 0; i < keys.len; i++) {
        int64_t bits = 0;
        double value = 0.0;
        const int64_t key = *(const int64_t *)ae_gvec_at(&keys, i, line, column);
        if (ae_imap_lookup(m, key, &bits)) memcpy(&value, &bits, sizeof value);
        ae_gvec_push(&out, &value, line, column);
    }
    ae_gvec_release(&keys);
    return out;
}
static ae_gvec ae_imapf_keys(const ae_imapf *m, size_t line, size_t column) { return ae_imap_keys(m, line, column); }
static bool ae_imapf_has(const ae_imapf *m, int64_t key, size_t line, size_t column) { return ae_imap_has(m, key, line, column); }
static bool ae_imapf_remove(ae_imapf *m, int64_t key, size_t line, size_t column) { return ae_imap_remove(m, key, line, column); }
static int64_t ae_imapf_len(const ae_imapf *m, size_t line, size_t column) { return ae_imap_len(m, line, column); }
static ae_gvec ae_imapf_values(const ae_imapf *m, size_t line, size_t column) { return ae_imapf_values_f64(m, line, column); }
static void ae_imapf_release(ae_imapf *m) { ae_imap_release(m); }
static void ae_imapf_forfeit(ae_imapf *m) { ae_imap_forfeit(m); }
static void ae_imapf_copy_copy(void *dst, const void *src, size_t line, size_t column) {
    ae_imap_copy_copy(dst, src, line, column);
}

// unit: ae_thread_entry_fn
// ---- Threads (ADR-0214) ------------------------------------------------------
// One spelling per primitive: spawn runs a void fn(void *ctx) on an operating
// system thread and returns an opaque handle; join waits for it to finish and
// releases the handle. Return values ride a heap slot the language layer
// packages into ctx, so this layer stays type-free. The unit is pruned with
// the rest: a program that never spawns carries none of it (charter rule 8).
// Handles are heap blocks the caller must join exactly once; a leaked handle
// shows up in a leak check as a retained block, and joining twice is a
// caller-visible contract violation safe code cannot spell because the
// language surface never hands the handle out twice.
// Platform-neutral shapes: the entry signature and the job block that pairs
// it with its context. A typed member keeps the function pointer out of an
// object pointer, which ISO C forbids converting.
typedef void (*ae_thread_entry_fn)(void *ctx);
// One thread's failure record, written by that thread's own ae_fail and
// read by the joiner after the join completes (ADR-0217).
typedef struct {
    int failed;
    const char *message;
    size_t line;
    size_t column;
} ae_thread_failure;
typedef struct { ae_thread_entry_fn fn; void *ctx; ae_thread_failure *failure; } ae_thread_job;
// Set for the duration of a spawned body; NULL on the main thread, where a
// failure has no joiner to report to and stays immediately fatal.
static _Thread_local ae_thread_failure *ae_thread_current_failure = NULL;
// The most recent failure, so a handle that is never waited still surfaces at
// process exit instead of being swallowed.
static ae_thread_failure ae_thread_latched = { 0, NULL, 0, 0 };
static int ae_thread_hook_installed = 0;
#ifdef _WIN32
// Declared with the real spellings, not void: the argument-conversion part
// of this file includes <windows.h> on Windows, and a `void *` first
// parameter would conflict with processthreadsapi.h's LPSECURITY_ATTRIBUTES
// when that header arrives. The struct tag matches the header's own, so the
// two declarations merge; this unit sits after that include for exactly this
// reason, and a program that prunes the header declares them alone.
// The tag completes when the argument-conversion part pulls <windows.h>; the
// forward declaration keeps the standalone spelling warning-free.
struct _SECURITY_ATTRIBUTES;
extern __declspec(dllimport) void *CreateThread(struct _SECURITY_ATTRIBUTES *attributes, size_t stack, unsigned long (*start)(void *), void *parameter, unsigned long flags, unsigned long *id); /* win32-declared */
extern __declspec(dllimport) unsigned long WaitForSingleObject(void *handle, unsigned long milliseconds); /* win32-declared */
extern __declspec(dllimport) int CloseHandle(void *handle); /* win32-declared */
extern __declspec(dllimport) void ExitThread(unsigned long exit_code); /* win32-declared */
typedef struct { void *native; ae_thread_failure failure; } ae_thread_handle;
static unsigned long ae_thread_body(void *raw) {
    ae_thread_job *job = raw;
    ae_thread_current_failure = job->failure;
    job->fn(job->ctx);
    ae_thread_current_failure = NULL;
    ae_free(raw);
    return 0;
}
#else
#include <threads.h>
typedef struct { thrd_t native; ae_thread_failure failure; } ae_thread_handle;
static int ae_thread_body(void *raw) {
    ae_thread_job *job = raw;
    ae_thread_current_failure = job->failure;
    job->fn(job->ctx);
    ae_thread_current_failure = NULL;
    ae_free(raw);
    return 0;
}
#endif
// Report a recorded failure the way a main-thread failure reports itself, then
// end the process: the first observation point decides (a wait or process
// exit), and the exit status and stderr line match an immediate abort.
static _Noreturn void ae_thread_report_failure(const ae_thread_failure *failure) {
    fprintf(stderr, "ae:%zu:%zu: %s\n", failure->line, failure->column, failure->message);
    fflush(stdout);
    _Exit(1);
}
// The sink ae_fail calls once threads exist: inside a thread it records the
// failure on that thread's handle and ends only the thread; anywhere else it
// reports and ends the process.
static _Noreturn void ae_thread_fail(const char *message, size_t line, size_t column) { /* win32-declared */
    if (ae_thread_current_failure) {
        ae_thread_current_failure->failed = 1;
        ae_thread_current_failure->message = message;
        ae_thread_current_failure->line = line;
        ae_thread_current_failure->column = column;
        ae_thread_latched = *ae_thread_current_failure;
#ifdef _WIN32
        ExitThread(1);
#else
        thrd_exit(1);
#endif
    }
    ae_thread_failure failure = { 1, message, line, column };
    ae_thread_report_failure(&failure);
}
// A failure nobody waited for is still reported: the process ends nonzero at
// exit rather than pretending the program succeeded.
static void ae_thread_check_latch(void) {
    if (ae_thread_latched.failed) ae_thread_report_failure(&ae_thread_latched);
}
static void *ae_thread_spawn(ae_thread_entry_fn entry, void *ctx) { /* win32-declared */
    // Two slots: the entry function and its context. The block is owned by
    // the thread body, which frees it after the call; the handle is a
    // separate allocation so a leaked join stays one leak, not two.
    // The handle carries the thread's failure record, so the joiner can report
    // it once the join completed.
    ae_thread_handle *handle = ae_alloc_try(sizeof(ae_thread_handle));
    if (!handle) return NULL;
    handle->failure.failed = 0;
    handle->failure.message = NULL;
    handle->failure.line = 0;
    handle->failure.column = 0;
    ae_thread_job *job = ae_alloc_try(sizeof(ae_thread_job));
    if (!job) { ae_free(handle); return NULL; }
    job->fn = entry;
    job->ctx = ctx;
    job->failure = &handle->failure;
    if (!ae_thread_hook_installed) {
        ae_fail_sink = ae_thread_fail;
        atexit(ae_thread_check_latch);
        ae_thread_hook_installed = 1;
    }
#ifdef _WIN32
    handle->native = CreateThread(NULL, 0, ae_thread_body, job, 0, NULL);
    if (!handle->native) { ae_free(job); ae_free(handle); return NULL; }
#else
    if (thrd_create(&handle->native, ae_thread_body, job) != thrd_success) {
        ae_free(job);
        ae_free(handle);
        return NULL;
    }
#endif
    return handle;
}
static bool ae_thread_join(void *opaque) { /* win32-declared */
    ae_thread_handle *handle = opaque;
    if (!handle) return false;
#ifdef _WIN32
    if (WaitForSingleObject(handle->native, 0xFFFFFFFFu) != 0) return false;
    CloseHandle(handle->native);
#else
    if (thrd_join(handle->native, NULL) != thrd_success) return false;
#endif
    // The join is complete, so any sibling joined before this point already ran
    // to completion; this thread's failure now ends the process.
    if (handle->failure.failed) {
        ae_thread_failure failure = handle->failure;
        ae_thread_latched.failed = 0;
        ae_thread_report_failure(&failure);
    }
    ae_free(handle);
    return true;
}
// unit: -

// unit: ae_atomic
// ---- Atomics (ADR-0214, spec/concurrency.md §8) ------------------------------
// One process-lifetime cell behind a copy-semantics handle: copying the
// struct shares the cell, nothing frees it, and every operation is C11
// seq_cst. The store is the release half of the handoff a load in another
// thread observes after join provides the happens-before edge.
typedef struct { _Atomic int64_t *cell; } ae_atomic;
static ae_atomic ae_cell_new(int64_t seed) {
    // The cell is process-lifetime, so the seed's allocation carries the
    // main-call position (0, 0) — the operation itself cannot fail to
    // report anything else.
    _Atomic int64_t *cell = ae_alloc(sizeof(_Atomic int64_t), 0, 0);
    atomic_store_explicit(cell, seed, memory_order_seq_cst);
    return (ae_atomic){ cell };
}
static int64_t ae_cell_load(ae_atomic a) { return atomic_load_explicit(a.cell, memory_order_seq_cst); }
static void ae_cell_store(ae_atomic a, int64_t value) { atomic_store_explicit(a.cell, value, memory_order_seq_cst); }
static int64_t ae_cell_add(ae_atomic a, int64_t value) { return atomic_fetch_add_explicit(a.cell, value, memory_order_seq_cst); }
static bool ae_cell_cas(ae_atomic a, int64_t expected, int64_t replacement) {
    int64_t observed = expected;
    return atomic_compare_exchange_strong_explicit(a.cell, &observed, replacement, memory_order_seq_cst, memory_order_seq_cst);
}
// unit: -

// unit: ae_shared
// ---- Shared boxes (ADR-0216, spec/concurrency.md §9) -------------------------
// A heap box behind a copy-semantics handle. The box is tracked in a
// process-lifetime registry; ae_shared_register adds it, and ae_shared_cleanup
// (called from atexit) frees every box when the process exits. This keeps
// the documented process-lifetime baseline while bounding memory growth
// (the registry frees all boxes at exit, so no leak survives the process).
typedef struct ae_shared_box { size_t size; unsigned char value[]; } ae_shared_box;
typedef struct { ae_shared_box *box; } ae_shared;
// Growable process-lifetime registry: a server may create any number of
// shared boxes, so the table doubles on demand instead of dropping entries
// past a fixed cap. A spinlock serializes registration from parallel threads;
// cleanup runs single-threaded at process exit.
static _Atomic(ae_shared_box **) ae_shared_registry = NULL;
static _Atomic int ae_shared_registry_count = 0;
static _Atomic int ae_shared_registry_cap = 0;
static atomic_flag ae_shared_registry_lock = ATOMIC_FLAG_INIT;
static void ae_shared_register(ae_shared_box *box) {
    while (atomic_flag_test_and_set(&ae_shared_registry_lock)) { /* spin */ }
    int n = atomic_load(&ae_shared_registry_count);
    int cap = atomic_load(&ae_shared_registry_cap);
    if (n == cap) {
        int grown_cap = cap ? cap * 2 : 64;
        ae_shared_box **grown = malloc((size_t)grown_cap * sizeof(ae_shared_box *));
        if (!grown) { atomic_flag_clear(&ae_shared_registry_lock); ae_fail("out of memory", 0, 0); }
        ae_shared_box **old = atomic_load(&ae_shared_registry);
        for (int i = 0; i < n; i++) grown[i] = old[i];
        atomic_store(&ae_shared_registry, grown);
        atomic_store(&ae_shared_registry_cap, grown_cap);
        free(old);
    }
    atomic_load(&ae_shared_registry)[n] = box;
    atomic_store(&ae_shared_registry_count, n + 1);
    atomic_flag_clear(&ae_shared_registry_lock);
}
static void ae_shared_cleanup(void) {
    int n = atomic_load(&ae_shared_registry_count);
    ae_shared_box **array = atomic_load(&ae_shared_registry);
    for (int i = 0; i < n; i++) {
        if (array[i]) ae_free(array[i]);
    }
    free(array);
}
static _Atomic int ae_shared_cleanup_installed = 0;
static void ae_shared_install_cleanup(void) {
    if (!atomic_exchange(&ae_shared_cleanup_installed, 1)) {
        atexit(ae_shared_cleanup);
    }
}
static ae_shared ae_shared_alloc(size_t size) {
    ae_shared_install_cleanup();
    ae_shared_box *box = ae_alloc(sizeof(ae_shared_box) + size, 0, 0);
    box->size = size;
    ae_shared_register(box);
    return (ae_shared){ box };
}
// unit: -

// unit: ae_mutex
// ---- Mutexes and guards (ADR-0216, spec/concurrency.md §9) -------------------
// An OS mutex behind a copy-semantics handle with a reference count: the
// wrapper keeps the count plus the native handle, mutex_new seeds it at
// one, mutex_copy adds a reference, mutex_release drops one and closes
// the native handle when the last reference goes (no leaked kernel object
// on a long-lived server). mutex_lock returns an owned guard whose
// scope-exit release unlocks and releases the guard's reference.
#ifdef _WIN32
struct _SECURITY_ATTRIBUTES;
extern void *CreateMutexA(struct _SECURITY_ATTRIBUTES *attributes, int initial_owner, const char *name); /* win32-declared */
extern __declspec(dllimport) unsigned long WaitForSingleObject(void *handle, unsigned long milliseconds); /* win32-declared */
extern int ReleaseMutex(void *handle); /* win32-declared */
extern int CloseHandle(void *handle); /* win32-declared */
typedef struct ae_mutex_box { _Atomic long refs; void *lock; } ae_mutex_box;
typedef struct { ae_mutex_box *box; } ae_mutex;
typedef struct { ae_mutex_box *box; } ae_guard;
static ae_mutex ae_mutex_new(void) { /* win32-declared */
    void *h = CreateMutexA(NULL, 0, NULL);
    if (!h) { fprintf(stderr, "ae: mutex_new failed\n"); exit(1); }
    ae_mutex_box *box = ae_alloc(sizeof(ae_mutex_box), 0, 0);
    if (!box) { CloseHandle(h); fprintf(stderr, "ae: mutex_new failed\n"); exit(1); }
    atomic_store(&box->refs, 1);
    box->lock = h;
    return (ae_mutex){ box };
}
static ae_mutex ae_mutex_copy(ae_mutex m) { /* win32-declared */
    atomic_fetch_add_explicit(&m.box->refs, 1, memory_order_relaxed);
    return m;
}
static void ae_mutex_release(ae_mutex m) { /* win32-declared */
    if (atomic_fetch_sub_explicit(&m.box->refs, 1, memory_order_acq_rel) == 1) {
        CloseHandle(m.box->lock);
        ae_free(m.box);
    }
}
static ae_guard ae_mutex_lock(ae_mutex m) { /* win32-declared */
    WaitForSingleObject(m.box->lock, 0xFFFFFFFFu);
    return (ae_guard){ m.box };
}
static void ae_mutex_unlock(ae_guard *g) { /* win32-declared */
    if (g->box != NULL) {
        ReleaseMutex(g->box->lock);
        ae_mutex_release((ae_mutex){ g->box });
        g->box = NULL;
    }
}
#else
#include <pthread.h>
typedef struct ae_mutex_box { _Atomic long refs; pthread_mutex_t *lock; } ae_mutex_box;
typedef struct { ae_mutex_box *box; } ae_mutex;
typedef struct { ae_mutex_box *box; } ae_guard;
static ae_mutex ae_mutex_new(void) {
    pthread_mutex_t *m = ae_alloc(sizeof(pthread_mutex_t), 0, 0);
    if (pthread_mutex_init(m, NULL) != 0) { fprintf(stderr, "ae: mutex_new failed\n"); exit(1); }
    ae_mutex_box *box = ae_alloc(sizeof(ae_mutex_box), 0, 0);
    atomic_store(&box->refs, 1);
    box->lock = m;
    return (ae_mutex){ box };
}
static ae_mutex ae_mutex_copy(ae_mutex m) {
    atomic_fetch_add_explicit(&m.box->refs, 1, memory_order_relaxed);
    return m;
}
static void ae_mutex_release(ae_mutex m) {
    if (atomic_fetch_sub_explicit(&m.box->refs, 1, memory_order_acq_rel) == 1) {
        pthread_mutex_destroy(m.box->lock);
        ae_free(m.box->lock);
        ae_free(m.box);
    }
}
static ae_guard ae_mutex_lock(ae_mutex m) {
    pthread_mutex_lock(m.box->lock);
    return (ae_guard){ m.box };
}
static void ae_mutex_unlock(ae_guard *g) {
    if (g->box != NULL) {
        pthread_mutex_unlock(g->box->lock);
        ae_mutex_release((ae_mutex){ g->box });
        g->box = NULL;
    }
}
#endif
// unit: -

// unit: ae_chan
// ---- Channels (M4.3.01–M4.3.04, spec/concurrency.md §10) ---------------------
// Copy-semantics handle to a process-lifetime bounded or rendezvous (cap == 0)
// i64 channel. Supports blocking send/recv, draining after close, and waking
// blocked senders with false on close.
#ifdef _WIN32
struct _RTL_SRWLOCK;
struct _RTL_CONDITION_VARIABLE;
extern void InitializeSRWLock(struct _RTL_SRWLOCK *lock); /* win32-declared */
extern void AcquireSRWLockExclusive(struct _RTL_SRWLOCK *lock); /* win32-declared */
extern void ReleaseSRWLockExclusive(struct _RTL_SRWLOCK *lock); /* win32-declared */
extern void InitializeConditionVariable(struct _RTL_CONDITION_VARIABLE *cv); /* win32-declared */
extern int SleepConditionVariableSRW(struct _RTL_CONDITION_VARIABLE *cv, struct _RTL_SRWLOCK *lock, unsigned long ms, unsigned long flags); /* win32-declared */
extern void WakeConditionVariable(struct _RTL_CONDITION_VARIABLE *cv); /* win32-declared */
extern void WakeAllConditionVariable(struct _RTL_CONDITION_VARIABLE *cv); /* win32-declared */
extern void Sleep(unsigned long ms); /* win32-declared */
#else
#include <pthread.h>
#include <threads.h>
#endif
typedef struct {
#ifdef _WIN32
    void *lock_storage;
    void *not_full_storage;
    void *not_empty_storage;
#else
    pthread_mutex_t lock;
    pthread_cond_t not_full;
    pthread_cond_t not_empty;
#endif
    int64_t *buf;
    int64_t cap;
    int64_t head;
    int64_t count;
    int64_t slot;
    int has_slot;
    int closed;
} ae_chan_state;
typedef struct { ae_chan_state *state; } ae_chan;
// Select wakeup: one process-lifetime mutex + condition variable + a
// generation counter. Every send, close, and buffered enqueue bumps the
// generation and broadcasts. A selector snapshots the generation, checks its
// arms WITHOUT holding this lock, then sleeps only while the generation is
// unchanged — the standard no-lost-wakeup handshake. The lock order is
// sender: channel lock -> select lock; selector: select lock alone (never
// holding it while acquiring a channel lock), so there is no cycle.
#ifdef _WIN32
static void *ae_select_lock_storage;
static void *ae_select_cv_storage;
#else
static pthread_mutex_t ae_select_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t ae_select_cv = PTHREAD_COND_INITIALIZER;
#endif
static _Atomic unsigned long long ae_select_gen = 0;
static _Atomic int ae_select_init_done = 0;
static void ae_select_init(void) { /* win32-declared */
    if (atomic_exchange(&ae_select_init_done, 1)) return;
#ifdef _WIN32
    InitializeSRWLock((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
    InitializeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&ae_select_cv_storage);
#endif
}
static void ae_chan_select_wake_all(void) { /* win32-declared */
    ae_select_init();
#ifdef _WIN32
    AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
    atomic_fetch_add(&ae_select_gen, 1u);
    WakeAllConditionVariable((struct _RTL_CONDITION_VARIABLE *)&ae_select_cv_storage);
    ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
#else
    pthread_mutex_lock(&ae_select_lock);
    atomic_fetch_add(&ae_select_gen, 1u);
    pthread_cond_broadcast(&ae_select_cv);
    pthread_mutex_unlock(&ae_select_lock);
#endif
}
static ae_chan ae_chan_new(int64_t cap) { /* win32-declared */
    if (cap < 0) { fprintf(stderr, "ae: chan_new capacity must be non-negative\n"); exit(1); }
    ae_chan_state *s = ae_alloc(sizeof(ae_chan_state), 0, 0);
    memset(s, 0, sizeof(ae_chan_state));
    s->cap = cap;
    if (cap > 0) {
        s->buf = ae_alloc((size_t)cap * sizeof(int64_t), 0, 0);
    }
#ifdef _WIN32
    InitializeSRWLock((struct _RTL_SRWLOCK *)&s->lock_storage);
    InitializeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&s->not_full_storage);
    InitializeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&s->not_empty_storage);
#else
    pthread_mutex_init(&s->lock, NULL);
    pthread_cond_init(&s->not_full, NULL);
    pthread_cond_init(&s->not_empty, NULL);
#endif
    return (ae_chan){ s };
}
static bool ae_chan_send(ae_chan ch, int64_t value) { /* win32-declared */
    ae_chan_state *s = ch.state;
#ifdef _WIN32
    AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&s->lock_storage);
#else
    pthread_mutex_lock(&s->lock);
#endif
    bool ok = false;
    if (s->cap == 0) {
        while (!s->closed && s->has_slot) {
#ifdef _WIN32
            SleepConditionVariableSRW((struct _RTL_CONDITION_VARIABLE *)&s->not_full_storage, (struct _RTL_SRWLOCK *)&s->lock_storage, 0xFFFFFFFFu, 0);
#else
            pthread_cond_wait(&s->not_full, &s->lock);
#endif
        }
        if (!s->closed) {
            s->slot = value;
            s->has_slot = 1;
#ifdef _WIN32
            WakeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&s->not_empty_storage);
#else
            pthread_cond_signal(&s->not_empty);
#endif
            ae_chan_select_wake_all();
            while (!s->closed && s->has_slot) {
#ifdef _WIN32
                SleepConditionVariableSRW((struct _RTL_CONDITION_VARIABLE *)&s->not_full_storage, (struct _RTL_SRWLOCK *)&s->lock_storage, 0xFFFFFFFFu, 0);
#else
                pthread_cond_wait(&s->not_full, &s->lock);
#endif
            }
            if (!s->has_slot) {
                ok = true;
            } else {
                s->has_slot = 0;
                ok = false;
            }
        }
    } else {
        while (!s->closed && s->count == s->cap) {
#ifdef _WIN32
            SleepConditionVariableSRW((struct _RTL_CONDITION_VARIABLE *)&s->not_full_storage, (struct _RTL_SRWLOCK *)&s->lock_storage, 0xFFFFFFFFu, 0);
#else
            pthread_cond_wait(&s->not_full, &s->lock);
#endif
        }
        if (!s->closed) {
            int64_t tail = (s->head + s->count) % s->cap;
            s->buf[tail] = value;
            s->count += 1;
            ok = true;
#ifdef _WIN32
            WakeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&s->not_empty_storage);
#else
            pthread_cond_signal(&s->not_empty);
#endif
            ae_chan_select_wake_all();
        }
    }
#ifdef _WIN32
    ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&s->lock_storage);
#else
    pthread_mutex_unlock(&s->lock);
#endif
    return ok;
}
static int64_t ae_chan_recv(ae_chan ch) { /* win32-declared */
    ae_chan_state *s = ch.state;
#ifdef _WIN32
    AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&s->lock_storage);
#else
    pthread_mutex_lock(&s->lock);
#endif
    int64_t value = 0;
    if (s->cap == 0) {
        while (!s->closed && !s->has_slot) {
#ifdef _WIN32
            SleepConditionVariableSRW((struct _RTL_CONDITION_VARIABLE *)&s->not_empty_storage, (struct _RTL_SRWLOCK *)&s->lock_storage, 0xFFFFFFFFu, 0);
#else
            pthread_cond_wait(&s->not_empty, &s->lock);
#endif
        }
        if (s->has_slot) {
            value = s->slot;
            s->has_slot = 0;
#ifdef _WIN32
            WakeAllConditionVariable((struct _RTL_CONDITION_VARIABLE *)&s->not_full_storage);
#else
            pthread_cond_broadcast(&s->not_full);
#endif
        }
    } else {
        while (!s->closed && s->count == 0) {
#ifdef _WIN32
            SleepConditionVariableSRW((struct _RTL_CONDITION_VARIABLE *)&s->not_empty_storage, (struct _RTL_SRWLOCK *)&s->lock_storage, 0xFFFFFFFFu, 0);
#else
            pthread_cond_wait(&s->not_empty, &s->lock);
#endif
        }
        if (s->count > 0) {
            value = s->buf[s->head];
            s->head = (s->head + 1) % s->cap;
            s->count -= 1;
#ifdef _WIN32
            WakeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&s->not_full_storage);
#else
            pthread_cond_signal(&s->not_full);
#endif
        }
    }
#ifdef _WIN32
    ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&s->lock_storage);
#else
    pthread_mutex_unlock(&s->lock);
#endif
    return value;
}
static void ae_chan_close(ae_chan ch) { /* win32-declared */
    ae_chan_state *s = ch.state;
#ifdef _WIN32
    AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&s->lock_storage);
    s->closed = 1;
    WakeAllConditionVariable((struct _RTL_CONDITION_VARIABLE *)&s->not_full_storage);
    WakeAllConditionVariable((struct _RTL_CONDITION_VARIABLE *)&s->not_empty_storage);
    ae_chan_select_wake_all();
    ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&s->lock_storage);
#else
    pthread_mutex_lock(&s->lock);
    s->closed = 1;
    pthread_cond_broadcast(&s->not_full);
    pthread_cond_broadcast(&s->not_empty);
    ae_chan_select_wake_all();
    pthread_mutex_unlock(&s->lock);
#endif
}
static bool ae_chan_try_send(ae_chan ch, int64_t value) { /* win32-declared */
    ae_chan_state *s = ch.state;
#ifdef _WIN32
    AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&s->lock_storage);
#else
    pthread_mutex_lock(&s->lock);
#endif
    bool ok = false;
    if (!s->closed && s->cap > 0 && s->count < s->cap) {
        int64_t tail = (s->head + s->count) % s->cap;
        s->buf[tail] = value;
        s->count += 1;
        ok = true;
#ifdef _WIN32
        WakeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&s->not_empty_storage);
#else
        pthread_cond_signal(&s->not_empty);
#endif
        ae_chan_select_wake_all();
    }
#ifdef _WIN32
    ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&s->lock_storage);
#else
    pthread_mutex_unlock(&s->lock);
#endif
    return ok;
}
static bool ae_chan_is_ready(ae_chan ch) { /* win32-declared */
    ae_chan_state *s = ch.state;
#ifdef _WIN32
    AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&s->lock_storage);
#else
    pthread_mutex_lock(&s->lock);
#endif
    bool ready = s->closed || (s->cap == 0 ? s->has_slot != 0 : s->count > 0);
#ifdef _WIN32
    ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&s->lock_storage);
#else
    pthread_mutex_unlock(&s->lock);
#endif
    return ready;
}
static bool ae_chan_is_closed(ae_chan ch) { /* win32-declared */
    ae_chan_state *s = ch.state;
#ifdef _WIN32
    AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&s->lock_storage);
#else
    pthread_mutex_lock(&s->lock);
#endif
    bool closed = s->closed != 0;
#ifdef _WIN32
    ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&s->lock_storage);
#else
    pthread_mutex_unlock(&s->lock);
#endif
    return closed;
}
// A closed arm wins over an arm that merely holds a value (M4.3.05): a
// cancellation channel only ever closes, so the cancelled receiver returns
// without consuming and the pending value stays for the next receiver.
// Select runs the generation handshake: snapshot, check both arms, sleep
// only while the generation is unchanged. A send or close on either arm
// bumps the generation under the select lock, so no wakeup is lost even
// when the value lands on the arm the selector is not currently waiting on.
static int64_t ae_chan_select(ae_chan ch1, ae_chan ch2) { /* win32-declared */
    ae_chan_state *s1 = ch1.state;
    ae_chan_state *s2 = ch2.state;
    ae_select_init();
    for (;;) {
        // Snapshot before checking: a send that lands between the snapshot
        // and the sleep bumps the generation, and the sleep below re-checks.
#ifdef _WIN32
        AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
        unsigned long long gen = atomic_load(&ae_select_gen);
        ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
#else
        pthread_mutex_lock(&ae_select_lock);
        unsigned long long gen = atomic_load(&ae_select_gen);
        pthread_mutex_unlock(&ae_select_lock);
#endif
        // Closed first: a closed arm wins over a value on the other arm.
        bool closed1, closed2, ready1, ready2;
#ifdef _WIN32
        AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&s1->lock_storage);
        closed1 = s1->closed != 0; ready1 = s1->cap == 0 ? s1->has_slot != 0 : s1->count > 0;
        ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&s1->lock_storage);
        AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&s2->lock_storage);
        closed2 = s2->closed != 0; ready2 = s2->cap == 0 ? s2->has_slot != 0 : s2->count > 0;
        ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&s2->lock_storage);
#else
        pthread_mutex_lock(&s1->lock);
        closed1 = s1->closed != 0; ready1 = s1->cap == 0 ? s1->has_slot != 0 : s1->count > 0;
        pthread_mutex_unlock(&s1->lock);
        pthread_mutex_lock(&s2->lock);
        closed2 = s2->closed != 0; ready2 = s2->cap == 0 ? s2->has_slot != 0 : s2->count > 0;
        pthread_mutex_unlock(&s2->lock);
#endif
        if (closed1) return 0;
        if (closed2) return 1;
        if (ready1) return 0;
        if (ready2) return 1;
        // Sleep only while no send/close happened since the snapshot.
#ifdef _WIN32
        AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
        while (atomic_load(&ae_select_gen) == gen) {
            SleepConditionVariableSRW((struct _RTL_CONDITION_VARIABLE *)&ae_select_cv_storage, (struct _RTL_SRWLOCK *)&ae_select_lock_storage, 0xFFFFFFFFu, 0);
        }
        ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
#else
        pthread_mutex_lock(&ae_select_lock);
        while (atomic_load(&ae_select_gen) == gen) {
            pthread_cond_wait(&ae_select_cv, &ae_select_lock);
        }
        pthread_mutex_unlock(&ae_select_lock);
#endif
        // A wakeup happened: loop and check both arms again.
    }
}
// unit: -

// unit: ae_exec
// ---- Tasks (M4.2, ADR-0218) -------------------------------------------------
#ifdef _WIN32
extern void *ConvertThreadToFiber(void *param); /* win32-declared */
extern void *CreateFiber(size_t stack, void (*start)(void *), void *param); /* win32-declared */
extern void SwitchToFiber(void *fiber); /* win32-declared */
extern void DeleteFiber(void *fiber); /* win32-declared */
extern int ConvertFiberToThread(void); /* win32-declared */
#else
#include <ucontext.h>
#endif
typedef void (*ae_task_entry_fn)(void *);
typedef struct { void *state; } ae_exec;
typedef struct ae_task_node {
    ae_task_entry_fn entry;
    void *ctx;
#ifdef _WIN32
    void *fiber;
#else
    ucontext_t uctx;
    char *stack;
#endif
    int done;
    struct ae_task_node *next;
} ae_task_node;
typedef struct {
    ae_task_node *head;
    ae_task_node *tail;
} ae_exec_state;
#ifdef _WIN32
static _Thread_local void *ae_task_sched_fiber = NULL;
static _Thread_local int ae_task_in_task = 0;
#else
// User-level threads: every task runs on the calling thread's stack memory
// (one 64 KiB ucontext stack each, mirroring the Win32 fiber size), and
// switch/swap is cooperative — no OS thread per task.
static _Thread_local ucontext_t ae_task_sched_uctx;
static _Thread_local ae_task_node *ae_task_current = NULL;
static _Thread_local ae_task_node *ae_task_booting = NULL;
#endif
static void ae_task_trampoline(void *param) { /* win32-declared */
#ifdef _WIN32
    ae_task_node *node = (ae_task_node *)param;
    node->entry(node->ctx);
    node->done = 1;
    SwitchToFiber(ae_task_sched_fiber);
#else
    (void)param;
#endif
}
#ifndef _WIN32
// makecontext passes no arguments portably: the node being started rides a
// thread-local, set immediately before swapcontext.
static void ae_task_boot(void) {
    ae_task_node *node = ae_task_booting;
    node->entry(node->ctx);
    node->done = 1;
    swapcontext(&node->uctx, &ae_task_sched_uctx);
}
#endif
static void ae_task_yield(void) { /* win32-declared */
#ifdef _WIN32
    if (ae_task_in_task && ae_task_sched_fiber) {
        SwitchToFiber(ae_task_sched_fiber);
    }
#else
    ae_task_node *node = ae_task_current;
    if (!node) return;
    swapcontext(&node->uctx, &ae_task_sched_uctx);
#endif
}
static ae_exec ae_exec_new(void) {
    ae_exec_state *s = (ae_exec_state *)calloc(1, sizeof(ae_exec_state));
    if (!s) ae_fail("out of memory", 0, 0);
    return (ae_exec){ s };
}
static void ae_task_spawn(ae_exec ex, ae_task_entry_fn entry, void *ctx) {
    ae_exec_state *s = (ae_exec_state *)ex.state;
    ae_task_node *node = (ae_task_node *)calloc(1, sizeof(ae_task_node));
    if (!node) ae_fail("out of memory", 0, 0);
    node->entry = entry;
    node->ctx = ctx;
    if (s->tail) { s->tail->next = node; s->tail = node; }
    else { s->head = s->tail = node; }
}
static int64_t ae_exec_run(ae_exec ex) { /* win32-declared */
    ae_exec_state *s = (ae_exec_state *)ex.state;
#ifdef _WIN32
    void *prev_sched = ae_task_sched_fiber;
    int converted = 0;
    if (!ae_task_sched_fiber) {
        void *f = ConvertThreadToFiber(NULL);
        if (f) { ae_task_sched_fiber = f; converted = 1; }
    }
    int64_t completed = 0;
    while (s->head) {
        ae_task_node *node = s->head;
        s->head = node->next;
        if (!s->head) s->tail = NULL;
        node->next = NULL;
        if (!node->fiber) {
            node->fiber = CreateFiber(65536, ae_task_trampoline, node);
            if (!node->fiber) ae_fail("out of memory", 0, 0);
        }
        ae_task_in_task = 1;
        SwitchToFiber(node->fiber);
        ae_task_in_task = 0;
        if (node->done) {
            DeleteFiber(node->fiber);
            ae_free(node->ctx);
            free(node);
            completed += 1;
        } else {
            if (s->tail) { s->tail->next = node; s->tail = node; }
            else { s->head = s->tail = node; }
        }
    }
    if (converted) {
        ConvertFiberToThread();
        ae_task_sched_fiber = prev_sched;
    }
    return completed;
#else
    int64_t completed = 0;
    while (s->head) {
        ae_task_node *node = s->head;
        s->head = node->next;
        if (!s->head) s->tail = NULL;
        node->next = NULL;
        if (!node->stack) {
            node->stack = malloc(65536);
            if (!node->stack) ae_fail("out of memory", 0, 0);
            if (getcontext(&node->uctx) != 0) ae_fail("getcontext failed", 0, 0);
            node->uctx.uc_stack.ss_sp = node->stack;
            node->uctx.uc_stack.ss_size = 65536;
            node->uctx.uc_link = &ae_task_sched_uctx;
            makecontext(&node->uctx, ae_task_boot, 0);
        }
        ae_task_booting = node;
        ae_task_current = node;
        swapcontext(&ae_task_sched_uctx, &node->uctx);
        ae_task_booting = NULL;
        ae_task_current = NULL;
        if (node->done) {
            free(node->stack);
            ae_free(node->ctx);
            free(node);
            completed += 1;
        } else {
            if (s->tail) { s->tail->next = node; s->tail = node; }
            else { s->head = s->tail = node; }
        }
    }
    return completed;
#endif
}
// unit: -

// unit: ae_task_scope
// ---- Structured Task Scope (M4.2.04, ADR-0220) ------------------------------
typedef struct { void *state; } ae_task_scope;
static ae_task_scope ae_scope_new(void) {
    ae_exec ex = ae_exec_new();
    return (ae_task_scope){ ex.state };
}
static void ae_scope_spawn(ae_task_scope sc, ae_task_entry_fn entry, void *ctx) {
    ae_exec ex = { sc.state };
    ae_task_spawn(ex, entry, ctx);
}
static void ae_scope_release(ae_task_scope *sc) {
    if (!sc || !sc->state) return;
    ae_exec ex = { sc->state };
    (void)ae_exec_run(ex);
    free(sc->state);
    sc->state = NULL;
}
// unit: -

// unit: ae_pool
// ---- Multiworker Work-Stealing Pool (M4.2.07, ADR-0220) ---------------------
typedef struct ae_pool_task {
    void (*entry)(void *);
    void *ctx;
    struct ae_pool_task *next;
} ae_pool_task;
typedef struct {
    atomic_flag lock;
    ae_pool_task *head;
    ae_pool_task *tail;
} ae_pool_queue;
typedef struct {
    int64_t workers;
    int64_t next_q;
    _Atomic int64_t completed;
    ae_pool_queue queues[16];
} ae_pool_state;
typedef struct { ae_pool_state *state; } ae_pool;
typedef struct {
    ae_pool_state *pool;
    int64_t id;
} ae_pool_worker_arg;
static void ae_pool_lock(atomic_flag *f) {
    while (atomic_flag_test_and_set_explicit(f, memory_order_acquire)) {}
}
static void ae_pool_unlock(atomic_flag *f) {
    atomic_flag_clear_explicit(f, memory_order_release);
}
static ae_pool_task *ae_pool_pop_one(ae_pool_queue *q) {
    ae_pool_lock(&q->lock);
    ae_pool_task *t = q->head;
    if (t) {
        q->head = t->next;
        if (!q->head) q->tail = NULL;
        t->next = NULL;
    }
    ae_pool_unlock(&q->lock);
    return t;
}
static void ae_pool_worker_run(void *param) {
    ae_pool_worker_arg *arg = (ae_pool_worker_arg *)param;
    ae_pool_state *p = arg->pool;
    int64_t me = arg->id;
    for (;;) {
        ae_pool_task *t = ae_pool_pop_one(&p->queues[me]);
        if (!t) {
            for (int64_t off = 1; off < p->workers; off++) {
                int64_t victim = (me + off) % p->workers;
                t = ae_pool_pop_one(&p->queues[victim]);
                if (t) break;
            }
        }
        if (!t) break;
        t->entry(t->ctx);
        ae_free(t->ctx);
        free(t);
        atomic_fetch_add(&p->completed, 1);
    }
}
static ae_pool ae_pool_new(int64_t workers) {
    if (workers < 1) workers = 1;
    if (workers > 16) workers = 16;
    ae_pool_state *p = (ae_pool_state *)calloc(1, sizeof(ae_pool_state));
    if (!p) ae_fail("out of memory", 0, 0);
    p->workers = workers;
    atomic_init(&p->completed, 0);
    return (ae_pool){ p };
}
static void ae_pool_spawn(ae_pool pool, void (*entry)(void *), void *ctx) {
    ae_pool_state *p = pool.state;
    ae_pool_task *t = (ae_pool_task *)calloc(1, sizeof(ae_pool_task));
    if (!t) ae_fail("out of memory", 0, 0);
    t->entry = entry;
    t->ctx = ctx;
    int64_t qid = p->next_q % p->workers;
    p->next_q += 1;
    ae_pool_queue *q = &p->queues[qid];
    ae_pool_lock(&q->lock);
    if (q->tail) { q->tail->next = t; q->tail = t; }
    else { q->head = q->tail = t; }
    ae_pool_unlock(&q->lock);
}
static int64_t ae_pool_join(ae_pool pool) {
    ae_pool_state *p = pool.state;
    atomic_store(&p->completed, 0);
    void *handles[16];
    ae_pool_worker_arg args[16];
    for (int64_t i = 0; i < p->workers; i++) {
        args[i].pool = p;
        args[i].id = i;
        handles[i] = ae_thread_spawn(ae_pool_worker_run, &args[i]);
        if (!handles[i]) ae_fail("out of memory", 0, 0);
    }
    for (int64_t i = 0; i < p->workers; i++) {
        (void)ae_thread_join(handles[i]);
    }
    return atomic_load(&p->completed);
}
// unit: -

// ---- Generic map: string keys, type-erased values (ADR-0235) ---------------
// One header serves every value type the six scalar/string families do not
// carry. The value size, drop hook and copy hook are fixed at construction.
typedef struct {
    void *keys;
    unsigned char *values;
    unsigned char *states;
    int64_t cap;
    int64_t len;
    int64_t used;
    int64_t value_size;
    int key_i64;
    void (*drop_value)(void *);
    void (*copy_value)(void *dst, const void *src, size_t line, size_t column);
} ae_gmap;

static ae_gmap ae_gmap_new_ex(int64_t value_size, void (*drop_value)(void *), void (*copy_value)(void *, const void *, size_t, size_t), int key_i64, size_t line, size_t column) {
    (void)line; (void)column;
    ae_gmap m;
    m.keys = NULL;
    m.values = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    m.value_size = value_size > 0 ? value_size : 1;
    m.key_i64 = key_i64;
    m.drop_value = drop_value;
    m.copy_value = copy_value;
    return m;
}
static ae_gmap ae_gmap_new(int64_t value_size, void (*drop_value)(void *), void (*copy_value)(void *, const void *, size_t, size_t), size_t line, size_t column) {
    return ae_gmap_new_ex(value_size, drop_value, copy_value, 0, line, column);
}
static ae_gmap ae_gmap_new_i64(int64_t value_size, void (*drop_value)(void *), void (*copy_value)(void *, const void *, size_t, size_t), size_t line, size_t column) {
    return ae_gmap_new_ex(value_size, drop_value, copy_value, 1, line, column);
}
static ae_string *ae_gmap_skeys(ae_gmap *m) { return (ae_string *)m->keys; }
static const ae_string *ae_gmap_skeys_const(const ae_gmap *m) { return (const ae_string *)m->keys; }
static int64_t *ae_gmap_ikeys_mut(ae_gmap *m) { return (int64_t *)m->keys; }
static const int64_t *ae_gmap_ikeys_const(const ae_gmap *m) { return (const int64_t *)m->keys; }
static void *ae_gmap_slot_value(ae_gmap *m, int64_t at) {
    return m->values + (size_t)at * (size_t)m->value_size;
}
static const void *ae_gmap_slot_value_const(const ae_gmap *m, int64_t at) {
    return m->values + (size_t)at * (size_t)m->value_size;
}
static int64_t ae_gmap_find(const ae_gmap *m, ae_strview key) {
    if (m->cap == 0) return -1;
    int64_t at = ae_map_slot_of(key, m->cap);
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == AE_MAP_FULL && ae_str_eq(AE_VIEW(ae_gmap_skeys_const(m)[at]), key)) return at;
        at = (at + 1) & (m->cap - 1);
    }
    return -1;
}
static void ae_gmap_grow(ae_gmap *m, size_t line, size_t column) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_fail("map too large", line, column);
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    const size_t key_bytes = m->key_i64 ? sizeof(int64_t) : sizeof(ae_string);
    void *keys = ae_alloc((size_t)cap * key_bytes, line, column);
    unsigned char *values = ae_alloc((size_t)cap * (size_t)m->value_size, line, column);
    unsigned char *states = ae_alloc((size_t)cap, line, column);
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        int64_t at;
        if (m->key_i64) {
            at = (int64_t)(ae_imap_hash(ae_gmap_ikeys_const(m)[i]) & (uint64_t)(cap - 1));
            while (states[at] == AE_MAP_FULL) at = (at + 1) & (cap - 1);
            ((int64_t *)keys)[at] = ae_gmap_ikeys_const(m)[i];
        } else {
            at = ae_map_slot_of(AE_VIEW(ae_gmap_skeys_const(m)[i]), cap);
            while (states[at] == AE_MAP_FULL) at = (at + 1) & (cap - 1);
            ((ae_string *)keys)[at] = ae_gmap_skeys_const(m)[i];
        }
        memcpy(values + (size_t)at * (size_t)m->value_size, ae_gmap_slot_value_const(m, i), (size_t)m->value_size);
        states[at] = AE_MAP_FULL;
    }
    ae_free(m->keys);
    ae_free(m->values);
    ae_free(m->states);
    m->keys = keys;
    m->values = values;
    m->states = states;
    m->cap = cap;
    m->used = m->len;
}
static void ae_gmap_put(ae_gmap *m, ae_strview key, const void *value, size_t line, size_t column) {
    ae_gmap_grow(m, line, column);
    int64_t at = ae_map_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (ae_str_eq(AE_VIEW(ae_gmap_skeys(m)[at]), key)) {
            if (m->drop_value) m->drop_value(ae_gmap_slot_value(m, at));
            memcpy(ae_gmap_slot_value(m, at), value, (size_t)m->value_size);
            return;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used = m->used + 1;
    ae_gmap_skeys(m)[at] = ae_str_from_len(key.ptr, key.len, line, column);
    memcpy(ae_gmap_slot_value(m, at), value, (size_t)m->value_size);
    m->states[at] = AE_MAP_FULL;
    m->len = m->len + 1;
}
static int64_t ae_gmap_ifind(const ae_gmap *m, int64_t key) {
    if (m->cap == 0) return -1;
    int64_t at = (int64_t)(ae_imap_hash(key) & (uint64_t)(m->cap - 1));
    for (int64_t probes = 0; probes < m->cap; probes++) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) return -1;
        if (state == AE_MAP_FULL && ae_gmap_ikeys_const(m)[at] == key) return at;
        at = (at + 1) & (m->cap - 1);
    }
    return -1;
}
static void ae_gmap_iput(ae_gmap *m, int64_t key, const void *value, size_t line, size_t column) {
    ae_gmap_grow(m, line, column);
    int64_t at = (int64_t)(ae_imap_hash(key) & (uint64_t)(m->cap - 1));
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (ae_gmap_ikeys_mut(m)[at] == key) {
            if (m->drop_value) m->drop_value(ae_gmap_slot_value(m, at));
            memcpy(ae_gmap_slot_value(m, at), value, (size_t)m->value_size);
            return;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used = m->used + 1;
    ae_gmap_ikeys_mut(m)[at] = key;
    memcpy(ae_gmap_slot_value(m, at), value, (size_t)m->value_size);
    m->states[at] = AE_MAP_FULL;
    m->len = m->len + 1;
}
static bool ae_gmap_get_copy(const ae_gmap *m, ae_strview key, void *out, size_t line, size_t column) {
    const int64_t at = ae_gmap_find(m, key);
    if (at < 0) return false;
    if (m->copy_value) m->copy_value(out, ae_gmap_slot_value_const(m, at), line, column);
    else memcpy(out, ae_gmap_slot_value_const(m, at), (size_t)m->value_size);
    return true;
}
static bool ae_gmap_iget_copy(const ae_gmap *m, int64_t key, void *out, size_t line, size_t column) {
    const int64_t at = ae_gmap_ifind(m, key);
    if (at < 0) return false;
    if (m->copy_value) m->copy_value(out, ae_gmap_slot_value_const(m, at), line, column);
    else memcpy(out, ae_gmap_slot_value_const(m, at), (size_t)m->value_size);
    return true;
}
static bool ae_gmap_has(const ae_gmap *m, ae_strview key, size_t line, size_t column) {
    (void)line; (void)column;
    return ae_gmap_find(m, key) >= 0;
}
static bool ae_gmap_ihas(const ae_gmap *m, int64_t key, size_t line, size_t column) {
    (void)line; (void)column;
    return ae_gmap_ifind(m, key) >= 0;
}
static bool ae_gmap_remove(ae_gmap *m, ae_strview key, size_t line, size_t column) {
    (void)line; (void)column;
    const int64_t at = ae_gmap_find(m, key);
    if (at < 0) return false;
    ae_str_release(&ae_gmap_skeys(m)[at]);
    if (m->drop_value) m->drop_value((void *)ae_gmap_slot_value_const(m, at));
    m->states[at] = AE_MAP_DELETED;
    m->len = m->len - 1;
    return true;
}
static bool ae_gmap_iremove(ae_gmap *m, int64_t key, size_t line, size_t column) {
    (void)line; (void)column;
    const int64_t at = ae_gmap_ifind(m, key);
    if (at < 0) return false;
    if (m->drop_value) m->drop_value((void *)ae_gmap_slot_value_const(m, at));
    m->states[at] = AE_MAP_DELETED;
    m->len = m->len - 1;
    return true;
}
static int64_t ae_gmap_len(const ae_gmap *m, size_t line, size_t column) {
    (void)line; (void)column;
    return m->len;
}
static ae_strvec ae_gmap_keys(const ae_gmap *m, size_t line, size_t column) {
    ae_strvec keys = ae_strvec_new(line, column);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        ae_strvec_push(&keys, ae_str_copy_view(AE_VIEW(ae_gmap_skeys_const(m)[i]), line, column), line, column);
    }
    for (int64_t i = 1; i < keys.len; i++) {
        ae_string hold = keys.data[i];
        int64_t j = i;
        while (j > 0) {
            ae_strview left = AE_VIEW(keys.data[j - 1]);
            ae_strview right = AE_VIEW(hold);
            int64_t n = left.len < right.len ? left.len : right.len;
            int cmp = memcmp(left.ptr, right.ptr, (size_t)n);
            if (cmp < 0 || (cmp == 0 && left.len <= right.len)) break;
            keys.data[j] = keys.data[j - 1];
            j = j - 1;
        }
        keys.data[j] = hold;
    }
    return keys;
}
static ae_gvec ae_gmap_ikeys(const ae_gmap *m, size_t line, size_t column) {
    ae_gvec keys = ae_gvec_new((int64_t)sizeof(int64_t), NULL, line, column);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        int64_t key = ae_gmap_ikeys_const(m)[i];
        ae_gvec_push(&keys, &key, line, column);
    }
    if (keys.len > 1) qsort(keys.data, (size_t)keys.len, sizeof(int64_t), ae_imap_cmp_key);
    return keys;
}
static ae_gvec ae_gmap_values(const ae_gmap *m, size_t line, size_t column) {
    ae_gvec out = ae_gvec_new(m->value_size, m->drop_value, line, column);
    if (m->key_i64) {
        ae_gvec keys = ae_gmap_ikeys(m, line, column);
        for (int64_t i = 0; i < keys.len; i++) {
            unsigned char *slot = ae_alloc((size_t)m->value_size, line, column);
            memset(slot, 0, (size_t)m->value_size);
            const int64_t key = *(const int64_t *)ae_gvec_at(&keys, i, line, column);
            (void)ae_gmap_iget_copy(m, key, slot, line, column);
            ae_gvec_push(&out, slot, line, column);
            ae_free(slot);
        }
        ae_gvec_release(&keys);
    } else {
        ae_strvec keys = ae_gmap_keys(m, line, column);
        for (int64_t i = 0; i < keys.len; i++) {
            unsigned char *slot = ae_alloc((size_t)m->value_size, line, column);
            memset(slot, 0, (size_t)m->value_size);
            (void)ae_gmap_get_copy(m, AE_VIEW(keys.data[i]), slot, line, column);
            ae_gvec_push(&out, slot, line, column);
            ae_free(slot);
        }
        ae_strvec_release(&keys);
    }
    return out;
}
static void ae_gmap_release(ae_gmap *m) {
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        if (!m->key_i64) ae_str_release(&ae_gmap_skeys(m)[i]);
        if (m->drop_value) m->drop_value(ae_gmap_slot_value(m, i));
    }
    ae_free(m->keys);
    ae_free(m->values);
    ae_free(m->states);
    m->keys = NULL;
    m->values = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static void ae_gmap_copy_copy(void *dst, const void *src, size_t line, size_t column) {
    const ae_gmap *from = src;
    ae_gmap *to = dst;
    *to = ae_gmap_new_ex(from->value_size, from->drop_value, from->copy_value, from->key_i64, line, column);
    for (int64_t i = 0; i < from->cap; i++) {
        if (from->states[i] != AE_MAP_FULL) continue;
        unsigned char *slot = ae_alloc((size_t)from->value_size, line, column);
        memset(slot, 0, (size_t)from->value_size);
        if (from->copy_value) from->copy_value(slot, ae_gmap_slot_value_const(from, i), line, column);
        else memcpy(slot, ae_gmap_slot_value_const(from, i), (size_t)from->value_size);
        if (from->key_i64) ae_gmap_iput(to, ae_gmap_ikeys_const(from)[i], slot, line, column);
        else ae_gmap_put(to, AE_VIEW(ae_gmap_skeys_const(from)[i]), slot, line, column);
        ae_free(slot);
    }
}
static void ae_gmap_forfeit(ae_gmap *m) {
    m->keys = NULL;
    m->values = NULL;
    m->states = NULL;
    m->cap = -1;
    m->len = 0;
    m->used = 0;
}
// Copy-element vector clone: the destination owns a fresh buffer.
static void ae_gvec_copy_copy(void *dst, const void *src, size_t line, size_t column) {
    const ae_gvec *from = src;
    ae_gvec *to = dst;
    *to = ae_gvec_new(from->elem_size, from->drop, line, column);
    for (int64_t i = 0; i < from->len; i++) {
        ae_gvec_push(to, ae_gvec_at(from, i, line, column), line, column);
    }
}
// Nested Copy-element vector clone: each inner header owns a fresh buffer.
static void ae_gvec_copy_vecs(void *dst, const void *src, size_t line, size_t column) {
    const ae_gvec *from = src;
    ae_gvec *to = dst;
    *to = ae_gvec_new(from->elem_size, from->drop, line, column);
    for (int64_t i = 0; i < from->len; i++) {
        ae_gvec cloned;
        ae_gvec_copy_copy(&cloned, ae_gvec_at(from, i, line, column), line, column);
        ae_gvec_push(to, &cloned, line, column);
    }
}
static void ae_gvec_copy_strvecs(void *dst, const void *src, size_t line, size_t column) {
    const ae_gvec *from = src;
    ae_gvec *to = dst;
    *to = ae_gvec_new(from->elem_size, from->drop, line, column);
    for (int64_t i = 0; i < from->len; i++) {
        ae_strvec cloned;
        ae_strvec_copy_copy(&cloned, ae_gvec_at(from, i, line, column), line, column);
        ae_gvec_push(to, &cloned, line, column);
    }
}
// unit: -

// unit: -
