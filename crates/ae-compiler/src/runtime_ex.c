// Fallible built-ins and platform helpers that name prelude enum types.
// Included after the enum layouts, so ae_e0..ae_e3 exist here.
// Invariant (checked by the emitter): the prelude registers exactly
//   0 ReadResult{Ok(string), Err(string)}
//   1 WriteResult{Ok(i64), Err(string)}
//   2 IntResult{Ok(i64), Err(string)}
//   3 DirResult{Ok(vec[string]), Err(string)}
// with Ok at variant index 0 and Err at index 1.

#include <errno.h>
#include <math.h>
#ifndef _WIN32
#include <dlfcn.h>
#include <fcntl.h>
#include <sys/ioctl.h>
#include <poll.h>
#include <sys/file.h>
#include <threads.h>
#include <unistd.h>
#endif

static int64_t ae_term_cols(size_t line, size_t column) { /* win32-header */
    (void)line;
    (void)column;
#ifdef _WIN32
    void *output = GetStdHandle((unsigned long)-11);
    CONSOLE_SCREEN_BUFFER_INFO info;
    if (!GetConsoleScreenBufferInfo(output, &info)) return 0;
    const int width = (int)info.srWindow.Right - (int)info.srWindow.Left + 1;
    return width > 0 ? (int64_t)width : 0;
#else
    struct winsize ws;
    if (ioctl(1, TIOCGWINSZ, &ws) != 0) return 0;
    return (int64_t)ws.ws_col;
#endif
}

static int64_t ae_term_rows(size_t line, size_t column) { /* win32-header */
    (void)line;
    (void)column;
#ifdef _WIN32
    void *output = GetStdHandle((unsigned long)-11);
    CONSOLE_SCREEN_BUFFER_INFO info;
    if (!GetConsoleScreenBufferInfo(output, &info)) return 0;
    const int height = (int)info.srWindow.Bottom - (int)info.srWindow.Top + 1;
    return height > 0 ? (int64_t)height : 0;
#else
    struct winsize ws;
    if (ioctl(1, TIOCGWINSZ, &ws) != 0) return 0;
    return (int64_t)ws.ws_row;
#endif
}

#ifndef _WIN32
#include <signal.h>
static volatile sig_atomic_t ae_term_sigwinch_flag = 0;
static int ae_term_sigwinch_installed = 0;
static void ae_term_on_sigwinch(int sig) {
    (void)sig;
    ae_term_sigwinch_flag = 1;
}
#endif

int64_t ae_term_resize_pending_ffi(void) {
#ifndef _WIN32
    if (!ae_term_sigwinch_installed) {
        struct sigaction sa;
        memset(&sa, 0, sizeof sa);
        sa.sa_handler = ae_term_on_sigwinch;
        sa.sa_flags = SA_RESTART;
        sigaction(SIGWINCH, &sa, NULL);
        ae_term_sigwinch_installed = 1;
    }
    if (ae_term_sigwinch_flag) {
        ae_term_sigwinch_flag = 0;
        return 1;
    }
#endif
    return 0;
}

// unit: ae_term_raw_active
// ---- legacy terminal raw mode -------------------------------------------
// The pure runtime owns the same surface in core.c. The legacy prefix needs
// it for `std/std/term_input.ae`: a scoped raw-mode guard and timed key reads
// over a console or a redirected pipe.
#ifndef _WIN32
#include <termios.h>
#include <sys/select.h>
#endif

static ae_string ae_legacy_empty_string(size_t line, size_t column);

#if defined(__GNUC__) || defined(__clang__)
#define AE_LEGACY_TERM_UNUSED __attribute__((unused))
#else
#define AE_LEGACY_TERM_UNUSED
#endif
#ifdef _WIN32
static unsigned long ae_term_saved_mode AE_LEGACY_TERM_UNUSED = 0;
static unsigned long ae_term_saved_out_mode AE_LEGACY_TERM_UNUSED = 0;
static int ae_term_saved_in_valid AE_LEGACY_TERM_UNUSED = 0;
static int ae_term_saved_out_valid AE_LEGACY_TERM_UNUSED = 0;
static volatile int ae_term_raw_active AE_LEGACY_TERM_UNUSED = 0;
#else
static struct termios ae_term_saved_termios AE_LEGACY_TERM_UNUSED;
static const int ae_term_signals[] AE_LEGACY_TERM_UNUSED = { SIGINT, SIGTERM, SIGHUP, SIGQUIT };
static struct sigaction ae_term_previous_actions[4] AE_LEGACY_TERM_UNUSED;
static unsigned char ae_term_signal_installed[4] AE_LEGACY_TERM_UNUSED;
static volatile sig_atomic_t ae_term_raw_active AE_LEGACY_TERM_UNUSED = 0;
#endif
static int ae_term_guard_installed AE_LEGACY_TERM_UNUSED = 0;

static void ae_term_restore_modes(void) { /* win32-header */
#ifdef _WIN32
    if (!ae_term_raw_active) return;
    if (ae_term_saved_in_valid) {
        void *input = GetStdHandle((unsigned long)-10);
        (void)SetConsoleMode(input, ae_term_saved_mode);
    }
    if (ae_term_saved_out_valid) {
        void *output = GetStdHandle((unsigned long)-11);
        (void)SetConsoleMode(output, ae_term_saved_out_mode);
    }
    ae_term_saved_in_valid = 0;
    ae_term_saved_out_valid = 0;
    ae_term_raw_active = 0;
#else
    if (!ae_term_raw_active) return;
    (void)tcsetattr(0, TCSANOW, &ae_term_saved_termios);
    ae_term_raw_active = 0;
#endif
}

static void ae_term_restore_atexit(void) {
    ae_term_restore_modes();
}

#ifdef _WIN32
static int __stdcall ae_term_console_ctrl(unsigned long control_type) {
    (void)control_type;
    ae_term_restore_modes();
    return 0;
}
#else
static void ae_term_restore_signal_handlers(void) {
    for (int i = 0; i < 4; i++) {
        if (ae_term_signal_installed[i]) {
            (void)sigaction(ae_term_signals[i], &ae_term_previous_actions[i], NULL);
            ae_term_signal_installed[i] = 0;
        }
    }
}

static void ae_term_termination_handler(int sig) {
    ae_term_restore_modes();
    for (int i = 0; i < 4; i++) {
        if (ae_term_signals[i] == sig && ae_term_signal_installed[i]) {
            (void)sigaction(sig, &ae_term_previous_actions[i], NULL);
            ae_term_signal_installed[i] = 0;
            break;
        }
    }
    sigset_t unblock;
    sigemptyset(&unblock);
    sigaddset(&unblock, sig);
    (void)sigprocmask(SIG_UNBLOCK, &unblock, NULL);
    raise(sig);
    _Exit(128 + sig);
}

static void ae_term_install_signal_handlers(void) {
    for (int i = 0; i < 4; i++) {
        if (ae_term_signal_installed[i]) continue;
        struct sigaction previous;
        if (sigaction(ae_term_signals[i], NULL, &previous) != 0) continue;
        if (previous.sa_handler == SIG_IGN) {
            ae_term_previous_actions[i] = previous;
            continue;
        }
        struct sigaction action;
        memset(&action, 0, sizeof action);
        action.sa_handler = ae_term_termination_handler;
        sigemptyset(&action.sa_mask);
        if (sigaction(ae_term_signals[i], &action, &ae_term_previous_actions[i]) == 0) {
            ae_term_signal_installed[i] = 1;
        }
    }
}
#endif

static void ae_term_ensure_guards(void) {
    if (ae_term_guard_installed) return;
    ae_term_guard_installed = 1;
    atexit(ae_term_restore_atexit);
#ifdef _WIN32
    (void)SetConsoleCtrlHandler(ae_term_console_ctrl, 1);
#else
    ae_term_install_signal_handlers();
#endif
}

static int64_t ae_term_raw_on(size_t line, size_t column) { /* win32-header */
    (void)line;
    (void)column;
#ifdef _WIN32
    void *input = GetStdHandle((unsigned long)-10);
    unsigned long mode = 0;
    if (!GetConsoleMode(input, &mode)) return 0;
    const int was_active = ae_term_raw_active != 0;
    if (!was_active) {
        ae_term_saved_mode = mode;
        ae_term_saved_in_valid = 1;
    }
    ae_term_ensure_guards();
    if (!was_active) ae_term_raw_active = 1;
    unsigned long raw = (mode | 0x0008u | 0x0080u | 0x0200u)
        & ~(0x0001u | 0x0002u | 0x0004u | 0x0040u);
    if (!SetConsoleMode(input, raw)) {
        if (!was_active) ae_term_raw_active = 0;
        return 0;
    }
    void *output = GetStdHandle((unsigned long)-11);
    unsigned long out_mode = 0;
    if (GetConsoleMode(output, &out_mode)) {
        if (!was_active) {
            ae_term_saved_out_mode = out_mode;
            ae_term_saved_out_valid = 1;
        }
        (void)SetConsoleMode(output, out_mode | 0x0004u);
    }
    return 1;
#else
    struct termios saved;
    if (tcgetattr(0, &saved) != 0) return 0;
    const int was_active = ae_term_raw_active != 0;
    if (!was_active) ae_term_saved_termios = saved;
    ae_term_ensure_guards();
    if (!was_active) ae_term_raw_active = 1;
    struct termios raw = saved;
    raw.c_iflag &= (tcflag_t)~(BRKINT | ICRNL | INPCK | ISTRIP | IXON);
    raw.c_oflag &= (tcflag_t)~OPOST;
    raw.c_cflag |= (tcflag_t)CS8;
    raw.c_lflag &= (tcflag_t)~(ECHO | ECHONL | ICANON | IEXTEN | ISIG);
    raw.c_cc[VMIN] = 1;
    raw.c_cc[VTIME] = 0;
    if (tcsetattr(0, TCSANOW, &raw) != 0) {
        if (!was_active) ae_term_raw_active = 0;
        return 0;
    }
    return 1;
#endif
}

static int64_t ae_term_raw_off(size_t line, size_t column) {
    (void)line;
    (void)column;
    if (!ae_term_raw_active) return 0;
    ae_term_restore_modes();
#ifndef _WIN32
    ae_term_restore_signal_handlers();
#endif
    return 1;
}

static ae_string ae_term_read_key(int64_t timeout_ms, size_t line, size_t column) { /* win32-header */
    char buffer[64];
#ifdef _WIN32
    extern int PeekNamedPipe(void *pipe, void *buffer, unsigned long size,
                             unsigned long *read, unsigned long *available,
                             unsigned long *left);
    extern void Sleep(unsigned long ms);
    extern unsigned long long GetTickCount64(void);
    void *input = GetStdHandle((unsigned long)-10);
    if (!input || input == (void *)(uintptr_t)-1) return ae_legacy_empty_string(line, column);
    unsigned long mode = 0;
    if (GetConsoleMode(input, &mode)) {
        const unsigned long wait = timeout_ms < 0 ? 0xFFFFFFFFu
            : timeout_ms >= 0xFFFFFFFE ? 0xFFFFFFFEu : (unsigned long)timeout_ms;
        if (WaitForSingleObject(input, wait) != 0) return ae_legacy_empty_string(line, column);
        unsigned long got = 0;
        if (!ReadFile(input, buffer, (unsigned long)sizeof buffer, &got, NULL) || got == 0) {
            return ae_legacy_empty_string(line, column);
        }
        char *out = ae_alloc_try((size_t)got);
        if (!out) ae_fail("out of memory", line, column);
        memcpy(out, buffer, (size_t)got);
        ae_string result = { out, (int64_t)got };
        return result;
    }
    const unsigned long long started = GetTickCount64();
    for (;;) {
        unsigned long available = 0;
        if (!PeekNamedPipe(input, NULL, 0, NULL, &available, NULL)) {
            return ae_legacy_empty_string(line, column);
        }
        if (available > 0) {
            unsigned long request = available < (unsigned long)sizeof buffer
                ? available : (unsigned long)sizeof buffer;
            unsigned long got = 0;
            if (!ReadFile(input, buffer, request, &got, NULL) || got == 0) {
                return ae_legacy_empty_string(line, column);
            }
            char *out = ae_alloc_try((size_t)got);
            if (!out) ae_fail("out of memory", line, column);
            memcpy(out, buffer, (size_t)got);
            ae_string result = { out, (int64_t)got };
            return result;
        }
        if (timeout_ms == 0) return ae_legacy_empty_string(line, column);
        unsigned long pause_ms = 10;
        if (timeout_ms > 0) {
            const unsigned long long elapsed = GetTickCount64() - started;
            if (elapsed >= (unsigned long long)timeout_ms) return ae_legacy_empty_string(line, column);
            const unsigned long long remaining = (unsigned long long)timeout_ms - elapsed;
            if (remaining < (unsigned long long)pause_ms) pause_ms = (unsigned long)remaining;
        }
        Sleep(pause_ms);
    }
#else
    fd_set set;
    FD_ZERO(&set);
    FD_SET(0, &set);
    struct timeval limit;
    struct timeval *limit_ptr = NULL;
    if (timeout_ms >= 0) {
        limit.tv_sec = (time_t)(timeout_ms / 1000);
        limit.tv_usec = (suseconds_t)((timeout_ms % 1000) * 1000);
        limit_ptr = &limit;
    }
    if (select(1, &set, NULL, NULL, limit_ptr) <= 0) return ae_legacy_empty_string(line, column);
    const ssize_t got = read(0, buffer, sizeof buffer);
    if (got <= 0) return ae_legacy_empty_string(line, column);
    char *out = ae_alloc_try((size_t)got);
    if (!out) ae_fail("out of memory", line, column);
    memcpy(out, buffer, (size_t)got);
    ae_string result = { out, (int64_t)got };
    return result;
#endif
}
// unit: -

// min/max for f64 (ADR-64): implemented in the runtime, not libm, so the
// result is bit-identical on every platform. NaN is ignored: one NaN operand
// yields the other, two NaNs yield NaN. The ±0.0 tie follows the IEEE
// totalOrder (−0.0 below +0.0), so min(-0.0, 0.0) is always −0.0 and the
// printed text is portable — libm's fmin leaves that case unspecified.
// A non-static helper the extern "C" corpus test links against (M2.12
// slice 4): the declaration's prototype makes the pruner keep it, and the
// call exercises the whole declare -> unsafe call -> link -> run path on
// both platforms without depending on any libc signature.
int64_t ae_extern_probe(int64_t v) {
    return v * 2 + 1;
}
// M7.1.04: the callback probe. The host passes a function pointer and a
// value; the callee invokes the callback once. Only non-capturing closures
// convert to `fn(..)`, so there is no environment to outlive the call.
// The callback registry slot is always emitted (one pointer, no allocator):
// register stores a non-capturing closure's function pointer, invoke calls
// it, unregister clears it. Only `fn(..)` values reach these functions, and
// only non-capturing closures convert to `fn(..)`, so the callee can never
// hold an environment past the call.
static int64_t (*ae_callback_slot)(int64_t) = NULL;
// unit: ae_callback_probe
int64_t ae_callback_probe(int64_t (*callback)(int64_t), int64_t value) {
    return callback(value);
}
// unit: -

// ---- legacy platform primitives shared by the std Pi foundation -----------
// The pure backend owns these next to its generated runtime. The legacy prefix
// is emitted before user layouts, so this extension repeats the same surface
// with the legacy ae_string/ae_strview ABI.

// unit: ae_io_message
static ae_string ae_io_message(int code, size_t line, size_t column);
// unit: -
// unit: ae_status_message
static ae_string ae_status_message(const char *what, unsigned long code, size_t line, size_t column);
// unit: -
// unit: ae_mono_ms
static int64_t ae_mono_ms(void);
// unit: -

static ae_string ae_legacy_empty_string(size_t line, size_t column) {
    return ae_str_from("", line, column);
}

static char *ae_legacy_try_cstring(ae_strview text) {
    char *out = ae_alloc_try((size_t)text.len + 1u);
    if (!out) return NULL;
    if (text.len > 0) memcpy(out, text.ptr, (size_t)text.len);
    out[text.len] = 0;
    return out;
}

static AE_READ_RESULT ae_try_real_path(const char *path, size_t line, size_t column) { /* win32-header */
#ifndef _WIN32
    errno = 0;
    char *resolved = realpath(path, NULL);
    if (!resolved) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_io_message(errno, line, column) } } };
        return out;
    }
    const int64_t length = (int64_t)strlen(resolved);
    ae_string text = ae_str_from_len(resolved, length, line, column);
    free(resolved);
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { text } } };
    return out;
#else
    wchar_t *wide = ae_widen(path);
    if (!wide) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("invalid path", line, column) } } };
        return out;
    }
    HANDLE handle = CreateFileW(wide, 0x80000000ul, 0x7ul, NULL, 3ul, 0x02000000ul, NULL);
    ae_free(wide);
    if (handle == INVALID_HANDLE_VALUE) {
        const unsigned long code = GetLastError();
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_status_message("cannot resolve path", code, line, column) } } };
        return out;
    }
    unsigned long capacity = GetFinalPathNameByHandleW(handle, NULL, 0, 0);
    if (capacity == 0 || capacity >= 1048576ul) {
        const unsigned long code = GetLastError();
        CloseHandle(handle);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_status_message("cannot resolve path", code, line, column) } } };
        return out;
    }
    wchar_t *resolved = ae_alloc_try(((size_t)capacity + 1u) * sizeof(wchar_t));
    if (!resolved) {
        CloseHandle(handle);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
        return out;
    }
    const unsigned long length = GetFinalPathNameByHandleW(handle, resolved, capacity + 1u, 0);
    const unsigned long failure = length == 0 ? GetLastError() : 0;
    CloseHandle(handle);
    if (length == 0 || length > capacity) {
        ae_free(resolved);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_status_message("cannot resolve path", failure, line, column) } } };
        return out;
    }
    unsigned long start = 0;
    if (length >= 4 && resolved[0] == L'\\' && resolved[1] == L'\\' && resolved[2] == L'?' && resolved[3] == L'\\') start = 4;
    const int bytes = WideCharToMultiByte(CP_UTF8, 0, resolved + start, (int)(length - start), NULL, 0, NULL, NULL);
    char *narrow = bytes > 0 ? ae_alloc_try((size_t)bytes + 1u) : NULL;
    if (bytes <= 0 || !narrow) {
        ae_free(resolved);
        if (!narrow && bytes > 0) {
            AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
            return out;
        }
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_status_message("cannot resolve path", GetLastError(), line, column) } } };
        return out;
    }
    WideCharToMultiByte(CP_UTF8, 0, resolved + start, (int)(length - start), narrow, bytes, NULL, NULL);
    narrow[bytes] = 0;
    ae_free(resolved);
    ae_string text = { narrow, (int64_t)bytes };
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { text } } };
    return out;
#endif
}

// Advisory whole-file locks. Each held lock owns a separate descriptor or
// handle, so two locks conflict even inside one process. The returned handle
// carries a slot generation; stale handles cannot release a reused slot.
typedef struct ae_legacy_lock_slot {
    int used;
    uint64_t generation;
    int64_t fd;
} ae_legacy_lock_slot;

#define AE_LEGACY_LOCK_MAX_SLOTS 32
#if defined(__GNUC__) || defined(__clang__)
#define AE_LEGACY_LOCK_UNUSED __attribute__((unused))
#else
#define AE_LEGACY_LOCK_UNUSED
#endif
static ae_legacy_lock_slot ae_legacy_lock_slots[AE_LEGACY_LOCK_MAX_SLOTS] AE_LEGACY_LOCK_UNUSED;
static atomic_flag ae_legacy_lock_table_flag AE_LEGACY_LOCK_UNUSED = ATOMIC_FLAG_INIT;

static void ae_legacy_lock_table_acquire(void) {
    while (atomic_flag_test_and_set_explicit(&ae_legacy_lock_table_flag, memory_order_acquire)) {
    }
}

static void ae_legacy_lock_table_release(void) {
    atomic_flag_clear_explicit(&ae_legacy_lock_table_flag, memory_order_release);
}

static int ae_legacy_lock_reserve(uint64_t *generation) {
    ae_legacy_lock_table_acquire();
    int found = -1;
    for (int i = 0; i < AE_LEGACY_LOCK_MAX_SLOTS; i++) {
        if (ae_legacy_lock_slots[i].used == 0) {
            found = i;
            ae_legacy_lock_slots[i].used = 2;
            ae_legacy_lock_slots[i].generation += 1u;
            ae_legacy_lock_slots[i].fd = 0;
            *generation = ae_legacy_lock_slots[i].generation;
            break;
        }
    }
    ae_legacy_lock_table_release();
    return found;
}

static void ae_legacy_lock_abort_reservation(int index) {
    ae_legacy_lock_table_acquire();
    ae_legacy_lock_slots[index].used = 0;
    ae_legacy_lock_slots[index].fd = 0;
    ae_legacy_lock_table_release();
}

static int64_t ae_legacy_lock_commit(int index, uint64_t generation, int64_t fd) {
    ae_legacy_lock_table_acquire();
    ae_legacy_lock_slots[index].used = 1;
    ae_legacy_lock_slots[index].fd = fd;
    ae_legacy_lock_table_release();
    return (int64_t)((generation << 16) | (uint64_t)(index + 1));
}

static int64_t ae_lock_file(ae_strview path, int64_t exclusive, int64_t wait, size_t line, size_t column) { /* win32-header */
    (void)line;
    (void)column;
    uint64_t generation = 0;
    const int index = ae_legacy_lock_reserve(&generation);
    if (index < 0) return -3;
#ifndef _WIN32
    char *narrow = ae_legacy_try_cstring(path);
    if (!narrow) {
        ae_legacy_lock_abort_reservation(index);
        return -1;
    }
    const int fd = exclusive != 0 ? open(narrow, O_RDWR | O_CREAT, 0666) : open(narrow, O_RDONLY);
    ae_free(narrow);
    if (fd < 0) {
        ae_legacy_lock_abort_reservation(index);
        return -1;
    }
    int operation = exclusive != 0 ? LOCK_EX : LOCK_SH;
    if (wait == 0) operation |= LOCK_NB;
    int locked = -1;
    do {
        locked = flock(fd, operation);
    } while (locked != 0 && errno == EINTR);
    if (locked != 0) {
        const int failure = errno;
        close(fd);
        ae_legacy_lock_abort_reservation(index);
        return wait == 0 && (failure == EWOULDBLOCK || failure == EAGAIN) ? -2 : -1;
    }
    return ae_legacy_lock_commit(index, generation, fd);
#else
    char *narrow = ae_legacy_try_cstring(path);
    if (!narrow) {
        ae_legacy_lock_abort_reservation(index);
        return -1;
    }
    wchar_t *wide = ae_widen(narrow);
    ae_free(narrow);
    if (!wide) {
        ae_legacy_lock_abort_reservation(index);
        return -1;
    }
    const unsigned long access = exclusive != 0 ? 0xC0000000ul : 0x80000000ul;
    const unsigned long disposition = exclusive != 0 ? 4ul : 3ul;
    HANDLE handle = CreateFileW(wide, access, 0x3ul, NULL, disposition, 0ul, NULL);
    ae_free(wide);
    if (handle == INVALID_HANDLE_VALUE) {
        ae_legacy_lock_abort_reservation(index);
        return -1;
    }
    OVERLAPPED overlapped;
    memset(&overlapped, 0, sizeof overlapped);
    unsigned long flags = 0;
    if (exclusive != 0) flags |= 0x2ul;
    if (wait == 0) flags |= 0x1ul;
    if (!LockFileEx(handle, flags, 0, 0xFFFFFFFFul, 0xFFFFFFFFul, &overlapped)) {
        const unsigned long failure = GetLastError();
        CloseHandle(handle);
        ae_legacy_lock_abort_reservation(index);
        return wait == 0 && failure == 33ul ? -2 : -1;
    }
    return ae_legacy_lock_commit(index, generation, (int64_t)(intptr_t)handle);
#endif
}

static int64_t ae_unlock_file(int64_t handle, size_t line, size_t column) { /* win32-header */
    (void)line;
    (void)column;
    if (handle <= 0) return 0;
    const uint64_t raw = (uint64_t)handle;
    const int index = (int)(raw & 0xFFFFu) - 1;
    if (index < 0 || index >= AE_LEGACY_LOCK_MAX_SLOTS) return 0;
    const uint64_t generation = raw >> 16;
    ae_legacy_lock_table_acquire();
    ae_legacy_lock_slot *slot = &ae_legacy_lock_slots[index];
    if (slot->used != 1 || slot->generation != generation) {
        ae_legacy_lock_table_release();
        return 0;
    }
    slot->used = 2;
    const int64_t fd = slot->fd;
    slot->fd = 0;
    ae_legacy_lock_table_release();
#ifndef _WIN32
    (void)flock((int)fd, LOCK_UN);
    close((int)fd);
#else
    HANDLE handle_ptr = (HANDLE)(intptr_t)fd;
    OVERLAPPED overlapped;
    memset(&overlapped, 0, sizeof overlapped);
    (void)UnlockFileEx(handle_ptr, 0, 0xFFFFFFFFul, 0xFFFFFFFFul, &overlapped);
    CloseHandle(handle_ptr);
#endif
    ae_legacy_lock_table_acquire();
    slot->used = 0;
    slot->fd = 0;
    ae_legacy_lock_table_release();
    return 1;
}
// unit: ae_callback_register
int64_t ae_callback_register(int64_t (*callback)(int64_t)) {
    ae_callback_slot = callback;
    return 0;
}
// unit: -
// unit: ae_callback_invoke
int64_t ae_callback_invoke(int64_t value) {
    if (!ae_callback_slot) ae_fail("ae_callback_invoke called with no registered callback", 0, 0);
    return ae_callback_slot(value);
}
// unit: -
// unit: ae_callback_unregister
int64_t ae_callback_unregister(void) {
    ae_callback_slot = NULL;
    return 0;
}
// unit: -
// unit: ae_callback_registered
int64_t ae_callback_registered(void) {
    return ae_callback_slot != NULL;
}
// unit: -
// M7.1.03: the ownership-annotation probes. `ae_borrowed_probe` only reads
// the host's buffer (the caller keeps ownership and must release it);
// `ae_owned_probe` takes ownership of an `ae_std_alloc` buffer and releases
// it, so the caller must not touch it afterwards. Each probe is its own named
// prune unit: a program that never declares it carries neither the probe nor
// the allocator its body names (pay-as-you-go).
// unit: ae_borrowed_probe
int64_t ae_borrowed_probe(int64_t *data, int64_t len) {
    int64_t total = 0;
    for (int64_t at = 0; at < len; at++) total += data[at];
    return total;
}
// unit: -
// unit: ae_owned_probe
int64_t ae_owned_probe(int64_t *data, int64_t len) {
    int64_t total = 0;
    for (int64_t at = 0; at < len; at++) total += data[at];
    ae_free(data);
    return total;
}
// unit: -
static double ae_f64_min(double a, double b) {
    if (isnan(a)) return b;
    if (isnan(b)) return a;
    if (a == 0.0 && b == 0.0) return (signbit(a) && !signbit(b)) ? a : b;
    return a < b ? a : b;
}
static double ae_f64_max(double a, double b) {
    if (isnan(a)) return b;
    if (isnan(b)) return a;
    if (a == 0.0 && b == 0.0) return (!signbit(a) && signbit(b)) ? a : b;
    return a > b ? a : b;
}
#include <time.h>
#ifndef _WIN32
#include <dirent.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>
#else
#include <io.h>
#include <fcntl.h>
#endif

// The AE_<FAMILY>_RESULT/_OK/_ERR defines are generated from the registered
// prelude enums and emitted just before this file (P2.4); no ids live here.

static AE_STATUS_RESULT ae_status_ok(void) {
    AE_STATUS_RESULT out = { AE_STATUS_OK, { { 0 } } };
    return out;
}
static AE_STATUS_RESULT ae_status_failed(ae_string message) {
    AE_STATUS_RESULT out = { AE_STATUS_ERR, { .v1 = { message } } };
    return out;
}

static AE_READ_RESULT ae_try_read_link(const char *path, size_t line, size_t column) { /* win32-header */
#ifndef _WIN32
    size_t capacity = 256;
    for (;;) {
        char *buffer = ae_alloc_try(capacity);
        if (!buffer) {
            AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
            return out;
        }
        errno = 0;
        const ssize_t length = readlink(path, buffer, capacity);
        if (length < 0) {
            ae_free(buffer);
            AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_io_message(errno, line, column) } } };
            return out;
        }
        if ((size_t)length < capacity) {
            ae_string text = ae_str_from_len(buffer, (int64_t)length, line, column);
            ae_free(buffer);
            AE_READ_RESULT out = { AE_READ_OK, { .v0 = { text } } };
            return out;
        }
        ae_free(buffer);
        if (capacity >= 1048576u) {
            AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("symbolic link target is too long", line, column) } } };
            return out;
        }
        capacity *= 2u;
    }
#else
    wchar_t *wide = ae_widen(path);
    if (!wide) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("invalid path", line, column) } } };
        return out;
    }
    HANDLE handle = CreateFileW(wide, 0x80000000ul, 0x7ul, NULL, 3ul, 0x02200000ul, NULL);
    ae_free(wide);
    if (handle == INVALID_HANDLE_VALUE) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_status_message("cannot read symbolic link", GetLastError(), line, column) } } };
        return out;
    }
    unsigned long capacity = 16384ul;
    unsigned char *buffer = NULL;
    unsigned long got = 0;
    for (;;) {
        unsigned char *grown = (unsigned char *)realloc(buffer, capacity);
        if (!grown) {
            free(buffer);
            CloseHandle(handle);
            AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
            return out;
        }
        buffer = grown;
        got = 0;
        if (DeviceIoControl(handle, 0x000900A4ul, NULL, 0, buffer, capacity, &got, NULL)) break;
        if (GetLastError() == 234ul && capacity < 1048576ul) {
            capacity = got > capacity ? got : capacity * 2ul;
            continue;
        }
        const unsigned long failure = GetLastError();
        free(buffer);
        CloseHandle(handle);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_status_message("cannot read symbolic link", failure, line, column) } } };
        return out;
    }
    CloseHandle(handle);
    if (got < 16ul) {
        free(buffer);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("invalid symbolic link reparse data", line, column) } } };
        return out;
    }
    unsigned long tag = 0;
    memcpy(&tag, buffer, sizeof tag);
    if (tag != 0xA000000Cul && tag != 0x80000003ul) {
        free(buffer);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("not a symbolic link", line, column) } } };
        return out;
    }
    unsigned short substitute_offset = 0;
    unsigned short substitute_length = 0;
    unsigned short print_offset = 0;
    unsigned short print_length = 0;
    memcpy(&substitute_offset, buffer + 8, sizeof substitute_offset);
    memcpy(&substitute_length, buffer + 10, sizeof substitute_length);
    memcpy(&print_offset, buffer + 12, sizeof print_offset);
    memcpy(&print_length, buffer + 14, sizeof print_length);
    const size_t path_at = tag == 0xA000000Cul ? 20u : 16u;
    if (got < path_at) {
        free(buffer);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("invalid symbolic link reparse data", line, column) } } };
        return out;
    }
    const size_t text_bytes = (size_t)got - path_at;
    const size_t chosen_offset = print_length > 0 ? (size_t)print_offset : (size_t)substitute_offset;
    const size_t chosen_length = print_length > 0 ? (size_t)print_length : (size_t)substitute_length;
    if ((chosen_offset & 1u) != 0 || (chosen_length & 1u) != 0
        || chosen_offset > text_bytes || chosen_length > text_bytes - chosen_offset) {
        free(buffer);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("invalid symbolic link reparse data", line, column) } } };
        return out;
    }
    const wchar_t *text = (const wchar_t *)(buffer + path_at);
    const wchar_t *chosen = text + chosen_offset / 2u;
    const int characters = (int)(chosen_length / 2u);
    const int bytes = WideCharToMultiByte(CP_UTF8, 0, chosen, characters, NULL, 0, NULL, NULL);
    if (bytes <= 0) {
        free(buffer);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_status_message("cannot read symbolic link", GetLastError(), line, column) } } };
        return out;
    }
    char *narrow = ae_alloc_try((size_t)bytes + 1u);
    if (!narrow) {
        free(buffer);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
        return out;
    }
    WideCharToMultiByte(CP_UTF8, 0, chosen, characters, narrow, bytes, NULL, NULL);
    narrow[bytes] = 0;
    free(buffer);
    ae_string text_out = ae_str_from_len(narrow, (int64_t)bytes, line, column);
    ae_free(narrow);
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { text_out } } };
    return out;
#endif
}

static AE_STATUS_RESULT ae_try_symlink(const char *target, const char *link, size_t line, size_t column) { /* win32-header */
#ifndef _WIN32
    errno = 0;
    if (symlink(target, link) != 0) return ae_status_failed(ae_io_message(errno, line, column));
    return ae_status_ok();
#else
    wchar_t *from = ae_widen(target);
    wchar_t *to = ae_widen(link);
    if (!from || !to) {
        ae_free(from);
        ae_free(to);
        return ae_status_failed(ae_str_from("invalid path", line, column));
    }
    const unsigned long attributes = GetFileAttributesW(from);
    const int target_is_directory = attributes != 0xFFFFFFFFul && (attributes & 0x10ul) != 0;
    unsigned long flags = 0x2ul | (target_is_directory ? 0x1ul : 0ul);
    unsigned char created = CreateSymbolicLinkW(to, from, flags);
    if (!created) created = CreateSymbolicLinkW(to, from, flags & ~0x2ul);
    const unsigned long failure = created ? 0ul : GetLastError();
    ae_free(from);
    ae_free(to);
    if (!created) {
        if (failure == 1314ul) return ae_status_failed(ae_str_from("symlink privilege not held", line, column));
        return ae_status_failed(ae_status_message("cannot create symbolic link", failure, line, column));
    }
    return ae_status_ok();
#endif
}

// Wall-clock time in milliseconds since the Unix epoch. File metadata reports
// whole seconds, so now_s exists to compare against it without dividing on
// every call. Both are i64: the epoch range fits comfortably, and negative
// values (before 1970) stay meaningful.
static int64_t ae_now_ms(void) { /* win32-header */
#ifdef _WIN32
    FILETIME ft;
    GetSystemTimeAsFileTime(&ft);
    const int64_t ticks = ((int64_t)ft.dwHighDateTime << 32) | (int64_t)ft.dwLowDateTime;
    // 100-nanosecond ticks since 1601 -> milliseconds since 1970.
    return ticks / 10000 - 11644473600000LL;
#else
    // timespec_get is ISO C11, so the generated file still compiles under
    // -std=c11 -pedantic-errors without defining a feature-test macro;
    // clock_gettime would need _POSIX_C_SOURCE and is hidden by strict mode.
    struct timespec ts;
    if (timespec_get(&ts, TIME_UTC) != TIME_UTC) return 0;
    return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000);
#endif
}
static int64_t ae_now_s(void) {
    const int64_t ms = ae_now_ms();
    // Floor division, so a negative timestamp still rounds consistently.
    return ms / 1000 - (ms % 1000 < 0 ? 1 : 0);
}
static inline int64_t ae_mono_ms(void) {
#ifdef _WIN32
    extern unsigned long long __stdcall GetTickCount64(void);
    return (int64_t)GetTickCount64();
#else
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) return 0;
    return (int64_t)ts.tv_sec * 1000 + (int64_t)(ts.tv_nsec / 1000000);
#endif
}

static ae_string ae_io_message(int code, size_t line, size_t column) {
    const char *text = strerror(code == 0 ? EIO : code);
    return ae_str_from(text ? text : "I/O error", line, column);
}
// Error text carrying a platform status code where strerror does not apply.
static ae_string ae_status_message(const char *what, unsigned long code, size_t line, size_t column) {
    char buffer[160];
    const int length = snprintf(buffer, sizeof buffer, "%s (status %lu)", what, code);
    if (length < 0) return ae_str_from(what, line, column);
    return ae_str_from_len(buffer, (int64_t)(length < (int)sizeof buffer ? length : (int)sizeof buffer - 1), line, column);
}

static AE_READ_RESULT ae_try_read_file(const char *path, size_t line, size_t column) {
    errno = 0;
    FILE *f = ae_fopen(path, "rb");
    if (!f) { AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_io_message(errno, line, column) } } }; return out; }
    ae_string failure = { NULL, 0 };
    if (fseek(f, 0, SEEK_END) != 0) failure = ae_io_message(errno, line, column);
    long size = failure.ptr ? -1 : ftell(f);
    if (!failure.ptr && size < 0) failure = ae_io_message(errno, line, column);
    if (!failure.ptr) rewind(f);
    char *buffer = NULL;
    if (!failure.ptr) {
        buffer = ae_alloc_try((size_t)size + 1);
        if (!buffer) failure = ae_str_from("out of memory", line, column);
    }
    if (!failure.ptr) {
        const size_t read = fread(buffer, 1, (size_t)size, f);
        if (read != (size_t)size) { ae_free(buffer); buffer = NULL; failure = ae_io_message(errno, line, column); }
    }
    fclose(f);
    if (failure.ptr) { AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { failure } } }; return out; }
    buffer[size] = 0;
    ae_string content = { buffer, (int64_t)size };
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { content } } };
    return out;
}

static AE_WRITE_RESULT ae_try_write_file(const char *path, ae_strview content, size_t line, size_t column) {
    errno = 0;
    FILE *f = ae_fopen(path, "wb");
    if (!f) { AE_WRITE_RESULT out = { AE_WRITE_ERR, { .v1 = { ae_io_message(errno, line, column) } } }; return out; }
    const size_t written = fwrite(content.ptr, 1, (size_t)content.len, f);
    const bool closed = fclose(f) == 0;
    if (!closed || written != (size_t)content.len) {
        AE_WRITE_RESULT out = { AE_WRITE_ERR, { .v1 = { ae_io_message(errno, line, column) } } };
        return out;
    }
    AE_WRITE_RESULT out = { AE_WRITE_OK, { .v0 = { (int64_t)written } } };
    return out;
}

// Appending exists as its own operation because "read, concatenate, write" is
// not the same thing: it rewrites the whole file, loses the atomicity of a
// single append, and fails on files the process may only append to.
static AE_WRITE_RESULT ae_try_append_file(const char *path, ae_strview content, size_t line, size_t column) {
    errno = 0;
    FILE *f = ae_fopen(path, "ab");
    if (!f) { AE_WRITE_RESULT out = { AE_WRITE_ERR, { .v1 = { ae_io_message(errno, line, column) } } }; return out; }
    const size_t written = fwrite(content.ptr, 1, (size_t)content.len, f);
    const bool closed = fclose(f) == 0;
    if (!closed || written != (size_t)content.len) {
        AE_WRITE_RESULT out = { AE_WRITE_ERR, { .v1 = { ae_io_message(errno, line, column) } } };
        return out;
    }
    AE_WRITE_RESULT out = { AE_WRITE_OK, { .v0 = { (int64_t)written } } };
    return out;
}

// Environment lookup. A variable that is set but empty is Ok(""), a variable
// that does not exist is Err: collapsing the two would silently turn "PATH is
// empty" into "PATH is missing".
static AE_READ_RESULT ae_try_env(const char *name, size_t line, size_t column) { /* win32-header */
    if (name[0] == 0) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("variable name is empty", line, column) } } };
        return out;
    }
#ifdef _WIN32
    wchar_t *wname = ae_widen(name);
    if (!wname) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
        return out;
    }
    // A variable whose value is empty also reports 0, so the last error is
    // cleared first: ERROR_SUCCESS afterwards means "set but empty", and only
    // ERROR_ENVVAR_NOT_FOUND means the name is absent.
    SetLastError(ERROR_SUCCESS);
    const DWORD needed = GetEnvironmentVariableW(wname, NULL, 0);
    if (needed == 0) {
        const DWORD code = GetLastError();
        ae_free(wname);
        if (code == ERROR_SUCCESS) {
            AE_READ_RESULT empty = { AE_READ_OK, { .v0 = { ae_str_from("", line, column) } } };
            return empty;
        }
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { code == ERROR_ENVVAR_NOT_FOUND ? ae_str_from("variable not set", line, column) : ae_status_message("cannot read variable", code, line, column) } } };
        return out;
    }
    wchar_t *buffer = ae_alloc_try((size_t)needed * sizeof(wchar_t));
    if (!buffer) {
        ae_free(wname);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
        return out;
    }
    SetLastError(ERROR_SUCCESS);
    const DWORD length = GetEnvironmentVariableW(wname, buffer, needed);
    const DWORD read_code = GetLastError();
    ae_free(wname);
    if (length >= needed) {
        ae_free(buffer);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("variable changed while reading", line, column) } } };
        return out;
    }
    if (length == 0 && read_code != ERROR_SUCCESS) {
        ae_free(buffer);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_status_message("cannot read variable", read_code, line, column) } } };
        return out;
    }
    // An empty value is a successful read of zero characters: narrow() rejects
    // a zero length, so build the empty string directly.
    ae_string value = length == 0 ? ae_str_from("", line, column) : (ae_string){ NULL, 0 };
    if (length > 0) {
        char *utf8 = ae_narrow(buffer, (int)length);
        if (!utf8) {
            ae_free(buffer);
            AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
            return out;
        }
        value = ae_str_from(utf8, line, column);
        ae_free(utf8);
    }
    ae_free(buffer);
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { value } } };
    return out;
#else
    (void)line; (void)column;
    const char *value = getenv(name);
    if (!value) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("variable not set", line, column) } } };
        return out;
    }
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { ae_str_from(value, line, column) } } };
    return out;
#endif
}

// Everything on standard input, read as bytes. Windows starts in text mode,
// which would turn CRLF into LF and make the byte count differ between
// platforms, so the descriptor is switched to binary first. The buffer grows by
// doubling; a fully read pipe returns however much arrived, which is not an
// error -- "no input" and "failed to read input" must stay distinguishable.
static AE_READ_RESULT ae_try_read_stdin(size_t line, size_t column) {
#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY);
#endif
    size_t capacity = 8192;
    size_t length = 0;
    char *buffer = ae_alloc_try(capacity);
    if (!buffer) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
        return out;
    }
    errno = 0;
    for (;;) {
        if (length == capacity) {
            if (capacity > ((size_t)-1) / 2) {
                ae_free(buffer);
                AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("input too large", line, column) } } };
                return out;
            }
            char *grown = ae_alloc_try(capacity * 2);
            if (!grown) {
                ae_free(buffer);
                AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
                return out;
            }
            memcpy(grown, buffer, length);
            ae_free(buffer);
            buffer = grown;
            capacity = capacity * 2;
        }
        const size_t got = fread(buffer + length, 1, capacity - length, stdin);
        length = length + got;
        if (got == 0) break;
    }
    if (ferror(stdin)) {
        const int code = errno;
        ae_free(buffer);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_io_message(code, line, column) } } };
        return out;
    }
    ae_string text = ae_str_from_len(buffer, (int64_t)length, line, column);
    ae_free(buffer);
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { text } } };
    return out;
}

// One line of standard input without the terminator. EOF before any byte is
// the Err("end of input") that ends a prompt loop; an empty line is Ok("").
static AE_READ_RESULT ae_try_read_line(size_t line, size_t column) {
#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY);
#endif
    size_t capacity = 256;
    size_t length = 0;
    char *buffer = ae_alloc_try(capacity);
    if (!buffer) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
        return out;
    }
    bool saw_any = false;
    errno = 0;
    for (;;) {
        if (length + 1 == capacity) {
            if (capacity > ((size_t)-1) / 2) {
                ae_free(buffer);
                AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("input too large", line, column) } } };
                return out;
            }
            char *grown = ae_alloc_try(capacity * 2);
            if (!grown) {
                ae_free(buffer);
                AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
                return out;
            }
            memcpy(grown, buffer, length);
            ae_free(buffer);
            buffer = grown;
            capacity = capacity * 2;
        }
        const int ch = fgetc(stdin);
        if (ch == EOF) {
            if (ferror(stdin)) {
                const int code = errno;
                ae_free(buffer);
                AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_io_message(code, line, column) } } };
                return out;
            }
            if (!saw_any) {
                ae_free(buffer);
                AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("end of input", line, column) } } };
                return out;
            }
            break;
        }
        saw_any = true;
        if (ch == '\n') break;
        buffer[length++] = (char)ch;
    }
    if (length > 0 && buffer[length - 1] == '\r') length--;
    ae_string text = ae_str_from_len(buffer, (int64_t)length, line, column);
    ae_free(buffer);
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { text } } };
    return out;
}

// Current working directory, in the same `/`-separated form the rest of the
// language uses for paths.
static AE_READ_RESULT ae_try_cwd(size_t line, size_t column) { /* win32-header */
#ifdef _WIN32
    const DWORD needed = GetCurrentDirectoryW(0, NULL);
    if (needed == 0) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_status_message("cannot read working directory", (unsigned long)GetLastError(), line, column) } } };
        return out;
    }
    wchar_t *buffer = ae_alloc_try((size_t)needed * sizeof(wchar_t));
    if (!buffer) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
        return out;
    }
    const DWORD length = GetCurrentDirectoryW(needed, buffer);
    if (length == 0 || length >= needed) {
        ae_free(buffer);
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_status_message("cannot read working directory", (unsigned long)GetLastError(), line, column) } } };
        return out;
    }
    char *utf8 = ae_narrow(buffer, (int)length);
    ae_free(buffer);
    if (!utf8) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
        return out;
    }
    ae_string raw = ae_str_from(utf8, line, column);
    ae_free(utf8);
    // Unify separators so path_join and friends see one form.
    for (int64_t i = 0; i < raw.len; i++) if (raw.ptr[i] == '\\') raw.ptr[i] = '/';
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { raw } } };
    return out;
#else
    size_t capacity = 256;
    char *buffer = ae_alloc_try(capacity);
    if (!buffer) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
        return out;
    }
    while (!getcwd(buffer, capacity)) {
        if (errno != ERANGE || capacity > ((size_t)-1) / 2) {
            const int code = errno;
            ae_free(buffer);
            AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_io_message(code, line, column) } } };
            return out;
        }
        char *grown = ae_alloc_try(capacity * 2);
        if (!grown) {
            ae_free(buffer);
            AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
            return out;
        }
        ae_free(buffer);
        buffer = grown;
        capacity = capacity * 2;
    }
    ae_string text = ae_str_from(buffer, line, column);
    ae_free(buffer);
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { text } } };
    return out;
#endif
}

// Byte offset of the first match, or an Err value when there is none. The
// views carry explicit lengths, so embedded NUL bytes are searched as well —
// strstr() would stop at the first one. memchr() is the platform's optimized
// byte scan; the success path allocates nothing, and the failure path only
// allocates the error string the result enum already owns.
static AE_INT_RESULT ae_find(ae_strview haystack, ae_strview needle, size_t line, size_t column) {
    if (needle.len <= 0) {
        AE_INT_RESULT out = { AE_INT_OK, { .v0 = { 0 } } };
        return out;
    }
    const int64_t last = haystack.len - needle.len;
    for (int64_t at = 0; at <= last; ) {
        const char *hit = memchr(haystack.ptr + at, needle.ptr[0], (size_t)(last - at + 1));
        if (!hit) break;
        at = (int64_t)(hit - haystack.ptr);
        if (needle.len == 1 || memcmp(hit, needle.ptr, (size_t)needle.len) == 0) {
            AE_INT_RESULT out = { AE_INT_OK, { .v0 = { at } } };
            return out;
        }
        at++;
    }
    AE_INT_RESULT bad = { AE_INT_ERR, { .v1 = { ae_str_from("substring not found", line, column) } } };
    return bad;
}

// Strict integer parsing: optional sign, ASCII digits only, whole string, and
// no wrap-around. Anything else is an error value, never a silent default.
static AE_INT_RESULT ae_parse_int(ae_strview text, size_t line, size_t column) {
    int64_t at = 0;
    bool negative = false;
    if (text.len > 0 && (text.ptr[0] == '-' || text.ptr[0] == '+')) { negative = text.ptr[0] == '-'; at = 1; }
    if (at >= text.len) {
        AE_INT_RESULT bad = { AE_INT_ERR, { .v1 = { ae_str_from("empty or sign-only integer", line, column) } } };
        return bad;
    }
    uint64_t magnitude = 0;
    const uint64_t limit = negative ? (uint64_t)INT64_MAX + 1u : (uint64_t)INT64_MAX;
    for (; at < text.len; at++) {
        const char c = text.ptr[at];
        if (c < '0' || c > '9') {
            AE_INT_RESULT bad = { AE_INT_ERR, { .v1 = { ae_str_from("not a base-10 integer", line, column) } } };
            return bad;
        }
        const uint64_t digit = (uint64_t)(c - '0');
        if (magnitude > (limit - digit) / 10u) {
            AE_INT_RESULT bad = { AE_INT_ERR, { .v1 = { ae_str_from("integer out of i64 range", line, column) } } };
            return bad;
        }
        magnitude = magnitude * 10u + digit;
    }
    const int64_t value = negative ? (int64_t)(0u - magnitude) : (int64_t)magnitude;
    AE_INT_RESULT out = { AE_INT_OK, { .v0 = { value } } };
    return out;
}

// Correctly-rounded decimal f64 parse, the f64 companion to parse_int. strtod
// does the rounding (the same nearest-f64 answer Rust's `str::parse` gives);
// the whole string must be consumed and a conversion must happen, otherwise it
// is a reported failure rather than a silent partial read. No allocator is
// touched: a short stack buffer holds the NUL-terminated copy strtod needs.
static double ae_parse_f64(ae_strview text, size_t line, size_t column) {
    char buffer[512];
    if (text.len <= 0 || (size_t)text.len >= sizeof buffer) ae_fail("invalid float literal", line, column);
    memcpy(buffer, text.ptr, (size_t)text.len);
    buffer[text.len] = '\0';
    char *end = NULL;
    const double value = strtod(buffer, &end);
    if (end == buffer || *end != '\0') ae_fail("invalid float literal", line, column);
    return value;
}

static ae_string ae_to_string(int64_t value, size_t line, size_t column) {
    char buffer[24];
    const int length = snprintf(buffer, sizeof buffer, "%" PRId64, value);
    if (length < 0) ae_fail("cannot format integer", line, column);
    return ae_str_from_len(buffer, (int64_t)length, line, column);
}
static ae_string ae_to_string_u64(uint64_t value, size_t line, size_t column) {
    char buffer[24];
    const int length = snprintf(buffer, sizeof buffer, "%" PRIu64, value);
    if (length < 0) ae_fail("cannot format integer", line, column);
    return ae_str_from_len(buffer, (int64_t)length, line, column);
}
static ae_string ae_to_string_char(uint32_t value, size_t line, size_t column) {
    char buf[4];
    const size_t len = ae_utf8_encode(value, buf);
    return ae_str_from_len(buf, (int64_t)len, line, column);
}
static ae_string ae_to_string_bool(int64_t value, size_t line, size_t column) {
    if (value) { return ae_str_from_len("true", 4, line, column); }
    return ae_str_from_len("false", 5, line, column);
}

// ---- f64 text (ADR-37) ------------------------------------------------------
// One spelling on every platform. `%g` alone is not enough: UCRT writes a NaN
// as "-nan(ind)" while glibc writes "-nan", and exponent widths have differed
// between CRTs. So specials are written here, and finite values are rendered by
// the shortest precision that round-trips, choosing the shorter of fixed and
// scientific notation (ties go to fixed). This is a canonical form, not the
// shortest possible decimal: 0.1 prints as 0.1, 1.0 as 1.0, 1/3 with the 17
// digits needed to get the same bits back.
static size_t ae_f64_fixed(double value, char *out, size_t cap) {
    for (int decimals = 0; decimals <= 17; decimals++) {
        const int written = snprintf(out, cap, "%.*f", decimals, value);
        if (written < 0 || (size_t)written >= cap) return 0;
        if (strtod(out, NULL) != value) continue;
        size_t length = (size_t)written;
        char *dot = memchr(out, '.', length);
        if (dot) {
            char *end = out + length;
            // Keep one fractional digit: "1.0" reads as a float, "1." does not.
            while (end > dot + 2 && end[-1] == '0') end -= 1;
            length = (size_t)(end - out);
        }
        return length;
    }
    return 0;
}

static size_t ae_f64_scientific(double value, char *out, size_t cap) {
    for (int digits = 1; digits <= 17; digits++) {
        const int written = snprintf(out, cap, "%.*e", digits - 1, value);
        if (written < 0 || (size_t)written >= cap) return 0;
        if (strtod(out, NULL) == value) return (size_t)written;
    }
    return 0;
}

// Rewrites "1.5e-005" as "1.5e-5": lowercase marker, sign always present, and
// no leading zeros in the exponent. Both CRTs already agree on this for the
// values tested, but the language must not depend on that agreement.
static size_t ae_f64_exponent_form(char *text, size_t length) {
    char *marker = memchr(text, 'e', length);
    if (!marker) marker = memchr(text, 'E', length);
    if (!marker) return length;
    const size_t mantissa = (size_t)(marker - text);
    char sign = '+';
    size_t at = mantissa + 1;
    if (at < length && (text[at] == '+' || text[at] == '-')) { sign = text[at]; at += 1; }
    while (at < length && text[at] == '0') at += 1;
    size_t cursor = mantissa;
    text[cursor++] = 'e';
    text[cursor++] = sign;
    if (at == length) {
        text[cursor++] = '0';
    } else {
        while (at < length) text[cursor++] = text[at++];
    }
    return cursor;
}

static size_t ae_f64_text(double value, char *out, size_t cap) {
    if (isnan(value)) { memcpy(out, "nan", 3); return 3; }
    if (isinf(value)) {
        const char *text = value < 0.0 ? "-inf" : "inf";
        const size_t length = strlen(text);
        memcpy(out, text, length);
        return length;
    }
    char fixed[64];
    char scientific[64];
    // Beyond 1e17 fixed notation needs more than 64 bytes; skip it there
    // instead of truncating a value that would then fail to round-trip.
    const size_t fixed_length = (value > -1e17 && value < 1e17) ? ae_f64_fixed(value, fixed, sizeof fixed) : 0;
    const size_t scientific_length = ae_f64_scientific(value, scientific, sizeof scientific);
    char *chosen = fixed;
    size_t length = fixed_length;
    if (scientific_length > 0 && (fixed_length == 0 || scientific_length < fixed_length)) {
        chosen = scientific;
        length = scientific_length;
    }
    if (length == 0) { memcpy(out, "nan", 3); return 3; }
    length = ae_f64_exponent_form(chosen, length);
    const bool plain = !memchr(chosen, '.', length) && !memchr(chosen, 'e', length);
    memcpy(out, chosen, length);
    if (plain && length + 2 <= cap) {
        out[length++] = '.';
        out[length++] = '0';
    }
    return length;
}

static ae_string ae_f64_to_string(double value, size_t line, size_t column) {
    char buffer[96];
    const size_t length = ae_f64_text(value, buffer, sizeof buffer);
    return ae_str_from_len(buffer, (int64_t)length, line, column);
}

static void ae_f64_print(double value) {
    char buffer[96];
    const size_t length = ae_f64_text(value, buffer, sizeof buffer);
    if (!ae_emit(buffer, (int64_t)length, 1)) ae_fail("output error", 0, 0);
}

static double ae_f64_div(double a, double b, size_t line, size_t column) {
    // Same rule as integer division: zero is a reported failure, never a
    // silent infinity. Non-finite results from overflow are still IEEE values.
    if (b == 0.0) ae_fail("f64 division by zero", line, column);
    return a / b;
}
static float ae_f32_div(float a, float b, size_t line, size_t column) {
    if (b == 0.0f) ae_fail("f32 division by zero", line, column);
    return a / b;
}

static double ae_f64_from_i64(int64_t value, size_t line, size_t column) {
    // Every integer up to 2^53 is exact; beyond that the conversion would
    // round silently, so it is refused instead of approximated.
    if (value > INT64_C(9007199254740992) || value < -INT64_C(9007199254740992)) {
        ae_fail("i64 to f64 conversion would lose precision", line, column);
    }
    return (double)value;
}

static int64_t ae_f64_to_i64_trunc(double value, size_t line, size_t column) {
    // `as` truncates toward zero; non-finite and out-of-range values trap.
    if (!isfinite(value) || value < -9223372036854775808.0 || value >= 9223372036854775808.0) {
        ae_fail("float-to-integer cast out of range", line, column);
    }
    return (int64_t)value;
}
static int8_t ae_f64_to_i8_trunc(double value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -129.0 || value >= 128.0) {
        ae_fail("float-to-integer cast out of range", line, column);
    }
    return (int8_t)value;
}
static uint8_t ae_f64_to_u8_trunc(double value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -1.0 || value >= 256.0) {
        ae_fail("float-to-integer cast out of range", line, column);
    }
    return (uint8_t)(int16_t)value;
}
static int16_t ae_f64_to_i16_trunc(double value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -32769.0 || value >= 32768.0) {
        ae_fail("float-to-integer cast out of range", line, column);
    }
    return (int16_t)value;
}
static uint16_t ae_f64_to_u16_trunc(double value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -1.0 || value >= 65536.0) {
        ae_fail("float-to-integer cast out of range", line, column);
    }
    return (uint16_t)(int32_t)value;
}
static int32_t ae_f64_to_i32_trunc(double value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -2147483649.0 || value >= 2147483648.0) {
        ae_fail("float-to-integer cast out of range", line, column);
    }
    return (int32_t)value;
}
static uint32_t ae_f64_to_u32_trunc(double value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -1.0 || value >= 4294967296.0) {
        ae_fail("float-to-integer cast out of range", line, column);
    }
    return (uint32_t)(int64_t)value;
}
static intptr_t ae_f64_to_isize_trunc(double value, size_t line, size_t column) {
    if (!isfinite(value) || value < -9223372036854775808.0 || value >= 9223372036854775808.0) {
        ae_fail("float-to-integer cast out of range", line, column);
    }
    return (intptr_t)value;
}
static uint64_t ae_f64_to_u64_trunc(double value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -1.0 || value >= 18446744073709551616.0) {
        ae_fail("float-to-integer cast out of range", line, column);
    }
    if (value < 0.0) return 0;
    return (uint64_t)value;
}
static uintptr_t ae_f64_to_usize_trunc(double value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -1.0 || value >= 18446744073709551616.0) {
        ae_fail("float-to-integer cast out of range", line, column);
    }
    if (value < 0.0) return 0;
    return (uintptr_t)value;
}
static int8_t ae_f32_to_i8_trunc(float value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -129.0f || value >= 128.0f) ae_fail("float-to-integer cast out of range", line, column);
    return (int8_t)value;
}
static uint8_t ae_f32_to_u8_trunc(float value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -1.0f || value >= 256.0f) ae_fail("float-to-integer cast out of range", line, column);
    return (uint8_t)(int16_t)value;
}
static int16_t ae_f32_to_i16_trunc(float value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -32769.0f || value >= 32768.0f) ae_fail("float-to-integer cast out of range", line, column);
    return (int16_t)value;
}
static uint16_t ae_f32_to_u16_trunc(float value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -1.0f || value >= 65536.0f) ae_fail("float-to-integer cast out of range", line, column);
    return (uint16_t)(int32_t)value;
}
static int32_t ae_f32_to_i32_trunc(float value, size_t line, size_t column) {
    if (!isfinite(value) || value < -2147483648.0f || value >= 2147483648.0f) ae_fail("float-to-integer cast out of range", line, column);
    return (int32_t)value;
}
static uint32_t ae_f32_to_u32_trunc(float value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -1.0f || value >= 4294967296.0f) ae_fail("float-to-integer cast out of range", line, column);
    return (uint32_t)(int64_t)value;
}
static int64_t ae_f32_to_i64_trunc(float value, size_t line, size_t column) {
    if (!isfinite(value) || value < -9223372036854775808.0f || value >= 9223372036854775808.0f) ae_fail("float-to-integer cast out of range", line, column);
    return (int64_t)value;
}
static intptr_t ae_f32_to_isize_trunc(float value, size_t line, size_t column) {
    if (!isfinite(value) || value < -9223372036854775808.0f || value >= 9223372036854775808.0f) ae_fail("float-to-integer cast out of range", line, column);
    return (intptr_t)value;
}
static uint64_t ae_f32_to_u64_trunc(float value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -1.0f || value >= 18446744073709551616.0f) ae_fail("float-to-integer cast out of range", line, column);
    if (value < 0.0f) return 0;
    return (uint64_t)value;
}
static uintptr_t ae_f32_to_usize_trunc(float value, size_t line, size_t column) {
    if (!isfinite(value) || value <= -1.0f || value >= 18446744073709551616.0f) ae_fail("float-to-integer cast out of range", line, column);
    if (value < 0.0f) return 0;
    return (uintptr_t)value;
}

static AE_INT_RESULT ae_f64_to_i64(double value, size_t line, size_t column) {
    if (!isfinite(value)) {
        AE_INT_RESULT bad = { AE_INT_ERR, { .v1 = { ae_str_from("f64 value is not finite", line, column) } } };
        return bad;
    }
    if (value < -9223372036854775808.0 || value >= 9223372036854775808.0) {
        AE_INT_RESULT bad = { AE_INT_ERR, { .v1 = { ae_str_from("f64 value is outside the i64 range", line, column) } } };
        return bad;
    }
    const int64_t converted = (int64_t)value;
    if ((double)converted != value) {
        AE_INT_RESULT bad = { AE_INT_ERR, { .v1 = { ae_str_from("f64 value is not an exact integer", line, column) } } };
        return bad;
    }
    AE_INT_RESULT out = { AE_INT_OK, { .v0 = { converted } } };
    return out;
}

static bool ae_path_exists(const char *path, size_t line, size_t column) { /* win32-header */
    (void)line; (void)column;
#ifdef _WIN32
    wchar_t *wide = ae_widen(path);
    if (!wide) return false;
    const DWORD attributes = GetFileAttributesW(wide);
    ae_free(wide);
    return attributes != INVALID_FILE_ATTRIBUTES;
#else
    struct stat info;
    return stat(path, &info) == 0;
#endif
}

static bool ae_path_is_dir(const char *path, size_t line, size_t column) { /* win32-header */
    (void)line; (void)column;
#ifdef _WIN32
    wchar_t *wide = ae_widen(path);
    if (!wide) return false;
    const DWORD attributes = GetFileAttributesW(wide);
    ae_free(wide);
    return attributes != INVALID_FILE_ATTRIBUTES && (attributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
#else
    struct stat info;
    return stat(path, &info) == 0 && S_ISDIR(info.st_mode);
#endif
}

// Directory listing: entry names only, never "." or "..", sorted by bytes so
// repeated runs and the two platforms agree on order.
static int ae_name_compare(const void *left, const void *right) {
    const ae_string *a = left;
    const ae_string *b = right;
    const int64_t shared = a->len < b->len ? a->len : b->len;
    const int order = shared > 0 ? memcmp(a->ptr, b->ptr, (size_t)shared) : 0;
    if (order != 0) return order;
    return a->len < b->len ? -1 : (a->len > b->len ? 1 : 0);
}
// In-place orderings for owned string vectors, byte-order like keys() and
// directory listings so every sorted output is comparable across platforms.
static void ae_strvec_sort(ae_strvec *v) {
    if (v->len > 1) qsort(v->data, (size_t)v->len, sizeof(ae_string), ae_name_compare);
}
static void ae_strvec_reverse(ae_strvec *v) {
    for (int64_t i = 0, j = v->len - 1; i < j; i = i + 1, j = j - 1) {
        const ae_string swap = v->data[i];
        v->data[i] = v->data[j];
        v->data[j] = swap;
    }
}
static AE_DIR_RESULT ae_try_list_dir(const char *path, size_t line, size_t column) { /* win32-header */
    ae_strvec names = ae_strvec_new(line, column);
#ifdef _WIN32
    const size_t length = strlen(path);
    const bool separated = length > 0 && (path[length - 1] == '\\' || path[length - 1] == '/');
    char *pattern = ae_alloc_try(length + (separated ? 2 : 3));
    if (!pattern) {
        ae_strvec_release(&names);
        AE_DIR_RESULT out = { AE_DIR_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
        return out;
    }
    memcpy(pattern, path, length);
    if (!separated) pattern[length] = '\\';
    pattern[length + (separated ? 0 : 1)] = '*';
    pattern[length + (separated ? 1 : 2)] = 0;
    wchar_t *wide = ae_widen(pattern);
    ae_free(pattern);
    if (!wide) {
        ae_strvec_release(&names);
        AE_DIR_RESULT out = { AE_DIR_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
        return out;
    }
    WIN32_FIND_DATAW data;
    HANDLE walk = FindFirstFileW(wide, &data);
    ae_free(wide);
    if (walk == INVALID_HANDLE_VALUE) {
        ae_string message = ae_status_message("cannot list directory", (unsigned long)GetLastError(), line, column);
        ae_strvec_release(&names);
        AE_DIR_RESULT out = { AE_DIR_ERR, { .v1 = { message } } };
        return out;
    }
    do {
        if (wcscmp(data.cFileName, L".") == 0 || wcscmp(data.cFileName, L"..") == 0) continue;
        char *utf8 = ae_narrow(data.cFileName, (int)wcslen(data.cFileName));
        if (!utf8) {
            FindClose(walk);
            ae_strvec_release(&names);
            AE_DIR_RESULT out = { AE_DIR_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
            return out;
        }
        ae_strvec_push(&names, ae_str_from(utf8, line, column), line, column);
        ae_free(utf8);
    } while (FindNextFileW(walk, &data));
    FindClose(walk);
#else
    DIR *walk = opendir(path);
    if (!walk) {
        ae_string message = ae_io_message(errno, line, column);
        ae_strvec_release(&names);
        AE_DIR_RESULT out = { AE_DIR_ERR, { .v1 = { message } } };
        return out;
    }
    struct dirent *entry;
    while ((entry = readdir(walk)) != NULL) {
        if (strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0) continue;
        ae_strvec_push(&names, ae_str_from(entry->d_name, line, column), line, column);
    }
    closedir(walk);
#endif
    if (names.len > 1) qsort(names.data, (size_t)names.len, sizeof(ae_string), ae_name_compare);
    AE_DIR_RESULT out = { AE_DIR_OK, { .v0 = { names } } };
    return out;
}

// ---- Path algebra -----------------------------------------------------------
// Separators: both '/' and '\' are accepted on input, but '/'-joined output is
// what this layer emits, because Windows accepts '/' and identical output on
// both platforms keeps tests and recorded results comparable.

static bool ae_is_separator(char c) { return c == '/' || c == '\\'; }

// Concatenate `dir` and `name`, inserting a separator only when needed.
static ae_string ae_path_concat(ae_strview dir, ae_strview name, bool separator, size_t line, size_t column) {
    const int64_t total = dir.len + name.len + (separator ? 1 : 0);
    char *buffer = ae_alloc((size_t)total + 1, line, column);
    memcpy(buffer, dir.ptr, (size_t)dir.len);
    int64_t at = dir.len;
    if (separator) buffer[at++] = '/';
    memcpy(buffer + at, name.ptr, (size_t)name.len);
    buffer[total] = 0;
    ae_string out = { buffer, total };
    return out;
}
// An absolute name (leading separator, or a drive letter) replaces the
// directory instead of being appended to it.
static bool ae_path_is_absolute(ae_strview name) {
    if (name.len == 0) return false;
    if (ae_is_separator(name.ptr[0])) return true;
    return name.len >= 2 && name.ptr[1] == ':';
}
static ae_string ae_path_join(ae_strview dir, ae_strview name, size_t line, size_t column) {
    if (name.len == 0) return ae_str_copy_view(dir, line, column);
    if (dir.len == 0) return ae_str_copy_view(name, line, column);
    if (ae_path_is_absolute(name)) return ae_str_copy_view(name, line, column);
    const bool separated = ae_is_separator(dir.ptr[dir.len - 1]);
    return ae_path_concat(dir, name, !separated, line, column);
}
// Final component of a path. Trailing separators are dropped first so
// "dir/name/" yields "name"; a path that is only separators keeps one so the
// root stays recognisable.
static ae_string ae_path_name(ae_strview path, size_t line, size_t column) {
    int64_t end = path.len;
    while (end > 1 && ae_is_separator(path.ptr[end - 1])) end--;
    int64_t start = end;
    while (start > 0 && !ae_is_separator(path.ptr[start - 1])) start--;
    if (start == end) {
        // All separators: the name of the root is the root marker itself.
        ae_strview root = { path.ptr, end };
        return ae_str_copy_view(root, line, column);
    }
    ae_strview tail = { path.ptr + start, end - start };
    return ae_str_copy_view(tail, line, column);
}
// Everything before the final component. A path without a separator has no
// parent, which reports as the empty string rather than a fabricated "." .
static ae_string ae_path_parent(ae_strview path, size_t line, size_t column) {
    int64_t end = path.len;
    while (end > 1 && ae_is_separator(path.ptr[end - 1])) end--;
    int64_t at = end;
    while (at > 0 && !ae_is_separator(path.ptr[at - 1])) at--;
    if (at == 0) return ae_str_from_len("", 0, line, column);
    int64_t stop = at;
    while (stop > 1 && ae_is_separator(path.ptr[stop - 1])) stop--;
    // Keep the separator after a drive prefix: "C:/dir" has parent "C:/".
    // Both hosts must spell it the same way (the pure runtime has no platform
    // branch here), so path text stays comparable across platforms.
    if (stop == 2 && path.ptr[1] == ':' && at > stop) stop = at;
    if (stop == 1 && ae_is_separator(path.ptr[0])) stop = 1;
    return ae_str_from_len(path.ptr, stop, line, column);
}

// ---- Metadata ---------------------------------------------------------------
// Size in bytes, modification time in seconds since the Unix epoch, and whether
// the target is a directory. Failure is a value, never a silent zero size.
static AE_FILE_RESULT ae_try_file_info(const char *path, size_t line, size_t column) { /* win32-header */
#ifdef _WIN32
    wchar_t *wide = ae_widen(path);
    if (!wide) {
        AE_FILE_RESULT out = { AE_FILE_ERR, { .v1 = { ae_str_from("out of memory", line, column) } } };
        return out;
    }
    WIN32_FILE_ATTRIBUTE_DATA data;
    if (!GetFileAttributesExW(wide, GetFileExInfoStandard, &data)) {
        const unsigned long status = (unsigned long)GetLastError();
        ae_free(wide);
        AE_FILE_RESULT out = { AE_FILE_ERR, { .v1 = { ae_status_message("cannot read file metadata", status, line, column) } } };
        return out;
    }
    ae_free(wide);
    const int64_t size = (int64_t)(((uint64_t)data.nFileSizeHigh << 32) | (uint64_t)data.nFileSizeLow);
    // FILETIME counts 100 ns ticks from 1601-01-01; this offset lands on the
    // Unix epoch, so the number matches st_mtime on POSIX.
    const int64_t ticks = (int64_t)(((uint64_t)data.ftLastWriteTime.dwHighDateTime << 32) | (uint64_t)data.ftLastWriteTime.dwLowDateTime);
    const int64_t modified = ticks / 10000000 - 11644473600LL;
    const bool is_dir = (data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0;
    AE_FILE_RESULT out = { AE_FILE_OK, { .v0 = { { size, modified, is_dir } } } };
    return out;
#else
    errno = 0;
    struct stat info;
    if (stat(path, &info) != 0) {
        AE_FILE_RESULT out = { AE_FILE_ERR, { .v1 = { ae_io_message(errno, line, column) } } };
        return out;
    }
    AE_FILE_RESULT out = { AE_FILE_OK, { .v0 = { { (int64_t)info.st_size, (int64_t)info.st_mtime, S_ISDIR(info.st_mode) } } } };
    return out;
#endif
}

// ---- Mutation --------------------------------------------------------------
static AE_STATUS_RESULT ae_try_copy_file(const char *from, const char *to, size_t line, size_t column) {
    errno = 0;
    FILE *source = ae_fopen(from, "rb");
    if (!source) return ae_status_failed(ae_io_message(errno, line, column));
    FILE *target = ae_fopen(to, "wb");
    if (!target) {
        fclose(source);
        return ae_status_failed(ae_io_message(errno, line, column));
    }
    ae_string failure = { NULL, 0 };
    char buffer[65536];
    size_t read;
    while ((read = fread(buffer, 1, sizeof buffer, source)) > 0) {
        if (fwrite(buffer, 1, read, target) != read) { failure = ae_io_message(errno, line, column); break; }
    }
    if (!failure.ptr && ferror(source)) failure = ae_io_message(errno, line, column);
    if (fclose(source) != 0 && !failure.ptr) failure = ae_io_message(errno, line, column);
    if (fclose(target) != 0 && !failure.ptr) failure = ae_io_message(errno, line, column);
    if (failure.ptr) return ae_status_failed(failure);
    return ae_status_ok();
}

static AE_STATUS_RESULT ae_try_rename_path(const char *from, const char *to, size_t line, size_t column) { /* win32-header */
#ifdef _WIN32
    errno = 0;
    wchar_t *source = ae_widen(from);
    wchar_t *target = ae_widen(to);
    if (!source || !target) {
        ae_free(source); ae_free(target);
        return ae_status_failed(ae_str_from("out of memory", line, column));
    }
    const bool moved = MoveFileExW(source, target, MOVEFILE_REPLACE_EXISTING | MOVEFILE_COPY_ALLOWED) != 0;
    const unsigned long status = (unsigned long)GetLastError();
    ae_free(source); ae_free(target);
    if (!moved) return ae_status_failed(ae_status_message("cannot rename path", status, line, column));
    return ae_status_ok();
#else
    errno = 0;
    if (rename(from, to) != 0) return ae_status_failed(ae_io_message(errno, line, column));
    return ae_status_ok();
#endif
}

// Removes a file. Directories are refused on both platforms: POSIX remove()
// would also delete an empty directory, and reporting the same outcome on two
// platforms matters more than the extra convenience.
static AE_STATUS_RESULT ae_try_remove_file(const char *path, size_t line, size_t column) { /* win32-header */
    if (ae_path_is_dir(path, line, column)) {
        return ae_status_failed(ae_str_from("cannot remove a directory with try_remove_file", line, column));
    }
#ifdef _WIN32
    errno = 0;
    wchar_t *wide = ae_widen(path);
    if (!wide) return ae_status_failed(ae_str_from("out of memory", line, column));
    const bool removed = DeleteFileW(wide) != 0;
    const unsigned long status = (unsigned long)GetLastError();
    ae_free(wide);
    if (!removed) return ae_status_failed(ae_status_message("cannot remove file", status, line, column));
    return ae_status_ok();
#else
    errno = 0;
    if (remove(path) != 0) return ae_status_failed(ae_io_message(errno, line, column));
    return ae_status_ok();
#endif
}

// Returns an empty string on success, or the failure text. Keeping the message
// as the return value lets the caller decide whether a race is acceptable.
static ae_string ae_make_one_dir(const char *path, size_t line, size_t column) { /* win32-header */
    ae_string none = { NULL, 0 };
#ifdef _WIN32
    wchar_t *wide = ae_widen(path);
    if (!wide) return ae_str_from("out of memory", line, column);
    if (CreateDirectoryW(wide, NULL)) { ae_free(wide); return none; }
    const unsigned long status = (unsigned long)GetLastError();
    ae_free(wide);
    if (status == ERROR_ALREADY_EXISTS) return none;
    return ae_status_message("cannot create directory", status, line, column);
#else
    errno = 0;
    if (mkdir(path, 0777) == 0) return none;
    if (errno == EEXIST) return none;
    return ae_io_message(errno, line, column);
#endif
}
// Creates the directory and every missing parent, so a caller can write
// "out/2026/march/" in one step. Existing directories are not an error.
static AE_STATUS_RESULT ae_try_create_dir(const char *path, size_t line, size_t column) {
    const int64_t length = (int64_t)strlen(path);
    if (length == 0) return ae_status_failed(ae_str_from("empty path", line, column));
    char *buffer = ae_alloc_try((size_t)length + 1);
    if (!buffer) return ae_status_failed(ae_str_from("out of memory", line, column));
    memcpy(buffer, path, (size_t)length + 1);
    ae_string failure = { NULL, 0 };
    for (int64_t at = 1; at <= length; at++) {
        if (at < length && !ae_is_separator(buffer[at])) continue;
        const char saved = buffer[at];
        buffer[at] = 0;
        bool skip = false;
#ifdef _WIN32
        if (at == 2 && buffer[1] == ':') skip = true; // drive prefix
#endif
        if (!skip && !ae_path_is_dir(buffer, line, column)) {
            failure = ae_make_one_dir(buffer, line, column);
        }
        buffer[at] = saved;
        if (failure.ptr) break;
    }
    ae_free(buffer);
    if (failure.ptr) return ae_status_failed(failure);
    return ae_status_ok();
}

// Changes the process working directory. This is a global mutation: every
// later relative path, including a child process's, resolves against the new
// directory. It is a result value for the same reason the rest are - the
// target may be gone or unreadable - and no undo is provided, so callers keep
// the old cwd() if they intend to come back.
static AE_STATUS_RESULT ae_set_cwd(const char *path, size_t line, size_t column) { /* win32-header */
#ifdef _WIN32
    wchar_t *wide = ae_widen(path);
    if (!wide) return ae_status_failed(ae_str_from("out of memory", line, column));
    const BOOL ok = SetCurrentDirectoryW(wide);
    const unsigned long status = ok ? 0UL : (unsigned long)GetLastError();
    ae_free(wide);
    if (!ok) return ae_status_failed(ae_status_message("cannot change the working directory", status, line, column));
    return ae_status_ok();
#else
    errno = 0;
    if (chdir(path) != 0) return ae_status_failed(ae_io_message(errno, line, column));
    return ae_status_ok();
#endif
}

// Removes an empty directory. Recursive removal is deliberately absent: a
// helper that silently deletes a tree is the easiest way to lose data.
static AE_STATUS_RESULT ae_try_remove_dir(const char *path, size_t line, size_t column) { /* win32-header */
#ifdef _WIN32
    wchar_t *wide = ae_widen(path);
    if (!wide) return ae_status_failed(ae_str_from("out of memory", line, column));
    const bool removed = RemoveDirectoryW(wide) != 0;
    const unsigned long status = (unsigned long)GetLastError();
    ae_free(wide);
    if (!removed) return ae_status_failed(ae_status_message("cannot remove directory", status, line, column));
    return ae_status_ok();
#else
    errno = 0;
    if (rmdir(path) != 0) return ae_status_failed(ae_io_message(errno, line, column));
    return ae_status_ok();
#endif
}

// ---- Map helpers that need the prelude result types -------------------------
// A missing key is a value, not a zero: `0` is a perfectly normal count.
static AE_INT_RESULT ae_map_get(const ae_map *m, ae_strview key, size_t line, size_t column) {
    // A miss allocates nothing; the location stays for a uniform signature.
    (void)line; (void)column;
    int64_t value = 0;
    if (!ae_map_lookup(m, key, &value)) {
        // Still an owned string; release recognises this one address.
        ae_string reason = { (char *)ae_missing_key_text, (int64_t)(sizeof ae_missing_key_text - 1) };
        AE_INT_RESULT out = { AE_INT_ERR, { .v1 = { reason } } };
        return out;
    }
    AE_INT_RESULT out = { AE_INT_OK, { .v0 = { value } } };
    return out;
}
// Keys are copied and sorted by bytes, so iteration is reproducible and the
// caller owns a plain string vector.
static ae_strvec ae_map_keys(const ae_map *m, size_t line, size_t column) {
    ae_strvec keys;
    keys.len = 0;
    keys.cap = m->len > 4 ? m->len : 4;
    keys.data = ae_alloc((size_t)keys.cap * sizeof(ae_string), line, column);
    keys.arena = NULL;
    keys.arena_len = 0;
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        keys.data[keys.len++] = ae_str_copy_view(AE_VIEW(m->slots[i].key), line, column);
    }
    if (keys.len > 1) qsort(keys.data, (size_t)keys.len, sizeof(ae_string), ae_name_compare);
    return keys;
}

// ---- Hash map: string keys -> f64 values (ADR-65) ---------------------------
// Same open-addressing design as the i64 map: 24-byte slots (key string plus
// one double), parallel state bytes, half-load rehash. Hashing and slot
// math are shared with the i64 map; only the value type differs.
typedef struct { ae_string key; double value; } ae_mapf_slot;
typedef struct { ae_mapf_slot *slots; unsigned char *states; int64_t cap; int64_t len; int64_t used; } ae_mapf;

static ae_mapf ae_mapf_new(size_t line, size_t column) {
    (void)line; (void)column;
    ae_mapf m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
static int64_t ae_mapf_find(const ae_mapf *m, ae_strview key) {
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
static void ae_mapf_grow(ae_mapf *m, size_t line, size_t column) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_fail("map too large", line, column);
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    ae_mapf_slot *slots = ae_alloc((size_t)cap * sizeof(ae_mapf_slot), line, column);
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
static void ae_mapf_put(ae_mapf *m, ae_strview key, double value, size_t line, size_t column) {
    ae_mapf_grow(m, line, column);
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
    if (reuse >= 0) at = reuse; else m->used = m->used + 1;
    m->slots[at].key = ae_str_from_len(key.ptr, key.len, line, column);
    m->slots[at].value = value;
    m->states[at] = AE_MAP_FULL;
    m->len = m->len + 1;
}
static AE_FLOAT_RESULT ae_mapf_get(const ae_mapf *m, ae_strview key, size_t line, size_t column) {
    (void)line; (void)column;
    int64_t at = ae_mapf_find(m, key);
    if (at < 0) {
        AE_FLOAT_RESULT missing = { AE_FLOAT_ERR, { .v1 = { { (char *)ae_missing_key_text, (int64_t)(sizeof ae_missing_key_text - 1) } } } };
        return missing;
    }
    AE_FLOAT_RESULT out = { AE_FLOAT_OK, { .v0 = { m->slots[at].value } } };
    return out;
}
static bool ae_mapf_has(const ae_mapf *m, ae_strview key, size_t line, size_t column) {
    (void)line; (void)column;
    return ae_mapf_find(m, key) >= 0;
}
static bool ae_mapf_remove(ae_mapf *m, ae_strview key, size_t line, size_t column) {
    (void)line; (void)column;
    int64_t at = ae_mapf_find(m, key);
    if (at < 0) return false;
    ae_str_release(&m->slots[at].key);
    m->states[at] = AE_MAP_DELETED;
    m->len = m->len - 1;
    return true;
}
static double ae_mapf_inc(ae_mapf *m, ae_strview key, double delta, size_t line, size_t column) {
    ae_mapf_grow(m, line, column);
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
    if (reuse >= 0) at = reuse; else m->used = m->used + 1;
    m->slots[at].key = ae_str_from_len(key.ptr, key.len, line, column);
    m->slots[at].value = delta;
    m->states[at] = AE_MAP_FULL;
    m->len = m->len + 1;
    return delta;
}
static int64_t ae_mapf_len(const ae_mapf *m, size_t line, size_t column) {
    (void)line; (void)column;
    return m->len;
}
static void ae_mapf_release(ae_mapf *m) {
    if (m->slots) {
        for (int64_t i = 0; i < m->cap; i++) {
            if (m->states[i] == AE_MAP_FULL) ae_str_release(&m->slots[i].key);
        }
    }
    ae_free(m->slots);
    ae_free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static void ae_mapf_forfeit(ae_mapf *m) {
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static void ae_mapf_copy_copy(void *dst, const void *src, size_t line, size_t column) {
    const ae_mapf *from = src;
    ae_mapf *to = dst;
    *to = ae_mapf_new(line, column);
    for (int64_t i = 0; i < from->cap; i++) {
        if (from->states[i] != AE_MAP_FULL) continue;
        ae_mapf_put(to, AE_VIEW(from->slots[i].key), from->slots[i].value, line, column);
    }
}
static ae_strvec ae_mapf_keys(const ae_mapf *m, size_t line, size_t column) {
    ae_strvec keys;
    keys.len = 0;
    keys.cap = m->len > 4 ? m->len : 4;
    keys.data = ae_alloc((size_t)keys.cap * sizeof(ae_string), line, column);
    keys.arena = NULL;
    keys.arena_len = 0;
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        keys.data[keys.len++] = ae_str_copy_view(AE_VIEW(m->slots[i].key), line, column);
    }
    if (keys.len > 1) qsort(keys.data, (size_t)keys.len, sizeof(ae_string), ae_name_compare);
    return keys;
}

// ---- Hash map: string keys -> string values (container ladder) --------------
// Same open-addressing design as the scalar families. Both the key and the
// value are owned copies: a put copies whatever view it is handed, so the
// table never aliases program storage, and a get hands back a fresh copy that
// the ReadResult Ok payload owns (the release routine frees it with the
// enum). Overwrites and removes release the old value in place.
typedef struct { ae_string key; ae_string value; } ae_maps_slot;
typedef struct { ae_maps_slot *slots; unsigned char *states; int64_t cap; int64_t len; int64_t used; } ae_maps;

static ae_maps ae_maps_new(size_t line, size_t column) {
    (void)line; (void)column;
    ae_maps m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
static int64_t ae_maps_find(const ae_maps *m, ae_strview key) {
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
static void ae_maps_grow(ae_maps *m, size_t line, size_t column) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_fail("map too large", line, column);
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    ae_maps_slot *slots = ae_alloc((size_t)cap * sizeof(ae_maps_slot), line, column);
    unsigned char *states = ae_alloc((size_t)cap, line, column);
    memset(states, AE_MAP_EMPTY, (size_t)cap);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        int64_t at = ae_map_slot_of(AE_VIEW(m->slots[i].key), cap);
        while (states[at] == AE_MAP_FULL) at = (at + 1) & (cap - 1);
        // The slot moves whole; the old arrays are freed without releasing
        // the entries they describe (the new table now owns them).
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
// Inserts or overwrites. Both strings are copied; the caller keeps its own.
static void ae_maps_put(ae_maps *m, ae_strview key, ae_strview value, size_t line, size_t column) {
    ae_maps_grow(m, line, column);
    int64_t at = ae_map_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (ae_str_eq(AE_VIEW(m->slots[at].key), key)) {
            ae_string fresh = ae_str_copy_view(value, line, column);
            ae_str_release(&m->slots[at].value);
            m->slots[at].value = fresh;
            return;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse; else m->used = m->used + 1;
    m->slots[at].key = ae_str_copy_view(key, line, column);
    m->slots[at].value = ae_str_copy_view(value, line, column);
    m->states[at] = AE_MAP_FULL;
    m->len = m->len + 1;
}
static AE_READ_RESULT ae_maps_get(const ae_maps *m, ae_strview key, size_t line, size_t column) {
    const int64_t at = ae_maps_find(m, key);
    if (at < 0) {
        // A miss allocates nothing; the release routine recognises this
        // address by identity, the same way the scalar families do.
        ae_string reason = { (char *)ae_missing_key_text, (int64_t)(sizeof ae_missing_key_text - 1) };
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { reason } } };
        return out;
    }
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { ae_str_copy_view(AE_VIEW(m->slots[at].value), line, column) } } };
    return out;
}
static bool ae_maps_has(const ae_maps *m, ae_strview key, size_t line, size_t column) {
    (void)line; (void)column;
    return ae_maps_find(m, key) >= 0;
}
static bool ae_maps_remove(ae_maps *m, ae_strview key, size_t line, size_t column) {
    (void)line; (void)column;
    const int64_t at = ae_maps_find(m, key);
    if (at < 0) return false;
    ae_str_release(&m->slots[at].key);
    ae_str_release(&m->slots[at].value);
    m->states[at] = AE_MAP_DELETED;
    m->len = m->len - 1;
    return true;
}
static int64_t ae_maps_len(const ae_maps *m, size_t line, size_t column) {
    (void)line; (void)column;
    return m->len;
}
static void ae_maps_release(ae_maps *m) {
    if (m->slots) {
        for (int64_t i = 0; i < m->cap; i++) {
            if (m->states[i] == AE_MAP_FULL) {
                ae_str_release(&m->slots[i].key);
                ae_str_release(&m->slots[i].value);
            }
        }
    }
    ae_free(m->slots);
    ae_free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static void ae_maps_forfeit(ae_maps *m) {
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static void ae_maps_copy_copy(void *dst, const void *src, size_t line, size_t column) {
    const ae_maps *from = src;
    ae_maps *to = dst;
    *to = ae_maps_new(line, column);
    for (int64_t i = 0; i < from->cap; i++) {
        if (from->states[i] != AE_MAP_FULL) continue;
        ae_maps_put(to, AE_VIEW(from->slots[i].key), AE_VIEW(from->slots[i].value), line, column);
    }
}

// ---- Map helpers for the i64-keyed families ---------------------------------
static AE_INT_RESULT ae_imap_get(const ae_imap *m, int64_t key, size_t line, size_t column) {
    (void)line; (void)column;
    int64_t value = 0;
    if (!ae_imap_lookup(m, key, &value)) {
        ae_string reason = { (char *)ae_missing_key_text, (int64_t)(sizeof ae_missing_key_text - 1) };
        AE_INT_RESULT out = { AE_INT_ERR, { .v1 = { reason } } };
        return out;
    }
    AE_INT_RESULT out = { AE_INT_OK, { .v0 = { value } } };
    return out;
}
static ae_gvec ae_imap_values(const ae_imap *m, size_t line, size_t column) {
    ae_gvec out = ae_gvec_new((int64_t)sizeof(int64_t), NULL, line, column);
    ae_gvec keys = ae_imap_keys(m, line, column);
    for (int64_t i = 0; i < keys.len; i++) {
        int64_t value = 0;
        const int64_t key = *(const int64_t *)ae_gvec_at(&keys, i, line, column);
        (void)ae_imap_lookup(m, key, &value);
        ae_gvec_push(&out, &value, line, column);
    }
    ae_gvec_release(&keys);
    return out;
}

// ---- Hash map: i64 keys -> string values ------------------------------------
// The same open-addressing table as `ae_maps`, keyed by an int64; both the key
// (an integer) and the value (an owned string copy) travel with the slot.
typedef struct { int64_t key; ae_string value; } ae_imaps_slot;
typedef struct { ae_imaps_slot *slots; unsigned char *states; int64_t cap; int64_t len; int64_t used; } ae_imaps;

static ae_imaps ae_imaps_new(size_t line, size_t column) {
    (void)line; (void)column;
    ae_imaps m;
    m.slots = NULL;
    m.states = NULL;
    m.cap = 0;
    m.len = 0;
    m.used = 0;
    return m;
}
static int64_t ae_imaps_find(const ae_imaps *m, int64_t key) {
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
static void ae_imaps_grow(ae_imaps *m, size_t line, size_t column) {
    int64_t cap = m->cap == 0 ? 8 : m->cap;
    while ((m->len + 1) * 2 >= cap) {
        if (cap > INT64_MAX / 4) ae_fail("map too large", line, column);
        cap = cap * 2;
    }
    if (cap == m->cap && m->used == m->len) return;
    ae_imaps_slot *slots = ae_alloc((size_t)cap * sizeof(ae_imaps_slot), line, column);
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
static void ae_imaps_put(ae_imaps *m, int64_t key, ae_strview value, size_t line, size_t column) {
    ae_imaps_grow(m, line, column);
    int64_t at = ae_imap_slot_of(key, m->cap);
    int64_t reuse = -1;
    for (;;) {
        const unsigned char state = m->states[at];
        if (state == AE_MAP_EMPTY) break;
        if (state == AE_MAP_DELETED) {
            if (reuse < 0) reuse = at;
        } else if (m->slots[at].key == key) {
            ae_string fresh = ae_str_from_len(value.ptr, value.len, line, column);
            ae_str_release(&m->slots[at].value);
            m->slots[at].value = fresh;
            return;
        }
        at = (at + 1) & (m->cap - 1);
    }
    if (reuse >= 0) at = reuse;
    else m->used = m->used + 1;
    m->slots[at].key = key;
    m->slots[at].value = ae_str_from_len(value.ptr, value.len, line, column);
    m->states[at] = AE_MAP_FULL;
    m->len = m->len + 1;
}
static AE_READ_RESULT ae_imaps_get(const ae_imaps *m, int64_t key, size_t line, size_t column) {
    const int64_t at = ae_imaps_find(m, key);
    if (at < 0) {
        ae_string reason = { (char *)ae_missing_key_text, (int64_t)(sizeof ae_missing_key_text - 1) };
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { reason } } };
        return out;
    }
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { ae_str_copy_view(AE_VIEW(m->slots[at].value), line, column) } } };
    return out;
}
static bool ae_imaps_has(const ae_imaps *m, int64_t key, size_t line, size_t column) {
    (void)line; (void)column;
    return ae_imaps_find(m, key) >= 0;
}
static bool ae_imaps_remove(ae_imaps *m, int64_t key, size_t line, size_t column) {
    (void)line; (void)column;
    const int64_t at = ae_imaps_find(m, key);
    if (at < 0) return false;
    ae_str_release(&m->slots[at].value);
    m->states[at] = AE_MAP_DELETED;
    m->len = m->len - 1;
    return true;
}
static int64_t ae_imaps_len(const ae_imaps *m, size_t line, size_t column) {
    (void)line; (void)column;
    return m->len;
}
static ae_gvec ae_imaps_keys(const ae_imaps *m, size_t line, size_t column) {
    ae_gvec out = ae_gvec_new((int64_t)sizeof(int64_t), NULL, line, column);
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        ae_gvec_push(&out, &m->slots[i].key, line, column);
    }
    if (out.len > 1) qsort(out.data, (size_t)out.len, sizeof(int64_t), ae_imap_cmp_key);
    return out;
}
static void ae_imaps_release(ae_imaps *m) {
    if (m->slots) {
        for (int64_t i = 0; i < m->cap; i++) {
            if (m->states[i] == AE_MAP_FULL) ae_str_release(&m->slots[i].value);
        }
    }
    ae_free(m->slots);
    ae_free(m->states);
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static void ae_imaps_forfeit(ae_imaps *m) {
    m->slots = NULL;
    m->states = NULL;
    m->cap = 0;
    m->len = 0;
    m->used = 0;
}
static void ae_imaps_copy_copy(void *dst, const void *src, size_t line, size_t column) {
    const ae_imaps *from = src;
    ae_imaps *to = dst;
    *to = ae_imaps_new(line, column);
    for (int64_t i = 0; i < from->cap; i++) {
        if (from->states[i] != AE_MAP_FULL) continue;
        ae_imaps_put(to, from->slots[i].key, AE_VIEW(from->slots[i].value), line, column);
    }
}
static AE_FLOAT_RESULT ae_imapf_get(const ae_imap *m, int64_t key, size_t line, size_t column) {
    (void)line; (void)column;
    int64_t bits = 0;
    if (!ae_imap_lookup(m, key, &bits)) {
        ae_string reason = { (char *)ae_missing_key_text, (int64_t)(sizeof ae_missing_key_text - 1) };
        AE_FLOAT_RESULT out = { AE_FLOAT_ERR, { .v1 = { reason } } };
        return out;
    }
    double value = 0.0;
    memcpy(&value, &bits, sizeof value);
    AE_FLOAT_RESULT out = { AE_FLOAT_OK, { .v0 = { value } } };
    return out;
}
static ae_strvec ae_imaps_values(const ae_imaps *m, size_t line, size_t column) {
    ae_strvec out;
    out.len = 0;
    out.cap = m->len > 4 ? m->len : 4;
    out.data = ae_alloc((size_t)out.cap * sizeof(ae_string), line, column);
    out.arena = NULL;
    out.arena_len = 0;
    ae_gvec keys = ae_imaps_keys(m, line, column);
    for (int64_t i = 0; i < keys.len; i++) {
        const int64_t key = *(const int64_t *)ae_gvec_at(&keys, i, line, column);
        const int64_t at = ae_imaps_find(m, key);
        if (at >= 0) {
            out.data[out.len++] = ae_str_copy_view(AE_VIEW(m->slots[at].value), line, column);
        }
    }
    ae_gvec_release(&keys);
    return out;
}
static ae_strvec ae_maps_keys(const ae_maps *m, size_t line, size_t column) {
    ae_strvec keys;
    keys.len = 0;
    keys.cap = m->len > 4 ? m->len : 4;
    keys.data = ae_alloc((size_t)keys.cap * sizeof(ae_string), line, column);
    keys.arena = NULL;
    keys.arena_len = 0;
    for (int64_t i = 0; i < m->cap; i++) {
        if (m->states[i] != AE_MAP_FULL) continue;
        keys.data[keys.len++] = ae_str_copy_view(AE_VIEW(m->slots[i].key), line, column);
    }
    if (keys.len > 1) qsort(keys.data, (size_t)keys.len, sizeof(ae_string), ae_name_compare);
    return keys;
}
// ---- Map values as vectors --------------------------------------------------
// values(m) walks the key set in its byte order (the same order keys() hands
// back) and copies each value into a fresh vector. A string value is an owned
// copy, so the vector never aliases the table's storage.
static ae_gvec ae_map_values(const ae_map *m, size_t line, size_t column) {
    ae_gvec out = ae_gvec_new((int64_t)sizeof(int64_t), NULL, line, column);
    ae_strvec keys = ae_map_keys(m, line, column);
    for (int64_t i = 0; i < keys.len; i++) {
        int64_t value = 0;
        (void)ae_map_lookup(m, AE_VIEW(keys.data[i]), &value);
        ae_gvec_push(&out, &value, line, column);
    }
    ae_strvec_release(&keys);
    return out;
}
static ae_gvec ae_mapf_values(const ae_mapf *m, size_t line, size_t column) {
    ae_gvec out = ae_gvec_new((int64_t)sizeof(double), NULL, line, column);
    ae_strvec keys = ae_mapf_keys(m, line, column);
    for (int64_t i = 0; i < keys.len; i++) {
        double value = 0.0;
        const int64_t at = ae_mapf_find(m, AE_VIEW(keys.data[i]));
        if (at >= 0) value = m->slots[at].value;
        ae_gvec_push(&out, &value, line, column);
    }
    ae_strvec_release(&keys);
    return out;
}
static ae_strvec ae_maps_values(const ae_maps *m, size_t line, size_t column) {
    ae_strvec out;
    out.len = 0;
    out.cap = m->len > 4 ? m->len : 4;
    out.data = ae_alloc((size_t)out.cap * sizeof(ae_string), line, column);
    out.arena = NULL;
    out.arena_len = 0;
    ae_strvec keys = ae_maps_keys(m, line, column);
    for (int64_t i = 0; i < keys.len; i++) {
        const int64_t at = ae_maps_find(m, AE_VIEW(keys.data[i]));
        if (at >= 0) {
            out.data[out.len++] = ae_str_copy_view(AE_VIEW(m->slots[at].value), line, column);
        }
    }
    ae_strvec_release(&keys);
    return out;
}

// ---- Native TCP (M4.4 first rung) -------------------------------------------
// Blocking IPv4 TCP. Handles are OS socket descriptors widened to intptr_t;
// a listener binds loopback (127.0.0.1) and port 0 asks the OS for an
// ephemeral port (`tcp_port` reads it back). Hosts are dotted quads or
// "localhost"; DNS is a later rung. Every failure traps with the call site,
// like the file I/O surface.
//
// Windows runs without an import library: ws2_32.dll is loaded on first use
// and its entry points are resolved by name, so the generated program links
// with the same flags on both platforms. On POSIX the socket calls are libc.
// unit: ae_net_tcp_socket
#ifdef _WIN32
// The loader is imported under private C names with assembler labels: the
// symbols are the Win32 ones, but the declarations cannot collide with
// <windows.h> when another kept unit (threads, clocks) forces that header in.
extern void * __stdcall ae_net_win_load_library(const uint16_t *name) __asm__("LoadLibraryW"); /* win32-declared */
extern void * __stdcall ae_net_win_get_proc(void *module, const char *name) __asm__("GetProcAddress"); /* win32-declared */
typedef uintptr_t ae_net_tcp_socket;
#define AE_NET_TCP_BAD ((uintptr_t)~(uintptr_t)0)
typedef struct { int16_t family; uint16_t port; uint32_t addr; char zero[8]; } ae_net_tcp_addr;
static void *ae_net_tcp_lib = NULL;
static int ae_net_tcp_started = 0;
static int (__stdcall *ae_net_tcp_wsa_startup)(uint16_t, void *) = NULL;
static ae_net_tcp_socket (__stdcall *ae_net_tcp_os_socket_fn)(int, int, int) = NULL;
static int (__stdcall *ae_net_tcp_os_setsockopt_fn)(ae_net_tcp_socket, int, int, const void *, int) = NULL;
static int (__stdcall *ae_net_tcp_os_bind_fn)(ae_net_tcp_socket, const void *, int) = NULL;
static int (__stdcall *ae_net_tcp_os_listen_fn)(ae_net_tcp_socket, int) = NULL;
static ae_net_tcp_socket (__stdcall *ae_net_tcp_os_accept_fn)(ae_net_tcp_socket, void *, int *) = NULL;
static int (__stdcall *ae_net_tcp_os_connect_fn)(ae_net_tcp_socket, const void *, int) = NULL;
static int (__stdcall *ae_net_tcp_os_send_fn)(ae_net_tcp_socket, const char *, int, int) = NULL;
static int (__stdcall *ae_net_tcp_os_recv_fn)(ae_net_tcp_socket, char *, int, int) = NULL;
static int (__stdcall *ae_net_tcp_os_close_fn)(ae_net_tcp_socket) = NULL;
static int (__stdcall *ae_net_tcp_os_name_fn)(ae_net_tcp_socket, void *, int *) = NULL;
static int (__stdcall *ae_net_tcp_os_shutdown_fn)(ae_net_tcp_socket, int) = NULL;
static int (__stdcall *ae_net_tcp_os_sendto_fn)(ae_net_tcp_socket, const char *, int, int, const void *, int) = NULL;
static int (__stdcall *ae_net_tcp_os_recvfrom_fn)(ae_net_tcp_socket, char *, int, int, void *, int *) = NULL;
// Winsock's hostent: same layout on x86-64 as the POSIX one (two pointers,
// two shorts with padding, one pointer).
typedef struct { char *h_name; char **h_aliases; int16_t h_addrtype; int16_t h_length; char **h_addr_list; } ae_net_hostent;
static ae_net_hostent *(__stdcall *ae_net_tcp_os_gethostbyname_fn)(const char *) = NULL;
static int (__stdcall *ae_net_tcp_os_ioctl_fn)(ae_net_tcp_socket, long, unsigned long *) = NULL;
static int (__stdcall *ae_net_tcp_os_select_fn)(int, void *, void *, void *, const void *) = NULL;
static int (__stdcall *ae_net_tcp_last_error_fn)(void) = NULL;
#else
#include <sys/socket.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <sys/time.h>
#include <netdb.h>
#include <unistd.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <sys/ioctl.h>
#include <sys/epoll.h>
// glibc hides the reentrant resolver behind feature macros under -std=c11;
// the prototype below is the documented one, so the call stays prototyped.
extern int gethostbyname_r(const char *name, struct hostent *ret, char *buf, size_t buflen, struct hostent **result, int *h_errnop);
typedef int ae_net_tcp_socket;
#define AE_NET_TCP_BAD (-1)
typedef struct sockaddr_in ae_net_tcp_addr;
#endif
static _Noreturn void ae_net_tcp_fail(const char *what, long code, size_t line, size_t column) {
    char message[160];
    const int length = snprintf(message, sizeof message, "%s failed (status %ld)", what, code);
    if (length < 0) ae_fail(what, line, column);
    ae_fail(message, line, column);
}
static void ae_net_tcp_startup(size_t line, size_t column) { /* win32-declared */
    (void)line; (void)column;
#ifdef _WIN32
    if (ae_net_tcp_started) return;
    ae_net_tcp_lib = ae_net_win_load_library(L"ws2_32.dll");
    if (!ae_net_tcp_lib) ae_fail("tcp: ws2_32.dll unavailable", line, column);
#define AE_NET_RESOLVE(fn, name) do { void *resolved = ae_net_win_get_proc(ae_net_tcp_lib, name); if (!resolved) ae_fail("tcp: ws2_32.dll is missing " name, line, column); memcpy(&ae_net_tcp_##fn, &resolved, sizeof resolved); } while (0)
    AE_NET_RESOLVE(wsa_startup, "WSAStartup");
    AE_NET_RESOLVE(os_socket_fn, "socket");
    AE_NET_RESOLVE(os_setsockopt_fn, "setsockopt");
    AE_NET_RESOLVE(os_bind_fn, "bind");
    AE_NET_RESOLVE(os_listen_fn, "listen");
    AE_NET_RESOLVE(os_accept_fn, "accept");
    AE_NET_RESOLVE(os_connect_fn, "connect");
    AE_NET_RESOLVE(os_send_fn, "send");
    AE_NET_RESOLVE(os_recv_fn, "recv");
    AE_NET_RESOLVE(os_close_fn, "closesocket");
    AE_NET_RESOLVE(os_name_fn, "getsockname");
    AE_NET_RESOLVE(os_shutdown_fn, "shutdown");
    AE_NET_RESOLVE(os_sendto_fn, "sendto");
    AE_NET_RESOLVE(os_recvfrom_fn, "recvfrom");
    AE_NET_RESOLVE(os_gethostbyname_fn, "gethostbyname");
    AE_NET_RESOLVE(os_ioctl_fn, "ioctlsocket");
    AE_NET_RESOLVE(os_select_fn, "select");
    AE_NET_RESOLVE(last_error_fn, "WSAGetLastError");
#undef AE_NET_RESOLVE
    unsigned char wsa_data[512];
    memset(wsa_data, 0, sizeof wsa_data);
    if (ae_net_tcp_wsa_startup(0x0202, wsa_data) != 0) ae_fail("tcp: WSAStartup failed", line, column);
    ae_net_tcp_started = 1;
#endif
}
static long ae_net_tcp_last_error(void) {
#ifdef _WIN32
    return ae_net_tcp_last_error_fn ? (long)ae_net_tcp_last_error_fn() : 0;
#else
    return (long)errno;
#endif
}
static ae_net_tcp_socket ae_net_tcp_os_socket_kind(int kind, size_t line, size_t column) {
    ae_net_tcp_startup(line, column);
#ifdef _WIN32
    return ae_net_tcp_os_socket_fn(2 /* AF_INET */, kind, 0);
#else
    return socket(AF_INET, kind, 0);
#endif
}
static ae_net_tcp_socket ae_net_tcp_os_socket(size_t line, size_t column) {
    return ae_net_tcp_os_socket_kind(1 /* SOCK_STREAM */, line, column);
}
static int ae_net_tcp_os_bind(ae_net_tcp_socket fd, uint32_t addr_host_order, uint16_t port, size_t line, size_t column) {
    ae_net_tcp_addr address;
    memset(&address, 0, sizeof address);
#ifdef _WIN32
    address.family = 2;
    address.port = (uint16_t)((port >> 8) | (port << 8));
    address.addr = (uint32_t)(((addr_host_order & 0x000000ffu) << 24) | ((addr_host_order & 0x0000ff00u) << 8) | ((addr_host_order & 0x00ff0000u) >> 8) | ((addr_host_order & 0xff000000u) >> 24));
    (void)line; (void)column;
    return ae_net_tcp_os_bind_fn(fd, &address, (int)sizeof address);
#else
    address.sin_family = AF_INET;
    address.sin_port = htons(port);
    address.sin_addr.s_addr = htonl(addr_host_order);
    (void)line; (void)column;
    return bind(fd, (const struct sockaddr *)&address, sizeof address);
#endif
}
static int ae_net_tcp_os_reuse(ae_net_tcp_socket fd) {
#ifdef _WIN32
    int one = 1;
    return ae_net_tcp_os_setsockopt_fn(fd, 0xffff /* SOL_SOCKET */, 0x0004 /* SO_REUSEADDR */, &one, (int)sizeof one);
#else
    int one = 1;
    return setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof one);
#endif
}
static int ae_net_tcp_os_listen(ae_net_tcp_socket fd) {
#ifdef _WIN32
    return ae_net_tcp_os_listen_fn(fd, 16);
#else
    return listen(fd, 16);
#endif
}
static ae_net_tcp_socket ae_net_tcp_os_accept(ae_net_tcp_socket fd) {
#ifdef _WIN32
    return ae_net_tcp_os_accept_fn(fd, NULL, NULL);
#else
    return accept(fd, NULL, NULL);
#endif
}
static int ae_net_tcp_os_connect(ae_net_tcp_socket fd, uint32_t addr_host_order, uint16_t port) {
    ae_net_tcp_addr address;
    memset(&address, 0, sizeof address);
#ifdef _WIN32
    address.family = 2;
    address.port = (uint16_t)((port >> 8) | (port << 8));
    address.addr = (uint32_t)(((addr_host_order & 0x000000ffu) << 24) | ((addr_host_order & 0x0000ff00u) << 8) | ((addr_host_order & 0x00ff0000u) >> 8) | ((addr_host_order & 0xff000000u) >> 24));
    return ae_net_tcp_os_connect_fn(fd, &address, (int)sizeof address);
#else
    address.sin_family = AF_INET;
    address.sin_port = htons(port);
    address.sin_addr.s_addr = htonl(addr_host_order);
    return connect(fd, (const struct sockaddr *)&address, sizeof address);
#endif
}
static int64_t ae_net_tcp_os_send(ae_net_tcp_socket fd, const char *data, int64_t length) {
#ifdef _WIN32
    return (int64_t)ae_net_tcp_os_send_fn(fd, data, (int)length, 0);
#else
    return (int64_t)send(fd, data, (size_t)length, 0);
#endif
}
static int64_t ae_net_tcp_os_recv(ae_net_tcp_socket fd, char *data, int64_t length) {
#ifdef _WIN32
    return (int64_t)ae_net_tcp_os_recv_fn(fd, data, (int)length, 0);
#else
    return (int64_t)recv(fd, data, (size_t)length, 0);
#endif
}
static int ae_net_tcp_os_close(ae_net_tcp_socket fd) {
#ifdef _WIN32
    return ae_net_tcp_os_close_fn(fd);
#else
    return close(fd);
#endif
}
static uint16_t ae_net_tcp_os_port(ae_net_tcp_socket fd) {
    ae_net_tcp_addr address;
    memset(&address, 0, sizeof address);
#ifdef _WIN32
    int length = (int)sizeof address;
    if (ae_net_tcp_os_name_fn(fd, &address, &length) != 0) return 0;
    return (uint16_t)(((address.port & 0x00ffu) << 8) | ((address.port & 0xff00u) >> 8));
#else
    socklen_t length = sizeof address;
    if (getsockname(fd, (struct sockaddr *)&address, &length) != 0) return 0;
    return ntohs(address.sin_port);
#endif
}
// Host to host-order IPv4: a dotted quad parses directly, "localhost" is
// mapped, and every other spelling goes through the platform resolver
// (gethostbyname; IPv4 answers only). Failures are the program's mistake and
// trap at the call site.
static uint32_t ae_net_tcp_resolve_host(ae_strview host, size_t line, size_t column) {
    if (host.len == 9 && memcmp(host.ptr, "localhost", 9) == 0) return 0x7f000001u;
    bool numeric = host.len > 0;
    for (int64_t at = 0; at < host.len && numeric; at++) {
        const char character = host.ptr[at];
        if (!((character >= '0' && character <= '9') || character == '.')) numeric = false;
    }
    if (numeric) {
        uint32_t parts[4] = { 0, 0, 0, 0 };
        int64_t index = 0;
        for (int64_t at = 0; at < host.len; at++) {
            const char character = host.ptr[at];
            if (character == '.') {
                index++;
                if (index > 3) ae_fail("host must be a dotted-quad IPv4 address or a resolvable name", line, column);
            } else {
                parts[index] = parts[index] * 10 + (uint32_t)(character - '0');
                if (parts[index] > 255) ae_fail("IPv4 octet out of range", line, column);
            }
        }
        if (index != 3) ae_fail("host must be a dotted-quad IPv4 address or a resolvable name", line, column);
        return (parts[0] << 24) | (parts[1] << 16) | (parts[2] << 8) | parts[3];
    }
    char name[256];
    if (host.len < 0 || host.len >= (int64_t)sizeof name) ae_fail("host name is too long", line, column);
    memcpy(name, host.ptr, (size_t)host.len);
    name[host.len] = 0;
    ae_net_tcp_startup(line, column);
    const unsigned char *raw = NULL;
#ifdef _WIN32
    const ae_net_hostent *entry = ae_net_tcp_os_gethostbyname_fn(name);
    if (entry && entry->h_length == 4 && entry->h_addr_list && entry->h_addr_list[0]) raw = (const unsigned char *)entry->h_addr_list[0];
#else
    struct hostent storage;
    struct hostent *entry = NULL;
    char scratch[1024];
    int herr = 0;
    if (gethostbyname_r(name, &storage, scratch, sizeof scratch, &entry, &herr) == 0
        && entry && entry->h_length == 4 && entry->h_addr_list && entry->h_addr_list[0]) {
        raw = (const unsigned char *)entry->h_addr_list[0];
    }
#endif
    if (!raw) {
        char message[300];
        const int length = snprintf(message, sizeof message, "cannot resolve host '%.*s'", (int)(host.len < 200 ? host.len : 200), host.ptr);
        if (length < 0) ae_fail("cannot resolve host", line, column);
        ae_fail(message, line, column);
    }
    return ((uint32_t)raw[0] << 24) | ((uint32_t)raw[1] << 16) | ((uint32_t)raw[2] << 8) | raw[3];
}
static int64_t ae_net_tcp_listen(int64_t port, size_t line, size_t column) {
    if (port < 0 || port > 65535) ae_fail("tcp_listen expects a port in 0..65535", line, column);
    const ae_net_tcp_socket fd = ae_net_tcp_os_socket(line, column);
    if (fd == AE_NET_TCP_BAD) ae_net_tcp_fail("tcp_listen", ae_net_tcp_last_error(), line, column);
    if (ae_net_tcp_os_reuse(fd) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("tcp_listen", ae_net_tcp_last_error(), line, column); }
    if (ae_net_tcp_os_bind(fd, 0x7f000001u, (uint16_t)port, line, column) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("tcp_listen bind", ae_net_tcp_last_error(), line, column); }
    if (ae_net_tcp_os_listen(fd) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("tcp_listen", ae_net_tcp_last_error(), line, column); }
    return (int64_t)fd;
}
static int64_t ae_net_tcp_accept(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail("tcp_accept on a closed handle", line, column);
    const ae_net_tcp_socket fd = ae_net_tcp_os_accept((ae_net_tcp_socket)(intptr_t)handle);
    if (fd == AE_NET_TCP_BAD) ae_net_tcp_fail("tcp_accept", ae_net_tcp_last_error(), line, column);
    return (int64_t)fd;
}
static int64_t ae_net_tcp_connect(ae_strview host, int64_t port, size_t line, size_t column) {
    if (port < 1 || port > 65535) ae_fail("tcp_connect expects a port in 1..65535", line, column);
    const uint32_t addr = ae_net_tcp_resolve_host(host, line, column);
    const ae_net_tcp_socket fd = ae_net_tcp_os_socket(line, column);
    if (fd == AE_NET_TCP_BAD) ae_net_tcp_fail("tcp_connect", ae_net_tcp_last_error(), line, column);
    if (ae_net_tcp_os_connect(fd, addr, (uint16_t)port) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("tcp_connect", ae_net_tcp_last_error(), line, column); }
    return (int64_t)fd;
}
static int64_t ae_net_tcp_send(int64_t handle, ae_strview data, size_t line, size_t column) {
    if (handle == 0) ae_fail("tcp_send on a closed handle", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    int64_t sent = 0;
    while (sent < data.len) {
        int64_t chunk = data.len - sent;
        if (chunk > 0x7fffffff) chunk = 0x7fffffff;
        const int64_t written = ae_net_tcp_os_send(fd, data.ptr + sent, chunk);
        if (written <= 0) ae_net_tcp_fail("tcp_send", ae_net_tcp_last_error(), line, column);
        sent += written;
    }
    return sent;
}
static ae_string ae_net_tcp_recv(int64_t handle, int64_t limit, size_t line, size_t column) {
    if (handle == 0) ae_fail("tcp_recv on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail("tcp_recv expects a limit in 1..1048576", line, column);
    char *buffer = ae_alloc((size_t)limit + 1, line, column);
    const int64_t got = ae_net_tcp_os_recv((ae_net_tcp_socket)(intptr_t)handle, buffer, limit);
    if (got < 0) { ae_free(buffer); ae_net_tcp_fail("tcp_recv", ae_net_tcp_last_error(), line, column); }
    buffer[got] = 0;
    ae_string out;
    out.ptr = buffer;
    out.len = got;
    return out;
}
static ae_string ae_net_tcp_recv_exact(int64_t handle, int64_t want, size_t line, size_t column) {
    if (handle == 0) ae_fail("tcp_recv_exact on a closed handle", line, column);
    if (want < 1 || want > 1048576) ae_fail("tcp_recv_exact expects a limit in 1..1048576", line, column);
    char *buffer = ae_alloc((size_t)want + 1, line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    int64_t got = 0;
    while (got < want) {
        const int64_t n = ae_net_tcp_os_recv(fd, buffer + got, want - got);
        if (n < 0) { ae_free(buffer); ae_net_tcp_fail("tcp_recv_exact", ae_net_tcp_last_error(), line, column); }
        if (n == 0) break; // orderly close: the frame is shorter than asked
        got += n;
    }
    buffer[got] = 0;
    ae_string out;
    out.ptr = buffer;
    out.len = got;
    return out;
}
// A receive deadline: the OS timeout applies to one receive call and is
// cleared right after, so the next call blocks normally again. A timeout is
// data (Err("timed out")); every other failure still traps.
static void ae_net_tcp_os_timeout(ae_net_tcp_socket fd, int64_t ms) {
#ifdef _WIN32
    // Winsock's SO_RCVTIMEO optval is a DWORD of milliseconds, not the BSD
    // struct timeval: passing timeval silently sets a wrong (tiny) deadline.
    unsigned long timeout_ms = (unsigned long)ms;
    (void)ae_net_tcp_os_setsockopt_fn(fd, 0xffff /* SOL_SOCKET */, 0x1006 /* SO_RCVTIMEO */, &timeout_ms, (int)sizeof timeout_ms);
#else
    struct timeval tv;
    tv.tv_sec = (time_t)(ms / 1000);
    tv.tv_usec = (suseconds_t)((ms % 1000) * 1000);
    (void)setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof tv);
#endif
}
static bool ae_net_tcp_os_timed_out(long code) {
#ifdef _WIN32
    return code == 10060 || code == 10035; // WSAETIMEDOUT / WSAEWOULDBLOCK
#else
    return code == EAGAIN || code == EWOULDBLOCK;
#endif
}
static int ae_net_tcp_os_set_nonblocking(ae_net_tcp_socket fd, bool on) {
#ifdef _WIN32
    unsigned long mode = on ? 1UL : 0UL;
    return ae_net_tcp_os_ioctl_fn(fd, 0x8004667eL /* FIONBIO */, &mode);
#else
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0) return -1;
    if (on) flags |= O_NONBLOCK; else flags &= ~O_NONBLOCK;
    return fcntl(fd, F_SETFL, flags);
#endif
}
static int ae_net_tcp_os_wait_read(ae_net_tcp_socket fd, int64_t ms, size_t line, size_t column) {
#ifdef _WIN32
    struct { unsigned count; ae_net_tcp_socket fd[1]; } set;
    set.count = 1;
    set.fd[0] = fd;
    struct { long seconds; long micros; } tv;
    tv.seconds = (long)(ms / 1000);
    tv.micros = (long)((ms % 1000) * 1000);
    (void)line; (void)column;
    return ae_net_tcp_os_select_fn(0, &set, NULL, NULL, &tv);
#else
    // M4.4.02: the Linux readiness path is a real epoll event loop, not a
    // one-shot poll. Each wait creates its own epoll instance, arms interest
    // with EPOLL_CTL_ADD under the level-triggered EPOLLIN flag, and waits
    // with epoll_wait; the instance is closed on every return path, so a
    // thread that waits holds no process-lifetime descriptor. A drain loop
    // (wait -> try_recv until "would block" -> wait again) keeps receiving:
    // the next wait arms fresh interest, and a would-block round does not
    // consume the next socket's readiness.
    const int epfd = epoll_create1(0);
    if (epfd < 0) ae_net_tcp_fail("tcp_wait_read", errno, line, column);
    struct epoll_event event;
    memset(&event, 0, sizeof event);
    event.events = EPOLLIN; /* level-triggered: readable while data remains */
    event.data.fd = fd;
    if (epoll_ctl(epfd, EPOLL_CTL_ADD, fd, &event) != 0) {
        const int code = errno;
        (void)close(epfd);
        ae_net_tcp_fail("tcp_wait_read", code, line, column);
    }
    // Only this fd's readiness counts: other sockets registered by the same
    // thread may be ready at the same time, and reporting their readiness
    // as this socket's would let a drain loop read would-block and spin.
    // Keep waiting until this fd is ready or the budget expires; foreign
    // ready events stay queued for their owners.
    int outcome = 0;
    struct timespec start = { 0, 0 };
    (void)timespec_get(&start, TIME_UTC);
    for (;;) {
        struct timespec now = start;
        (void)timespec_get(&now, TIME_UTC);
        int64_t elapsed = (int64_t)(now.tv_sec - start.tv_sec) * 1000 + (now.tv_nsec - start.tv_nsec) / 1000000;
        int64_t remaining = ms - elapsed;
        if (remaining < 0) remaining = 0;
        struct epoll_event ready[8];
        const int n = epoll_wait(epfd, ready, 8, (int)remaining);
        if (n < 0) {
            if (errno == EINTR) continue;
            const int code = errno;
            (void)close(epfd);
            ae_net_tcp_fail("tcp_wait_read", code, line, column);
        }
        if (n == 0) break;
        int matched = 0;
        for (int at = 0; at < n; at++) {
            if (ready[at].data.fd == fd) { matched = 1; break; }
        }
        if (matched) { outcome = 1; break; }
        if (remaining == 0) break;
    }
    (void)close(epfd);
    return outcome;
#endif
}
static AE_INT_RESULT ae_net_tcp_accept_timeout(int64_t handle, int64_t ms, size_t line, size_t column) {
    if (handle == 0) ae_fail("tcp_accept_timeout on a closed handle", line, column);
    if (ms < 1 || ms > 3600000) ae_fail("tcp_accept_timeout expects a deadline in 1..3600000 ms", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    const int ready = ae_net_tcp_os_wait_read(fd, ms, line, column);
    if (ready < 0) ae_net_tcp_fail("tcp_accept_timeout", ae_net_tcp_last_error(), line, column);
    if (ready == 0) {
        // The readiness budget expired: report the deadline outcome, and
        // leave the listener usable for the next call.
        AE_INT_RESULT out = { AE_INT_ERR, { .v1 = { ae_str_from("timed out", line, column) } } };
        return out;
    }
    const ae_net_tcp_socket conn = ae_net_tcp_os_accept(fd);
    if (conn == AE_NET_TCP_BAD) ae_net_tcp_fail("tcp_accept_timeout", ae_net_tcp_last_error(), line, column);
    AE_INT_RESULT out = { AE_INT_OK, { .v0 = { (int64_t)conn } } };
    return out;
}
static int64_t ae_net_tcp_set_nonblocking(int64_t handle, bool on, size_t line, size_t column) {
    if (handle == 0) ae_fail("tcp_set_nonblocking on a closed handle", line, column);
    if (ae_net_tcp_os_set_nonblocking((ae_net_tcp_socket)(intptr_t)handle, on) != 0) {
        ae_net_tcp_fail("tcp_set_nonblocking", ae_net_tcp_last_error(), line, column);
    }
    return 0;
}
static bool ae_net_tcp_wait_read(int64_t handle, int64_t ms, size_t line, size_t column) {
    if (handle == 0) ae_fail("tcp_wait_read on a closed handle", line, column);
    if (ms < 0 || ms > 3600000) ae_fail("tcp_wait_read expects a budget in 0..3600000 ms", line, column);
    const int ready = ae_net_tcp_os_wait_read((ae_net_tcp_socket)(intptr_t)handle, ms, line, column);
    if (ready < 0) ae_net_tcp_fail("tcp_wait_read", ae_net_tcp_last_error(), line, column);
    return ready > 0;
}
static AE_READ_RESULT ae_net_tcp_try_recv(int64_t handle, int64_t limit, size_t line, size_t column) {
    if (handle == 0) ae_fail("tcp_try_recv on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail("tcp_try_recv expects a limit in 1..1048576", line, column);
    char *buffer = ae_alloc((size_t)limit + 1, line, column);
    const int64_t got = ae_net_tcp_os_recv((ae_net_tcp_socket)(intptr_t)handle, buffer, limit);
    if (got < 0) {
        const long code = ae_net_tcp_last_error();
        ae_free(buffer);
        if (ae_net_tcp_os_timed_out(code)) {
            AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("would block", line, column) } } };
            return out;
        }
        ae_net_tcp_fail("tcp_try_recv", code, line, column);
    }
    buffer[got] = 0;
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { { buffer, got } } } };
    return out;
}
static AE_READ_RESULT ae_net_tcp_recv_timeout(int64_t handle, int64_t limit, int64_t ms, size_t line, size_t column) {
    if (handle == 0) ae_fail("tcp_recv_timeout on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail("tcp_recv_timeout expects a limit in 1..1048576", line, column);
    if (ms < 1 || ms > 3600000) ae_fail("tcp_recv_timeout expects a deadline in 1..3600000 ms", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    ae_net_tcp_os_timeout(fd, ms);
    char *buffer = ae_alloc((size_t)limit + 1, line, column);
    const int64_t got = ae_net_tcp_os_recv(fd, buffer, limit);
    // The error code is read before the timeout is cleared: a successful
    // setsockopt may reset the thread's last error.
    const long code = got < 0 ? ae_net_tcp_last_error() : 0;
    ae_net_tcp_os_timeout(fd, 0);
    if (got < 0) {
        ae_free(buffer);
        if (ae_net_tcp_os_timed_out(code)) {
            AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("timed out", line, column) } } };
            return out;
        }
        ae_net_tcp_fail("tcp_recv_timeout", code, line, column);
    }
    buffer[got] = 0;
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { { buffer, got } } } };
    return out;
}
static int ae_net_tcp_os_shutdown_write(ae_net_tcp_socket fd) {
#ifdef _WIN32
    return ae_net_tcp_os_shutdown_fn(fd, 1 /* SD_SEND */);
#else
    return shutdown(fd, SHUT_WR);
#endif
}
static int64_t ae_net_tcp_shutdown_write(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail("tcp_shutdown_write on a closed handle", line, column);
    if (ae_net_tcp_os_shutdown_write((ae_net_tcp_socket)(intptr_t)handle) != 0) {
        ae_net_tcp_fail("tcp_shutdown_write", ae_net_tcp_last_error(), line, column);
    }
    return 0;
}
static int64_t ae_net_tcp_close(int64_t handle, size_t line, size_t column) {
    // Closing an already-closed handle is a no-op, so a wrapper's Drop can
    // close unconditionally after an explicit close has zeroed the handle.
    if (handle == 0) return 0;
    if (ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)handle) != 0) {
        ae_net_tcp_fail("tcp_close", ae_net_tcp_last_error(), line, column);
    }
    return 0;
}
static int64_t ae_net_tcp_port(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail("tcp_port on a closed handle", line, column);
    const uint16_t port = ae_net_tcp_os_port((ae_net_tcp_socket)(intptr_t)handle);
    if (port == 0) ae_net_tcp_fail("tcp_port", ae_net_tcp_last_error(), line, column);
    return (int64_t)port;
}
// Bytes already readable in the socket's receive queue (FIONREAD). This is
// the language-visible half of the M4.4.07 backpressure bound: a slow reader
// can ask how much is queued before draining, and the answer returns to zero
// once the queue is drained.
static int64_t ae_net_tcp_recv_queued(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail("tcp_recv_queued on a closed handle", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
#ifdef _WIN32
    unsigned long available = 0;
    if (ae_net_tcp_os_ioctl_fn(fd, 0x4004667fL /* FIONREAD */, &available) != 0) {
        ae_net_tcp_fail("tcp_recv_queued", ae_net_tcp_last_error(), line, column);
    }
    return (int64_t)available;
#else
    int available = 0;
    if (ioctl(fd, FIONREAD, &available) != 0) {
        ae_net_tcp_fail("tcp_recv_queued", errno, line, column);
    }
    return (int64_t)available;
#endif
}
// ---- UDP datagrams ----------------------------------------------------------
// The same descriptor type and address builder as TCP, with SOCK_DGRAM.
// A datagram's payload limit is 65507 bytes; an empty payload is legal.
static int ae_net_tcp_os_sendto(ae_net_tcp_socket fd, uint32_t addr_host_order, uint16_t port, const char *data, int64_t len) {
    ae_net_tcp_addr address;
    memset(&address, 0, sizeof address);
#ifdef _WIN32
    address.family = 2;
    address.port = (uint16_t)((port >> 8) | (port << 8));
    address.addr = (uint32_t)(((addr_host_order & 0x000000ffu) << 24) | ((addr_host_order & 0x0000ff00u) << 8) | ((addr_host_order & 0x00ff0000u) >> 8) | ((addr_host_order & 0xff000000u) >> 24));
    return ae_net_tcp_os_sendto_fn(fd, data, (int)len, 0, &address, (int)sizeof address);
#else
    address.sin_family = AF_INET;
    address.sin_port = htons(port);
    address.sin_addr.s_addr = htonl(addr_host_order);
    return (int)sendto(fd, data, (size_t)len, 0, (const struct sockaddr *)&address, sizeof address);
#endif
}
static int64_t ae_net_tcp_os_recvfrom(ae_net_tcp_socket fd, char *data, int64_t len) {
#ifdef _WIN32
    return (int64_t)ae_net_tcp_os_recvfrom_fn(fd, data, (int)len, 0, NULL, NULL);
#else
    return (int64_t)recvfrom(fd, data, (size_t)len, 0, NULL, NULL);
#endif
}
static int64_t ae_net_udp_bind(int64_t port, size_t line, size_t column) {
    if (port < 0 || port > 65535) ae_fail("udp_bind expects a port in 0..65535", line, column);
    const ae_net_tcp_socket fd = ae_net_tcp_os_socket_kind(2 /* SOCK_DGRAM */, line, column);
    if (fd == AE_NET_TCP_BAD) ae_net_tcp_fail("udp_bind", ae_net_tcp_last_error(), line, column);
    if (ae_net_tcp_os_reuse(fd) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("udp_bind", ae_net_tcp_last_error(), line, column); }
    if (ae_net_tcp_os_bind(fd, 0x7f000001u, (uint16_t)port, line, column) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("udp_bind bind", ae_net_tcp_last_error(), line, column); }
    return (int64_t)fd;
}
static int64_t ae_net_udp_port(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail("udp_port on a closed handle", line, column);
    const uint16_t port = ae_net_tcp_os_port((ae_net_tcp_socket)(intptr_t)handle);
    if (port == 0) ae_net_tcp_fail("udp_port", ae_net_tcp_last_error(), line, column);
    return (int64_t)port;
}
static int64_t ae_net_udp_send_to(int64_t handle, ae_strview host, int64_t port, ae_strview data, size_t line, size_t column) {
    if (handle == 0) ae_fail("udp_send_to on a closed handle", line, column);
    if (port < 1 || port > 65535) ae_fail("udp_send_to expects a port in 1..65535", line, column);
    if (data.len < 0 || data.len > 65507) ae_fail("udp_send_to payload limit is 65507 bytes", line, column);
    const uint32_t addr = ae_net_tcp_resolve_host(host, line, column);
    const int64_t sent = ae_net_tcp_os_sendto((ae_net_tcp_socket)(intptr_t)handle, addr, (uint16_t)port, data.ptr, data.len);
    if (sent < 0) ae_net_tcp_fail("udp_send_to", ae_net_tcp_last_error(), line, column);
    return sent;
}
static AE_READ_RESULT ae_net_udp_recv_timeout(int64_t handle, int64_t limit, int64_t ms, size_t line, size_t column) {
    if (handle == 0) ae_fail("udp_recv_timeout on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail("udp_recv_timeout expects a limit in 1..1048576", line, column);
    if (ms < 1 || ms > 3600000) ae_fail("udp_recv_timeout expects a deadline in 1..3600000 ms", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    ae_net_tcp_os_timeout(fd, ms);
    char *buffer = ae_alloc((size_t)limit + 1, line, column);
    const int64_t got = ae_net_tcp_os_recvfrom(fd, buffer, limit);
    const long code = got < 0 ? ae_net_tcp_last_error() : 0;
    ae_net_tcp_os_timeout(fd, 0);
    if (got < 0) {
        ae_free(buffer);
        if (ae_net_tcp_os_timed_out(code)) {
            AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("timed out", line, column) } } };
            return out;
        }
        ae_net_tcp_fail("udp_recv_timeout", code, line, column);
    }
    buffer[got] = 0;
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { { buffer, got } } } };
    return out;
}
static ae_string ae_net_udp_recv_from(int64_t handle, int64_t limit, size_t line, size_t column) {
    if (handle == 0) ae_fail("udp_recv_from on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail("udp_recv_from expects a limit in 1..1048576", line, column);
    char *buffer = ae_alloc((size_t)limit + 1, line, column);
    const int64_t got = ae_net_tcp_os_recvfrom((ae_net_tcp_socket)(intptr_t)handle, buffer, limit);
    if (got < 0) { ae_free(buffer); ae_net_tcp_fail("udp_recv_from", ae_net_tcp_last_error(), line, column); }
    buffer[got] = 0;
    ae_string out;
    out.ptr = buffer;
    out.len = got;
    return out;
}
// unit: -

// ---- JSON reader (ADR-26) ---------------------------------------------------
// A path query, not a document model: one call selects one value and reports it
// as text, an integer or a boolean. The document is rescanned per call, which is
// the right trade for config-sized input and keeps JSON out of the type system:
// there is no container type to own, borrow or release.
#define AE_JSON_OK 0
#define AE_JSON_SYNTAX 1
#define AE_JSON_MISSING 2
#define AE_JSON_EXPECTED 3
#define AE_JSON_DEPTH 64
#define AE_JSON_STRING 0
#define AE_JSON_NUMBER 1
#define AE_JSON_BOOL 2
#define AE_JSON_NULL 3
#define AE_JSON_ARRAY 4
#define AE_JSON_OBJECT 5

static void ae_json_ws(const char *t, int64_t n, int64_t *i) {
    while (*i < n) {
        const char c = t[*i];
        if (c != ' ' && c != '\t' && c != '\n' && c != '\r') break;
        *i += 1;
    }
}
static int ae_json_hex(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}
static int ae_json_utf8(char *out, unsigned cp) {
    if (cp < 0x80u) { out[0] = (char)cp; return 1; }
    if (cp < 0x800u) { out[0] = (char)(0xC0u | (cp >> 6)); out[1] = (char)(0x80u | (cp & 0x3Fu)); return 2; }
    if (cp < 0x10000u) { out[0] = (char)(0xE0u | (cp >> 12)); out[1] = (char)(0x80u | ((cp >> 6) & 0x3Fu)); out[2] = (char)(0x80u | (cp & 0x3Fu)); return 3; }
    out[0] = (char)(0xF0u | (cp >> 18)); out[1] = (char)(0x80u | ((cp >> 12) & 0x3Fu)); out[2] = (char)(0x80u | ((cp >> 6) & 0x3Fu)); out[3] = (char)(0x80u | (cp & 0x3Fu)); return 4;
}
static int ae_json_skip_string(const char *t, int64_t n, int64_t *i) {
    if (*i >= n || t[*i] != '"') return 0;
    int64_t j = *i + 1;
    while (j < n) {
        const unsigned char c = (unsigned char)t[j];
        if (c == '"') { *i = j + 1; return 1; }
        if (c == '\\') { j += 2; continue; }
        if (c < 0x20u) return 0;
        j += 1;
    }
    return 0;
}
static int ae_json_skip_value(const char *t, int64_t n, int64_t *i, int depth) {
    if (depth > AE_JSON_DEPTH) return 0;
    ae_json_ws(t, n, i);
    if (*i >= n) return 0;
    const char c = t[*i];
    if (c == '"') return ae_json_skip_string(t, n, i);
    if (c == '{' || c == '[') {
        const char close = c == '{' ? '}' : ']';
        *i += 1;
        ae_json_ws(t, n, i);
        if (*i < n && t[*i] == close) { *i += 1; return 1; }
        for (;;) {
            ae_json_ws(t, n, i);
            if (c == '{') {
                if (!ae_json_skip_string(t, n, i)) return 0;
                ae_json_ws(t, n, i);
                if (*i >= n || t[*i] != ':') return 0;
                *i += 1;
            }
            if (!ae_json_skip_value(t, n, i, depth + 1)) return 0;
            ae_json_ws(t, n, i);
            if (*i >= n) return 0;
            if (t[*i] == ',') { *i += 1; continue; }
            if (t[*i] == close) { *i += 1; return 1; }
            return 0;
        }
    }
    // A bare token: number, true, false or null. Its end is punctuation or space.
    const int64_t start = *i;
    while (*i < n) {
        const char d = t[*i];
        if (d == ',' || d == '}' || d == ']' || d == ' ' || d == '\t' || d == '\r' || d == '\n') break;
        *i += 1;
    }
    return *i > start;
}
// Decodes one JSON string at *i into an owned string, resolving escapes (and
// surrogate pairs) so the language never sees a \uXXXX sequence.
static int ae_json_decode(const char *t, int64_t n, int64_t *i, ae_string *out, size_t line, size_t column) {
    if (*i >= n || t[*i] != '"') return 0;
    int64_t j = *i + 1;
    while (j < n) {
        const unsigned char c = (unsigned char)t[j];
        if (c == '"') break;
        if (c == '\\') { j += 2; continue; }
        if (c < 0x20u) return 0;
        j += 1;
    }
    if (j >= n) return 0;
    const int64_t raw = j - (*i + 1);
    char *buffer = ae_alloc((size_t)raw + 1, line, column);
    int64_t s = *i + 1;
    int64_t k = 0;
    while (s < j) {
        const unsigned char c = (unsigned char)t[s];
        if (c != '\\') { buffer[k] = (char)c; k += 1; s += 1; continue; }
        s += 1;
        if (s >= j) { ae_free(buffer); return 0; }
        const char e = t[s];
        s += 1;
        switch (e) {
            case '"': buffer[k] = '"'; k += 1; break;
            case '\\': buffer[k] = '\\'; k += 1; break;
            case '/': buffer[k] = '/'; k += 1; break;
            case 'b': buffer[k] = '\b'; k += 1; break;
            case 'f': buffer[k] = '\f'; k += 1; break;
            case 'n': buffer[k] = '\n'; k += 1; break;
            case 'r': buffer[k] = '\r'; k += 1; break;
            case 't': buffer[k] = '\t'; k += 1; break;
            case 'u': {
                unsigned cp = 0;
                if (s + 4 > j) { ae_free(buffer); return 0; }
                for (int d = 0; d < 4; d++) {
                    const int v = ae_json_hex(t[s + d]);
                    if (v < 0) { ae_free(buffer); return 0; }
                    cp = (cp << 4) | (unsigned)v;
                }
                s += 4;
                if (cp >= 0xD800u && cp <= 0xDBFFu && s + 6 <= j && t[s] == '\\' && t[s + 1] == 'u') {
                    unsigned low = 0;
                    int ok = 1;
                    for (int d = 0; d < 4; d++) {
                        const int v = ae_json_hex(t[s + 2 + d]);
                        if (v < 0) { ok = 0; break; }
                        low = (low << 4) | (unsigned)v;
                    }
                    if (ok && low >= 0xDC00u && low <= 0xDFFFu) {
                        cp = 0x10000u + ((cp - 0xD800u) << 10) + (low - 0xDC00u);
                        s += 6;
                    }
                }
                // A NUL would end the string early for every C consumer.
                if (cp == 0) { ae_free(buffer); return 0; }
                k += ae_json_utf8(buffer + k, cp);
                break;
            }
            default: ae_free(buffer); return 0;
        }
    }
    buffer[k] = 0;
    out->ptr = buffer;
    out->len = k;
    *i = j + 1;
    return 1;
}
static int ae_json_kind(const char *t, int64_t n, int64_t start) {
    if (start >= n) return -1;
    const char c = t[start];
    if (c == '"') return AE_JSON_STRING;
    if (c == '{') return AE_JSON_OBJECT;
    if (c == '[') return AE_JSON_ARRAY;
    if (c == 't' || c == 'f') return AE_JSON_BOOL;
    if (c == 'n') return AE_JSON_NULL;
    return AE_JSON_NUMBER;
}
static const char *ae_json_kind_name(int kind) {
    switch (kind) {
        case AE_JSON_STRING: return "a string";
        case AE_JSON_NUMBER: return "a number";
        case AE_JSON_BOOL: return "a boolean";
        case AE_JSON_NULL: return "null";
        case AE_JSON_ARRAY: return "an array";
        case AE_JSON_OBJECT: return "an object";
        default: return "nothing";
    }
}
// Locates one member inside the object at *pos, leaving its value span in
// *vs/*ve. *found separates "no such member" from "not an object at all".
static int ae_json_member(const char *t, int64_t n, int64_t *pos, const char *key, int64_t key_len, int64_t *vs, int64_t *ve, int *found, size_t line, size_t column) {
    *found = 0;
    int64_t i = *pos;
    if (i >= n || t[i] != '{') return 0;
    i += 1;
    ae_json_ws(t, n, &i);
    if (i < n && t[i] == '}') { *pos = i + 1; return 1; }
    for (;;) {
        ae_json_ws(t, n, &i);
        if (i >= n || t[i] != '"') return 0;
        // Fast path: unescaped keys can be matched directly without heap allocation.
        int64_t j = i + 1;
        int has_escape = 0;
        while (j < n) {
            const unsigned char ch = (unsigned char)t[j];
            if (ch == '"') break;
            if (ch == '\\') { has_escape = 1; break; }
            if (ch < 0x20u) return 0;
            j += 1;
        }
        int match = 0;
        if (!has_escape) {
            if (j >= n) return 0;
            const int64_t raw_len = j - (i + 1);
            match = raw_len == key_len && (key_len == 0 || memcmp(t + i + 1, key, (size_t)key_len) == 0);
            i = j + 1;
        } else {
            ae_string name;
            if (!ae_json_decode(t, n, &i, &name, line, column)) return 0;
            match = name.len == key_len && memcmp(name.ptr, key, (size_t)key_len) == 0;
            ae_str_release(&name);
        }
        ae_json_ws(t, n, &i);
        if (i >= n || t[i] != ':') return 0;
        i += 1;
        ae_json_ws(t, n, &i);
        const int64_t start = i;
        if (!ae_json_skip_value(t, n, &i, 0)) return 0;
        if (match) { *vs = start; *ve = i; *found = 1; return 1; }
        ae_json_ws(t, n, &i);
        if (i >= n) return 0;
        if (t[i] == ',') { i += 1; continue; }
        if (t[i] == '}') { *pos = i + 1; return 1; }
        return 0;
    }
}
static int ae_json_element(const char *t, int64_t n, int64_t *pos, int64_t index, int64_t *vs, int64_t *ve, int *found) {
    *found = 0;
    int64_t i = *pos;
    if (i >= n || t[i] != '[') return 0;
    i += 1;
    ae_json_ws(t, n, &i);
    if (i < n && t[i] == ']') { *pos = i + 1; return 1; }
    int64_t k = 0;
    for (;;) {
        ae_json_ws(t, n, &i);
        const int64_t start = i;
        if (!ae_json_skip_value(t, n, &i, 0)) return 0;
        if (k == index) { *vs = start; *ve = i; *found = 1; return 1; }
        k += 1;
        ae_json_ws(t, n, &i);
        if (i >= n) return 0;
        if (t[i] == ',') { i += 1; continue; }
        if (t[i] == ']') { *pos = i + 1; return 1; }
        return 0;
    }
}
// Validates the path on its own first, so a typo in the path is reported as a
// path error even when the document would have failed on the same segment.
static int ae_json_path_check(const char *path, int64_t plen, char *why, size_t why_cap) {
    int64_t p = 0;
    while (p < plen) {
        if (path[p] == '[') {
            const int64_t open = p;
            p += 1;
            int digits = 0;
            while (p < plen && path[p] >= '0' && path[p] <= '9') { p += 1; digits += 1; }
            if (digits == 0 || p >= plen || path[p] != ']') {
                snprintf(why, why_cap, "path index at byte %lld needs digits and a closing ']'", (long long)open);
                return 0;
            }
            p += 1;
            if (p < plen && path[p] == '.') {
                p += 1;
                if (p >= plen) { snprintf(why, why_cap, "path ends with '.'"); return 0; }
            }
            continue;
        }
        const int64_t kstart = p;
        while (p < plen && path[p] != '.' && path[p] != '[') p += 1;
        if (p == kstart) {
            snprintf(why, why_cap, "path has an empty segment at byte %lld", (long long)kstart);
            return 0;
        }
        if (p < plen && path[p] == '.') {
            p += 1;
            if (p >= plen) { snprintf(why, why_cap, "path ends with '.'"); return 0; }
        }
    }
    return 1;
}
// Path grammar: `key`, `key.sub`, `key[2].sub`, `[0].key`. A segment is a run of
// bytes up to the next '.' or '['; keys are compared after unescaping.
static int ae_json_locate(const char *t, int64_t n, const char *path, int64_t plen, int64_t *vs, int64_t *ve, int *kind, char *why, size_t why_cap, size_t line, size_t column) {
    if (!ae_json_path_check(path, plen, why, why_cap)) return AE_JSON_SYNTAX;
    int64_t pos = 0;
    ae_json_ws(t, n, &pos);
    const int64_t start0 = pos;
    if (!ae_json_skip_value(t, n, &pos, 0)) {
        snprintf(why, why_cap, "JSON syntax error near byte %lld", (long long)start0);
        return AE_JSON_SYNTAX;
    }
    int64_t start = start0;
    int64_t end = pos;
    int current = ae_json_kind(t, n, start);
    int64_t p = 0;
    while (p < plen) {
        if (path[p] == '[') {
            const int64_t open = p;
            p += 1;
            int64_t index = 0;
            int digits = 0;
            while (p < plen && path[p] >= '0' && path[p] <= '9' && digits < 10) { index = index * 10 + (path[p] - '0'); p += 1; digits += 1; }
            if (digits == 0 || p >= plen || path[p] != ']') {
                snprintf(why, why_cap, "path index at byte %lld needs digits and a closing ']'", (long long)open);
                return AE_JSON_SYNTAX;
            }
            p += 1;
            if (current != AE_JSON_ARRAY) {
                snprintf(why, why_cap, "path segment [%lld] needs an array, found %s", (long long)index, ae_json_kind_name(current));
                return AE_JSON_EXPECTED;
            }
            int64_t cursor = start;
            int found = 0;
            if (!ae_json_element(t, n, &cursor, index, &start, &end, &found)) {
                snprintf(why, why_cap, "JSON syntax error while reading an array element");
                return AE_JSON_SYNTAX;
            }
            if (!found) {
                snprintf(why, why_cap, "path segment [%lld] is past the end of the array", (long long)index);
                return AE_JSON_MISSING;
            }
        } else {
            const int64_t kstart = p;
            while (p < plen && path[p] != '.' && path[p] != '[') p += 1;
            const int64_t klen = p - kstart;
            if (klen == 0) {
                snprintf(why, why_cap, "path has an empty segment at byte %lld", (long long)kstart);
                return AE_JSON_SYNTAX;
            }
            if (current != AE_JSON_OBJECT) {
                snprintf(why, why_cap, "path segment '%.*s' needs an object, found %s", (int)klen, path + kstart, ae_json_kind_name(current));
                return AE_JSON_EXPECTED;
            }
            int64_t cursor = start;
            int found = 0;
            if (!ae_json_member(t, n, &cursor, path + kstart, klen, &start, &end, &found, line, column)) {
                snprintf(why, why_cap, "JSON syntax error while reading a member");
                return AE_JSON_SYNTAX;
            }
            if (!found) {
                snprintf(why, why_cap, "no member named '%.*s'", (int)klen, path + kstart);
                return AE_JSON_MISSING;
            }
        }
        current = ae_json_kind(t, n, start);
        if (p < plen) {
            if (path[p] != '.' && path[p] != '[') {
                snprintf(why, why_cap, "path segment ends unexpectedly at byte %lld", (long long)p);
                return AE_JSON_SYNTAX;
            }
            if (path[p] == '.') {
                p += 1;
                if (p >= plen) {
                    snprintf(why, why_cap, "path ends with '.'");
                    return AE_JSON_SYNTAX;
                }
            }
        }
    }
    *vs = start;
    *ve = end;
    *kind = current;
    return AE_JSON_OK;
}
static int ae_json_count(const char *t, int64_t n, int64_t start, int kind) {
    int64_t i = start + 1;
    int64_t count = 0;
    const char close = kind == AE_JSON_OBJECT ? '}' : ']';
    ae_json_ws(t, n, &i);
    if (i < n && t[i] == close) return 0;
    for (;;) {
        ae_json_ws(t, n, &i);
        if (kind == AE_JSON_OBJECT) {
            if (!ae_json_skip_string(t, n, &i)) return -1;
            ae_json_ws(t, n, &i);
            if (i >= n || t[i] != ':') return -1;
            i += 1;
        }
        if (!ae_json_skip_value(t, n, &i, 0)) return -1;
        count += 1;
        ae_json_ws(t, n, &i);
        if (i >= n) return -1;
        if (t[i] == ',') { i += 1; continue; }
        if (t[i] == close) return count;
        return -1;
    }
}
static AE_READ_RESULT ae_json_get(const char *doc_text, int64_t doc_size, const char *path_text, int64_t path_size, size_t line, size_t column) {
    const ae_strview doc = { doc_text, doc_size };
    const ae_strview path = { path_text, path_size };

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    if (ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) != AE_JSON_OK) {
        AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from(why, line, column) } } };
        return out;
    }
    ae_string value;
    if (kind == AE_JSON_STRING) {
        int64_t at = vs;
        if (!ae_json_decode(doc.ptr, doc.len, &at, &value, line, column)) {
            AE_READ_RESULT out = { AE_READ_ERR, { .v1 = { ae_str_from("JSON string could not be decoded", line, column) } } };
            return out;
        }
    } else {
        value = ae_str_from_len(doc.ptr + vs, ve - vs, line, column);
    }
    AE_READ_RESULT out = { AE_READ_OK, { .v0 = { value } } };
    return out;
}
static AE_INT_RESULT ae_json_int(const char *doc_text, int64_t doc_size, const char *path_text, int64_t path_size, size_t line, size_t column) {
    const ae_strview doc = { doc_text, doc_size };
    const ae_strview path = { path_text, path_size };

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    if (ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) != AE_JSON_OK) {
        AE_INT_RESULT out = { AE_INT_ERR, { .v1 = { ae_str_from(why, line, column) } } };
        return out;
    }
    if (kind != AE_JSON_NUMBER) {
        snprintf(why, sizeof why, "'%.*s' is %s, not a number", (int)path.len, path.ptr, ae_json_kind_name(kind));
        AE_INT_RESULT out = { AE_INT_ERR, { .v1 = { ae_str_from(why, line, column) } } };
        return out;
    }
    int64_t i = vs;
    int negative = 0;
    if (i < ve && doc.ptr[i] == '-') { negative = 1; i += 1; }
    if (i >= ve) {
        snprintf(why, sizeof why, "'%.*s' is not an integer", (int)path.len, path.ptr);
        AE_INT_RESULT out = { AE_INT_ERR, { .v1 = { ae_str_from(why, line, column) } } };
        return out;
    }
    int64_t value = 0;
    for (; i < ve; i++) {
        const char d = doc.ptr[i];
        if (d < '0' || d > '9') {
            // A fraction or exponent is a real number; this reader has no float type.
            snprintf(why, sizeof why, "'%.*s' is not an integer", (int)path.len, path.ptr);
            AE_INT_RESULT out = { AE_INT_ERR, { .v1 = { ae_str_from(why, line, column) } } };
            return out;
        }
        const int digit = d - '0';
        if (value > (INT64_MAX - digit) / 10) {
            snprintf(why, sizeof why, "'%.*s' does not fit in i64", (int)path.len, path.ptr);
            AE_INT_RESULT out = { AE_INT_ERR, { .v1 = { ae_str_from(why, line, column) } } };
            return out;
        }
        value = value * 10 + digit;
    }
    AE_INT_RESULT out = { AE_INT_OK, { .v0 = { negative ? -value : value } } };
    return out;
}
static AE_BOOL_RESULT ae_json_bool(const char *doc_text, int64_t doc_size, const char *path_text, int64_t path_size, size_t line, size_t column) {
    const ae_strview doc = { doc_text, doc_size };
    const ae_strview path = { path_text, path_size };

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    if (ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) != AE_JSON_OK) {
        AE_BOOL_RESULT out = { AE_BOOL_ERR, { .v1 = { ae_str_from(why, line, column) } } };
        return out;
    }
    const int64_t width = ve - vs;
    bool value = false;
    if (kind == AE_JSON_BOOL && width == 4 && memcmp(doc.ptr + vs, "true", 4) == 0) value = true;
    else if (!(kind == AE_JSON_BOOL && width == 5 && memcmp(doc.ptr + vs, "false", 5) == 0)) {
        snprintf(why, sizeof why, "'%.*s' is %s, not a boolean", (int)path.len, path.ptr, ae_json_kind_name(kind));
        AE_BOOL_RESULT out = { AE_BOOL_ERR, { .v1 = { ae_str_from(why, line, column) } } };
        return out;
    }
    AE_BOOL_RESULT out = { AE_BOOL_OK, { .v0 = { value } } };
    return out;
}
static AE_INT_RESULT ae_json_len(const char *doc_text, int64_t doc_size, const char *path_text, int64_t path_size, size_t line, size_t column) {
    const ae_strview doc = { doc_text, doc_size };
    const ae_strview path = { path_text, path_size };

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    if (ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) != AE_JSON_OK) {
        AE_INT_RESULT out = { AE_INT_ERR, { .v1 = { ae_str_from(why, line, column) } } };
        return out;
    }
    if (kind != AE_JSON_ARRAY && kind != AE_JSON_OBJECT) {
        snprintf(why, sizeof why, "'%.*s' is %s; only arrays and objects have a member count", (int)path.len, path.ptr, ae_json_kind_name(kind));
        AE_INT_RESULT out = { AE_INT_ERR, { .v1 = { ae_str_from(why, line, column) } } };
        return out;
    }
    const int64_t count = ae_json_count(doc.ptr, doc.len, vs, kind);
    if (count < 0) {
        AE_INT_RESULT out = { AE_INT_ERR, { .v1 = { ae_str_from("JSON syntax error while counting members", line, column) } } };
        return out;
    }
    AE_INT_RESULT out = { AE_INT_OK, { .v0 = { count } } };
    return out;
}
static bool ae_json_has(const char *doc_text, int64_t doc_size, const char *path_text, int64_t path_size, size_t line, size_t column) {
    const ae_strview doc = { doc_text, doc_size };
    const ae_strview path = { path_text, path_size };

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    return ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) == AE_JSON_OK;
}

// ---- Child processes (ADR-29) ----------------------------------------------
// The child's stdout and stderr share one pipe: a program that reports its
// failure on stderr still comes back in the order it was written, and the
// parent never has to drain two pipes at once (which deadlocks as soon as one
// of them fills). A non-zero exit status is a result, not an error.
static AE_COMMAND_RESULT ae_command_failed(ae_string message) {
    AE_COMMAND_RESULT out = { AE_COMMAND_ERR, { .v1 = { message } } };
    return out;
}
#ifndef _WIN32
static AE_COMMAND_RESULT ae_run_command(const char *program, const ae_strvec *args, size_t line, size_t column) {
    int fds[2];
    if (pipe(fds) != 0) return ae_command_failed(ae_io_message(errno, line, column));
    // A second pipe carries the exec failure back: closing on exec (CLOEXEC)
    // turns "exec worked" into EOF, so the parent can tell "could not start the
    // program" apart from "the program chose to exit 127".
    int errors[2];
    if (pipe(errors) != 0) {
        const int code = errno;
        close(fds[0]);
        close(fds[1]);
        return ae_command_failed(ae_io_message(code, line, column));
    }
    (void)fcntl(errors[1], F_SETFD, FD_CLOEXEC);
    const pid_t pid = fork();
    if (pid < 0) {
        const int code = errno;
        close(fds[0]);
        close(fds[1]);
        close(errors[0]);
        close(errors[1]);
        return ae_command_failed(ae_io_message(code, line, column));
    }
    if (pid == 0) {
        // Child: point both streams at the pipe, then become the program.
        // _exit skips the parent's stdio buffers and atexit work.
        if (dup2(fds[1], STDOUT_FILENO) < 0 || dup2(fds[1], STDERR_FILENO) < 0) _exit(127);
        close(fds[0]);
        close(fds[1]);
        close(errors[0]);
        char **argv = ae_alloc_try(sizeof(char *) * (size_t)(args->len + 2));
        if (!argv) _exit(127);
        argv[0] = (char *)program;
        for (int64_t i = 0; i < args->len; i++) argv[i + 1] = args->data[i].ptr;
        argv[args->len + 1] = NULL;
        execvp(program, argv);
        const int code = errno;
        (void)!write(errors[1], &code, sizeof code);
        _exit(127);
    }
    close(fds[1]);
    close(errors[1]);
    int exec_error = 0;
    ssize_t reported = 0;
    do {
        reported = read(errors[0], &exec_error, sizeof exec_error);
    } while (reported < 0 && errno == EINTR);
    close(errors[0]);
    if (reported == (ssize_t)sizeof exec_error) {
        close(fds[0]);
        int ignored = 0;
        while (waitpid(pid, &ignored, 0) < 0 && errno == EINTR) {}
        return ae_command_failed(ae_status_message("cannot start the program", (unsigned long)exec_error, line, column));
    }
    int64_t capacity = 4096;
    int64_t length = 0;
    char *buffer = ae_alloc((size_t)capacity + 1, line, column);
    for (;;) {
        if (length == capacity) {
            char *grown = ae_alloc((size_t)capacity * 2 + 1, line, column);
            memcpy(grown, buffer, (size_t)length);
            ae_free(buffer);
            buffer = grown;
            capacity = capacity * 2;
        }
        const ssize_t got = read(fds[0], buffer + length, (size_t)(capacity - length));
        if (got < 0) {
            if (errno == EINTR) continue;
            const int code = errno;
            ae_free(buffer);
            close(fds[0]);
            return ae_command_failed(ae_io_message(code, line, column));
        }
        if (got == 0) break;
        length += got;
    }
    close(fds[0]);
    buffer[length] = 0;
    int status = 0;
    for (;;) {
        if (waitpid(pid, &status, 0) >= 0) break;
        if (errno != EINTR) {
            const int code = errno;
            ae_free(buffer);
            return ae_command_failed(ae_io_message(code, line, column));
        }
    }
    // A signal is reported the way a shell reports it (128 + number), so the
    // caller sees one integer either way.
    const int64_t code = WIFEXITED(status) ? (int64_t)WEXITSTATUS(status)
                                           : (int64_t)(128 + (WIFSIGNALED(status) ? WTERMSIG(status) : 0));
    ae_string output = { buffer, length };
    AE_COMMAND_RESULT out = { AE_COMMAND_OK, { .v0 = { { code, output } } } };
    return out;
}
#else
static AE_COMMAND_RESULT ae_run_command(const char *program, const ae_strvec *args, size_t line, size_t column) { /* win32-header */
    // Quotes and trailing backslashes are refused instead of escaped: guessing
    // CreateProcess's quoting rules wrong silently changes what the child runs.
    for (int64_t i = 0; i < args->len; i++) {
        const ae_string arg = args->data[i];
        for (int64_t k = 0; k < arg.len; k++) {
            if (arg.ptr[k] == '"') return ae_command_failed(ae_str_from("command arguments must not contain a double quote", line, column));
        }
        if (arg.len > 0 && arg.ptr[arg.len - 1] == '\\') return ae_command_failed(ae_str_from("command arguments must not end with a backslash", line, column));
    }
    for (const char *c = program; *c; c++) {
        if (*c == '"') return ae_command_failed(ae_str_from("the program name must not contain a double quote", line, column));
    }
    // Build the command line in UTF-8 first: the quoting characters are ASCII,
    // so one conversion at the end is enough.
    int64_t width = (int64_t)strlen(program) + 3;
    for (int64_t i = 0; i < args->len; i++) width += args->data[i].len + 3;
    char *command = ae_alloc((size_t)width, line, column);
    int64_t at = 0;
    command[at++] = '"';
    for (const char *c = program; *c; c++) command[at++] = *c;
    command[at++] = '"';
    for (int64_t i = 0; i < args->len; i++) {
        const ae_string arg = args->data[i];
        int spaced = 0;
        for (int64_t k = 0; k < arg.len; k++) {
            if (arg.ptr[k] == ' ' || arg.ptr[k] == '\t') { spaced = 1; break; }
        }
        // Quote only what has to be quoted. A shell that re-parses its own
        // command line treats a quoted flag as part of the command name, so
        // quoting every argument breaks the commonest helper program there is.
        command[at++] = ' ';
        if (spaced) command[at++] = '"';
        memcpy(command + at, arg.ptr, (size_t)arg.len);
        at += arg.len;
        if (spaced) command[at++] = '"';
    }
    command[at] = 0;

    SECURITY_ATTRIBUTES sa;
    ZeroMemory(&sa, sizeof sa);
    sa.nLength = sizeof sa;
    sa.bInheritHandle = TRUE;
    HANDLE read_end = NULL;
    HANDLE write_end = NULL;
    if (!CreatePipe(&read_end, &write_end, &sa, 0)) {
        ae_free(command);
        return ae_command_failed(ae_status_message("cannot create a pipe", (unsigned long)GetLastError(), line, column));
    }
    SetHandleInformation(read_end, HANDLE_FLAG_INHERIT, 0);
    STARTUPINFOW si;
    ZeroMemory(&si, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdOutput = write_end;
    si.hStdError = write_end;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    PROCESS_INFORMATION pi;
    ZeroMemory(&pi, sizeof pi);
    wchar_t *wide = ae_widen(command);
    ae_free(command);
    if (!wide) {
        CloseHandle(read_end);
        CloseHandle(write_end);
        return ae_command_failed(ae_str_from("out of memory", line, column));
    }
    const BOOL started = CreateProcessW(NULL, wide, NULL, NULL, TRUE, CREATE_NO_WINDOW, NULL, NULL, &si, &pi);
    const DWORD failure = started ? 0 : GetLastError();
    ae_free(wide);
    CloseHandle(write_end);
    if (!started) {
        CloseHandle(read_end);
        return ae_command_failed(ae_status_message("cannot start the program", (unsigned long)failure, line, column));
    }
    CloseHandle(pi.hThread);
    int64_t capacity = 4096;
    int64_t length = 0;
    char *buffer = ae_alloc((size_t)capacity + 1, line, column);
    for (;;) {
        if (length == capacity) {
            char *grown = ae_alloc((size_t)capacity * 2 + 1, line, column);
            memcpy(grown, buffer, (size_t)length);
            ae_free(buffer);
            buffer = grown;
            capacity = capacity * 2;
        }
        DWORD got = 0;
        const int64_t room = capacity - length;
        if (!ReadFile(read_end, buffer + length, (DWORD)(room > 0x7FFFFFFF ? 0x7FFFFFFF : room), &got, NULL)) {
            const DWORD code = GetLastError();
            if (code == ERROR_BROKEN_PIPE) break;
            ae_free(buffer);
            CloseHandle(read_end);
            CloseHandle(pi.hProcess);
            return ae_command_failed(ae_status_message("cannot read the program output", (unsigned long)code, line, column));
        }
        if (got == 0) break;
        length += (int64_t)got;
    }
    CloseHandle(read_end);
    buffer[length] = 0;
    WaitForSingleObject(pi.hProcess, INFINITE);
    DWORD status = 0;
    GetExitCodeProcess(pi.hProcess, &status);
    CloseHandle(pi.hProcess);
    ae_string output = { buffer, length };
    AE_COMMAND_RESULT out = { AE_COMMAND_OK, { .v0 = { { (int64_t)status, output } } } };
    return out;
}
#endif
// ---- M2.12 U7 exposure trampoline ------------------------------------------
// The corpus test exposes `test_add` with #[no_mangle]; this trampoline
// calls it the way a real C caller would — through a foreign declaration
// of a symbol defined later in the same translation unit. Scalars only:
// a struct-parameter trampoline needs the user struct's type, which the
// runtime text cannot name (it precedes the user section).
// Static: the pruner keeps it only when a program actually calls it, so
// the `test_add` reference ships with the corpus test alone.
static int64_t ae_exposure_trampoline(int64_t a, int64_t b) {
    extern int64_t test_add(int64_t a, int64_t b);
    return test_add(a, b);
}

// ---- ADR-0208 slice 1: ae-side allocator bridge -------------------------
// The self-hosted containers declare the allocator extern "C" from ae
// source (std/vec.ae and friends). The runtime's own allocator family uses
// size_t and internal linkage, so an ae declaration's emitted prototype
// (int64_t everywhere) cannot match it directly; these wrappers carry
// int64_t signatures and follow the U7 trampoline precedent — static, same
// translation unit, retained by the pruner whenever a declaration
// references the symbol.
static int64_t *ae_std_alloc(int64_t size, int64_t line, int64_t column) {
    return ae_alloc((size_t)size, (size_t)line, (size_t)column);
}
static int64_t *ae_std_free(int64_t *block) {
    ae_free(block);
    return block;
}

// Aligned variant for the language-visible Allocator surface (SA-5). The base
// pointer sits in a header before the aligned block, so the matching free is
// portable and never crosses the plain `ae_std_free` path.
static int64_t *ae_std_alloc_aligned(int64_t size, int64_t align, int64_t line, int64_t column) {
    if (size < 0) ae_fail("out of memory", (size_t)line, (size_t)column);
    size_t alignment = align < 1 ? 1u : (size_t)align;
    if (alignment < sizeof(void *)) alignment = sizeof(void *);
    size_t power = 1u;
    while (power < alignment) {
        if (power > (SIZE_MAX >> 1u)) ae_fail("invalid alignment", (size_t)line, (size_t)column);
        power <<= 1u;
    }
    alignment = power;
    if ((uint64_t)size > (uint64_t)SIZE_MAX - (uint64_t)alignment - sizeof(void *) - 1u) {
        ae_fail("out of memory", (size_t)line, (size_t)column);
    }
    size_t total = (size_t)size + 1u + alignment + sizeof(void *);
    void *base = malloc(total);
    if (!base) ae_fail("out of memory", (size_t)line, (size_t)column);
    uintptr_t raw = (uintptr_t)base + sizeof(void *);
    uintptr_t aligned = (raw + (alignment - 1u)) & ~(uintptr_t)(alignment - 1u);
    ((void **)aligned)[-1] = base;
    return (int64_t *)aligned;
}
static int64_t *ae_std_free_aligned(int64_t *block) {
    const uintptr_t address = (uintptr_t)block;
    if (block) free(((void **)block)[-1]);
    return (int64_t *)address;
}

// ---- native plugin host -----------------------------------------------------
// A plugin exports `const char *entry(const char *input)`. Both the path and
// the payload are copied at the boundary, so the AE allocator never owns
// memory that belongs to the loaded object.
//
// POSIX isolates every loaded library behind a small worker process. A plugin
// that crashes or hangs therefore terminates only its worker; the host reports
// the failure at the call site before it exits. Windows keeps the in-process
// loader until its process creation and handle-transfer path has native
// verification.
#ifndef _WIN32
#include <sys/wait.h>
#include <signal.h>
#include <poll.h>
#endif
// unit: ae_plugin_open
#define AE_PLUGIN_MAX_SLOTS 32
#define AE_PLUGIN_RESULT_LIMIT (16u * 1024u * 1024u)
#define AE_PLUGIN_DEFAULT_TIMEOUT_MS 30000
#if defined(__GNUC__) || defined(__clang__)
#define AE_PLUGIN_UNUSED __attribute__((unused))
#else
#define AE_PLUGIN_UNUSED
#endif
typedef struct {
    void *library;
    int used;
#ifndef _WIN32
    int cmd_fd;
    int resp_fd;
    int64_t pid;
    char *manifest;
    size_t manifest_len;
#endif
} ae_plugin_slot;
static ae_plugin_slot ae_plugin_slots[AE_PLUGIN_MAX_SLOTS] AE_PLUGIN_UNUSED;
static atomic_flag ae_plugin_table_lock AE_PLUGIN_UNUSED = ATOMIC_FLAG_INIT;

static void ae_plugin_table_acquire(void) {
    while (atomic_flag_test_and_set_explicit(&ae_plugin_table_lock, memory_order_acquire)) {
    }
}
static void ae_plugin_table_release(void) {
    atomic_flag_clear_explicit(&ae_plugin_table_lock, memory_order_release);
}
static size_t ae_plugin_text_length(const char *text) {
    const size_t limit = AE_PLUGIN_RESULT_LIMIT;
    size_t length = 0;
    while (length <= limit && text[length]) length++;
    return length;
}
static int ae_plugin_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_PLUGIN_MAX_SLOTS) return -1;
    if (!ae_plugin_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}
static char *ae_plugin_cstr(ae_strview text) {
    char *out = ae_alloc_try((size_t)text.len + 1u);
    if (!out) ae_fail("out of memory", 0, 0);
    if (text.len > 0) memcpy(out, text.ptr, (size_t)text.len);
    out[text.len] = 0;
    return out;
}
#ifndef _WIN32
static int ae_plugin_timeout_ms(void) {
    const char *raw = getenv("AE_PLUGIN_TIMEOUT_MS");
    if (!raw || !*raw) return AE_PLUGIN_DEFAULT_TIMEOUT_MS;
    char *end = NULL;
    errno = 0;
    const long value = strtol(raw, &end, 10);
    if (errno != 0 || end == raw || *end || value < 1 || value > 3600000) {
        return AE_PLUGIN_DEFAULT_TIMEOUT_MS;
    }
    return (int)value;
}
static int ae_plugin_wait_fd(int fd, short events, int64_t deadline) {
    for (;;) {
        int wait_ms = -1;
        if (deadline > 0) {
            const int64_t remaining = deadline - ae_mono_ms();
            if (remaining <= 0) return 0;
            wait_ms = remaining > INT_MAX ? INT_MAX : (int)remaining;
        }
        struct pollfd item;
        item.fd = fd;
        item.events = events;
        item.revents = 0;
        const int ready = poll(&item, 1, wait_ms);
        if (ready < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (ready == 0) return 0;
        if (item.revents & events) return 1;
        if (item.revents & (POLLERR | POLLHUP | POLLNVAL)) return -1;
    }
}
static int ae_plugin_write_fd(int fd, const void *data, size_t length, int64_t deadline) {
    const char *cursor = (const char *)data;
    while (length > 0) {
        if (ae_plugin_wait_fd(fd, POLLOUT, deadline) != 1) return -1;
        const ssize_t wrote = write(fd, cursor, length);
        if (wrote < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        cursor += (size_t)wrote;
        length -= (size_t)wrote;
    }
    return 0;
}
static int ae_plugin_read_fd(int fd, void *data, size_t length, int64_t deadline) {
    char *cursor = (char *)data;
    while (length > 0) {
        if (ae_plugin_wait_fd(fd, POLLIN, deadline) != 1) return -1;
        const ssize_t got = read(fd, cursor, length);
        if (got < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (got == 0) return 0;
        cursor += (size_t)got;
        length -= (size_t)got;
    }
    return 1;
}
static int ae_plugin_worker_send(int fd, uint32_t status, const char *text) {
    const size_t length = text ? strlen(text) : 0;
    if (length > AE_PLUGIN_RESULT_LIMIT) return -1;
    uint32_t header[2];
    header[0] = status;
    header[1] = (uint32_t)length;
    if (ae_plugin_write_fd(fd, header, sizeof header, 0) != 0) return -1;
    if (length > 0 && ae_plugin_write_fd(fd, text, length, 0) != 0) return -1;
    return 0;
}
static int ae_plugin_worker_main(const char *cmd_arg, const char *resp_arg, const char *path) {
    char *end = NULL;
    errno = 0;
    const long cmd_fd = strtol(cmd_arg, &end, 10);
    if (errno != 0 || end == cmd_arg || *end || cmd_fd < 0 || cmd_fd > INT_MAX) return 2;
    errno = 0;
    const long resp_fd = strtol(resp_arg, &end, 10);
    if (errno != 0 || end == resp_arg || *end || resp_fd < 0 || resp_fd > INT_MAX) return 2;
    if (!freopen("/dev/null", "w", stdout)) return 2;
    if (!freopen("/dev/null", "w", stderr)) return 2;
    void *library = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    if (!library) {
        (void)ae_plugin_worker_send((int)resp_fd, 1, "plugin_open: cannot load the shared library");
        return 1;
    }
    int plugin_abi = 1;
    void *abi_raw = dlsym(library, "ae_plugin_abi_version");
    if (abi_raw) {
        int (*abi_version)(void) = NULL;
        memcpy(&abi_version, &abi_raw, sizeof abi_version);
        plugin_abi = abi_version ? abi_version() : 0;
        if (plugin_abi < 1 || plugin_abi > 2) {
            (void)ae_plugin_worker_send((int)resp_fd, 1, "plugin_open: unsupported plugin ABI");
            (void)dlclose(library);
            return 1;
        }
    }
    void *init_raw = dlsym(library, "ae_plugin_init");
    if (init_raw) {
        int (*initialize)(const char *) = NULL;
        memcpy(&initialize, &init_raw, sizeof initialize);
        if (initialize && initialize("") != 0) {
            (void)ae_plugin_worker_send((int)resp_fd, 1, "plugin_open: plugin initialization failed");
            (void)dlclose(library);
            return 1;
        }
    }
    const char *manifest_text = NULL;
    void *manifest_raw = dlsym(library, "ae_plugin_manifest");
    if (manifest_raw) {
        const char *(*manifest_fn)(void) = NULL;
        memcpy(&manifest_fn, &manifest_raw, sizeof manifest_fn);
        if (manifest_fn) manifest_text = manifest_fn();
    }
    char default_manifest[32];
    if (!manifest_text) {
        snprintf(default_manifest, sizeof default_manifest, "{\"abi\":%d}", plugin_abi);
        manifest_text = default_manifest;
    }
    if (ae_plugin_worker_send((int)resp_fd, 0, manifest_text) != 0) {
        (void)dlclose(library);
        return 1;
    }
    void *v2_raw = dlsym(library, "ae_plugin_call_v2");
    for (;;) {
        uint32_t header[2];
        const int got = ae_plugin_read_fd((int)cmd_fd, header, sizeof header, 0);
        if (got == 0) break;
        if (got < 0) break;
        const size_t symbol_len = header[0];
        const size_t input_len = header[1];
        if (symbol_len > AE_PLUGIN_RESULT_LIMIT || input_len > AE_PLUGIN_RESULT_LIMIT) {
            (void)ae_plugin_worker_send((int)resp_fd, 2, "plugin_call: request exceeds 16 MiB");
            continue;
        }
        char *symbol = (char *)malloc(symbol_len + 1);
        char *input = (char *)malloc(input_len + 1);
        if (!symbol || !input) {
            free(symbol);
            free(input);
            (void)ae_plugin_worker_send((int)resp_fd, 2, "plugin_call: out of memory");
            continue;
        }
        if (symbol_len > 0 && ae_plugin_read_fd((int)cmd_fd, symbol, symbol_len, 0) != 1) {
            free(symbol);
            free(input);
            break;
        }
        if (input_len > 0 && ae_plugin_read_fd((int)cmd_fd, input, input_len, 0) != 1) {
            free(symbol);
            free(input);
            break;
        }
        symbol[symbol_len] = 0;
        input[input_len] = 0;
        const char *result = "";
        if (v2_raw) {
            typedef int (*ae_plugin_v2_entry)(const char *, const char *, const char **);
            ae_plugin_v2_entry entry2 = NULL;
            memcpy(&entry2, &v2_raw, sizeof entry2);
            const char *output = NULL;
            const int plugin_status = entry2(symbol, input, &output);
            if (plugin_status != 0) {
                const char *message = output ? output : "plugin_call: plugin reported an error";
                (void)ae_plugin_worker_send((int)resp_fd, 2, message);
                free(symbol);
                free(input);
                continue;
            }
            result = output ? output : "";
        } else {
            void *raw = dlsym(library, symbol);
            if (!raw) {
                free(symbol);
                free(input);
                (void)ae_plugin_worker_send((int)resp_fd, 2, "plugin_call: the export is missing");
                continue;
            }
            typedef const char *(*ae_plugin_entry)(const char *);
            ae_plugin_entry entry = NULL;
            memcpy(&entry, &raw, sizeof entry);
            result = entry(input);
            if (!result) result = "";
        }
        const size_t result_len = ae_plugin_text_length(result);
        if (result_len > AE_PLUGIN_RESULT_LIMIT) {
            free(symbol);
            free(input);
            (void)ae_plugin_worker_send((int)resp_fd, 2, "plugin_call: result exceeds 16 MiB");
            continue;
        }
        uint32_t result_header[2];
        result_header[0] = 0;
        result_header[1] = (uint32_t)result_len;
        int failed = ae_plugin_write_fd((int)resp_fd, result_header, sizeof result_header, 0) != 0;
        if (!failed && result_len > 0) {
            failed = ae_plugin_write_fd((int)resp_fd, result, result_len, 0) != 0;
        }
        free(symbol);
        free(input);
        if (failed) break;
    }
    void *shutdown_raw = dlsym(library, "ae_plugin_shutdown");
    if (shutdown_raw) {
        void (*shutdown)(void) = NULL;
        memcpy(&shutdown, &shutdown_raw, sizeof shutdown);
        if (shutdown) shutdown();
    }
    (void)dlclose(library);
    return 0;
}
static int ae_plugin_worker_hook(int argc, char **argv) {
    if (argc != 5 || strcmp(argv[1], "--ae-plugin-worker") != 0) return -1;
    return ae_plugin_worker_main(argv[2], argv[3], argv[4]);
}
static int ae_plugin_executable_path(char *buffer, size_t capacity) {
    if (capacity == 0) return -1;
    const ssize_t length = readlink("/proc/self/exe", buffer, capacity - 1);
    if (length >= 0) {
        buffer[(size_t)length] = 0;
        return 0;
    }
    if (ae_argv_g && ae_argc_g > 0 && ae_argv_g[0] && ae_argv_g[0][0]) {
        const size_t source = strlen(ae_argv_g[0]);
        if (source >= capacity) return -1;
        memcpy(buffer, ae_argv_g[0], source + 1);
        return 0;
    }
    return -1;
}
static int ae_plugin_read_reply(int fd, uint32_t *status, char **text, size_t *length, int64_t deadline) {
    uint32_t header[2];
    if (ae_plugin_read_fd(fd, header, sizeof header, deadline) != 1) return -1;
    if (header[1] > AE_PLUGIN_RESULT_LIMIT) return -1;
    char *payload = NULL;
    if (header[1] > 0) {
        payload = (char *)malloc((size_t)header[1] + 1u);
        if (!payload) return -1;
        if (ae_plugin_read_fd(fd, payload, header[1], deadline) != 1) {
            free(payload);
            return -1;
        }
        payload[header[1]] = 0;
    }
    *status = header[0];
    *text = payload;
    *length = header[1];
    return 0;
}
static void ae_plugin_stop_slot_locked(int index, int force) {
    ae_plugin_slot *slot = &ae_plugin_slots[index];
    if (!slot->used) return;
    slot->used = 0;
    free(slot->manifest);
    slot->manifest = NULL;
    slot->manifest_len = 0;
    if (slot->cmd_fd >= 0) {
        (void)close(slot->cmd_fd);
        slot->cmd_fd = -1;
    }
    if (slot->resp_fd >= 0) {
        (void)close(slot->resp_fd);
        slot->resp_fd = -1;
    }
    if (slot->pid > 0) {
        if (force) {
            (void)kill((pid_t)slot->pid, SIGKILL);
            int status = 0;
            (void)waitpid((pid_t)slot->pid, &status, 0);
            slot->pid = 0;
            return;
        }
        const int64_t deadline = ae_mono_ms() + 1000;
        int status = 0;
        while (ae_mono_ms() < deadline) {
            const pid_t waited = waitpid((pid_t)slot->pid, &status, WNOHANG);
            if (waited == (pid_t)slot->pid || (waited < 0 && errno != EINTR)) break;
            (void)poll(NULL, 0, 10);
        }
        if (waitpid((pid_t)slot->pid, &status, WNOHANG) == 0) {
            (void)kill((pid_t)slot->pid, SIGKILL);
            (void)waitpid((pid_t)slot->pid, &status, 0);
        }
        slot->pid = 0;
    }
}
static void ae_plugin_cleanup(void) {
    ae_plugin_table_acquire();
    for (int i = 0; i < AE_PLUGIN_MAX_SLOTS; i++) {
        if (ae_plugin_slots[i].used) ae_plugin_stop_slot_locked(i, 1);
    }
    ae_plugin_table_release();
}
static atomic_flag ae_plugin_cleanup_registered AE_PLUGIN_UNUSED = ATOMIC_FLAG_INIT;
static void ae_plugin_register_cleanup(void) {
    if (!atomic_flag_test_and_set_explicit(&ae_plugin_cleanup_registered, memory_order_acquire)) {
        (void)atexit(ae_plugin_cleanup);
    }
}
#else
static int ae_plugin_worker_hook(int argc, char **argv) {
    (void)argc;
    (void)argv;
    return -1;
}
#endif

static int64_t ae_plugin_open(ae_strview path, size_t line, size_t column) {
    ae_plugin_table_acquire();
    int index = -1;
    for (int i = 0; i < 32; i++) {
        if (!ae_plugin_slots[i].used) { index = i; break; }
    }
    if (index < 0) {
        ae_plugin_table_release();
        ae_fail("plugin_open: too many loaded plugins", line, column);
    }
#ifdef _WIN32
    extern int __stdcall ae_win_plugin_free_library(void *module) __asm__("FreeLibrary"); /* win32-declared */
    char *name = ae_plugin_cstr(path);
    wchar_t *wide = ae_widen(name);
    ae_free(name);
    void *library = NULL;
    if (wide) {
        library = ae_net_win_load_library((const uint16_t *)wide);
        ae_free(wide);
    }
    if (!library) {
        ae_plugin_table_release();
        ae_fail("plugin_open: cannot load the shared library", line, column);
    }
    ae_plugin_slots[index].library = library;
    ae_plugin_slots[index].used = 1;
    ae_plugin_table_release();
    return (int64_t)(index + 1);
#else
    char executable[4096];
    if (ae_plugin_executable_path(executable, sizeof executable) != 0) {
        ae_plugin_table_release();
        ae_fail("plugin_open: cannot determine the host executable", line, column);
    }
    char *name = ae_plugin_cstr(path);
    int command_pipe[2] = { -1, -1 };
    int response_pipe[2] = { -1, -1 };
    if (pipe(command_pipe) != 0 || pipe(response_pipe) != 0) {
        ae_free(name);
        if (command_pipe[0] >= 0) { close(command_pipe[0]); close(command_pipe[1]); }
        if (response_pipe[0] >= 0) { close(response_pipe[0]); close(response_pipe[1]); }
        ae_plugin_table_release();
        ae_fail("plugin_open: cannot create worker pipes", line, column);
    }
    (void)fcntl(command_pipe[0], F_SETFD, FD_CLOEXEC);
    (void)fcntl(command_pipe[1], F_SETFD, FD_CLOEXEC);
    (void)fcntl(response_pipe[0], F_SETFD, FD_CLOEXEC);
    (void)fcntl(response_pipe[1], F_SETFD, FD_CLOEXEC);
    const pid_t child = fork();
    if (child < 0) {
        ae_free(name);
        close(command_pipe[0]);
        close(command_pipe[1]);
        close(response_pipe[0]);
        close(response_pipe[1]);
        ae_plugin_table_release();
        ae_fail("plugin_open: cannot start the plugin worker", line, column);
    }
    if (child == 0) {
        close(command_pipe[1]);
        close(response_pipe[0]);
        char command_arg[32];
        char response_arg[32];
        snprintf(command_arg, sizeof command_arg, "%d", command_pipe[0]);
        snprintf(response_arg, sizeof response_arg, "%d", response_pipe[1]);
        (void)fcntl(command_pipe[0], F_SETFD, 0);
        (void)fcntl(response_pipe[1], F_SETFD, 0);
        char *arguments[] = {
            executable,
            (char *)"--ae-plugin-worker",
            command_arg,
            response_arg,
            name,
            NULL,
        };
        if (strchr(executable, '/')) execv(executable, arguments);
        else execvp(executable, arguments);
        _exit(127);
    }
    close(command_pipe[0]);
    close(response_pipe[1]);
    ae_free(name);
    ae_plugin_slots[index].cmd_fd = command_pipe[1];
    ae_plugin_slots[index].resp_fd = response_pipe[0];
    ae_plugin_slots[index].pid = (int64_t)child;
    ae_plugin_slots[index].used = 1;
    ae_plugin_register_cleanup();
    uint32_t status = 1;
    char *detail = NULL;
    size_t detail_len = 0;
    const int64_t deadline = ae_mono_ms() + ae_plugin_timeout_ms();
    if (ae_plugin_read_reply(response_pipe[0], &status, &detail, &detail_len, deadline) != 0
        || status != 0) {
        const char *message = detail && detail_len > 0 ? detail : "plugin_open: worker did not initialize";
        char copy[256];
        snprintf(copy, sizeof copy, "%s", message);
        free(detail);
        ae_plugin_stop_slot_locked(index, 1);
        ae_plugin_table_release();
        ae_fail(copy, line, column);
    }
    ae_plugin_slots[index].manifest = detail;
    ae_plugin_slots[index].manifest_len = detail_len;
    ae_plugin_table_release();
    return (int64_t)(index + 1);
#endif
}

static ae_string ae_plugin_call(int64_t handle, ae_strview symbol, ae_strview input, size_t line, size_t column) {
    ae_plugin_table_acquire();
    const int index = ae_plugin_slot_of(handle);
    if (index < 0) {
        ae_plugin_table_release();
        ae_fail("plugin_call on a closed handle", line, column);
    }
    if (symbol.len == 9 && memcmp(symbol.ptr, "@manifest", 9) == 0) {
#ifdef _WIN32
        const char *text = "{\"abi\":1}";
        const size_t length = strlen(text);
#else
        const char *text = ae_plugin_slots[index].manifest ? ae_plugin_slots[index].manifest : "{\"abi\":1}";
        const size_t length = ae_plugin_slots[index].manifest ? ae_plugin_slots[index].manifest_len : strlen(text);
#endif
        ae_string out = ae_str_from_len(text, (int64_t)length, line, column);
        ae_plugin_table_release();
        return out;
    }
#ifdef _WIN32
    char *name = ae_plugin_cstr(symbol);
    char *argument = ae_plugin_cstr(input);
    void *raw = ae_net_win_get_proc(ae_plugin_slots[index].library, name);
    if (!raw) {
        ae_free(name);
        ae_free(argument);
        ae_plugin_table_release();
        ae_fail("plugin_call: the export is missing", line, column);
    }
    typedef const char *(*ae_plugin_entry)(const char *);
    ae_plugin_entry entry = NULL;
    memcpy(&entry, &raw, sizeof entry);
    const char *result = entry(argument);
    if (!result) result = "";
    const size_t length = ae_plugin_text_length(result);
    if (length > 16u * 1024u * 1024u) {
        ae_free(name);
        ae_free(argument);
        ae_plugin_table_release();
        ae_fail("plugin_call: result exceeds 16 MiB", line, column);
    }
    ae_string out = ae_str_from_len(result, (int64_t)length, line, column);
    ae_free(name);
    ae_free(argument);
    ae_plugin_table_release();
    return out;
#else
    if (symbol.len < 0 || input.len < 0
        || (uint64_t)symbol.len > AE_PLUGIN_RESULT_LIMIT
        || (uint64_t)input.len > AE_PLUGIN_RESULT_LIMIT) {
        ae_plugin_table_release();
        ae_fail("plugin_call: request exceeds 16 MiB", line, column);
    }
    uint32_t request[2];
    request[0] = (uint32_t)symbol.len;
    request[1] = (uint32_t)input.len;
    const int64_t deadline = ae_mono_ms() + ae_plugin_timeout_ms();
    int failed = ae_plugin_write_fd(ae_plugin_slots[index].cmd_fd, request, sizeof request, deadline) != 0;
    if (!failed && symbol.len > 0) {
        failed = ae_plugin_write_fd(ae_plugin_slots[index].cmd_fd, symbol.ptr, (size_t)symbol.len, deadline) != 0;
    }
    if (!failed && input.len > 0) {
        failed = ae_plugin_write_fd(ae_plugin_slots[index].cmd_fd, input.ptr, (size_t)input.len, deadline) != 0;
    }
    uint32_t status = 2;
    char *detail = NULL;
    size_t detail_len = 0;
    if (!failed) {
        failed = ae_plugin_read_reply(ae_plugin_slots[index].resp_fd, &status, &detail, &detail_len, deadline) != 0;
    }
    if (failed || status != 0) {
        const char *message = failed
            ? "plugin_call: the isolated worker terminated or timed out"
            : (detail && detail_len > 0 ? detail : "plugin_call: worker rejected the request");
        char copy[256];
        snprintf(copy, sizeof copy, "%s", message);
        free(detail);
        ae_plugin_stop_slot_locked(index, 1);
        ae_plugin_table_release();
        ae_fail(copy, line, column);
    }
    ae_string out = ae_str_from_len(detail ? detail : "", (int64_t)detail_len, line, column);
    free(detail);
    ae_plugin_table_release();
    return out;
#endif
}

static int64_t ae_plugin_close(int64_t handle, size_t line, size_t column) {
    (void)line;
    (void)column;
    ae_plugin_table_acquire();
    const int index = ae_plugin_slot_of(handle);
    if (index < 0) {
        ae_plugin_table_release();
        return 0;
    }
#ifdef _WIN32
    void *library = ae_plugin_slots[index].library;
    ae_plugin_slots[index].library = NULL;
    ae_plugin_slots[index].used = 0;
    ae_plugin_table_release();
    extern int __stdcall ae_win_plugin_free_library(void *module) __asm__("FreeLibrary"); /* win32-declared */
    (void)ae_win_plugin_free_library(library);
#else
    ae_plugin_stop_slot_locked(index, 0);
    ae_plugin_table_release();
#endif
    return 0;
}

// unit: ae_legacy_proc_slots
// ---- legacy subprocess and PTY sessions -------------------------------
// The pure runtime and the legacy prefix must expose the same handle
// semantics: three independent streams, reader threads that prevent pipe
// deadlock, a process group/job for tree termination, and non-destructive
// readiness waits.
#ifndef _WIN32
#include <sys/wait.h>
#include <signal.h>
#include <fcntl.h>

typedef struct ae_legacy_proc_stream {
    int fd;
    char *data;
    size_t len;
    size_t cap;
    size_t pos;
    int eof;
    _Atomic int stopping;
    mtx_t lock;
    cnd_t cond;
} ae_legacy_proc_stream;

typedef struct ae_legacy_proc_slot {
    int used;
    int pty;
    pid_t pid;
    int stdin_fd;
    ae_legacy_proc_stream out;
    ae_legacy_proc_stream err;
    thrd_t out_thread;
    thrd_t err_thread;
    int out_thread_valid;
    int err_thread_valid;
    int waited;
    int status;
} ae_legacy_proc_slot;

#define AE_LEGACY_PROC_MAX_SLOTS 32
#if defined(__GNUC__) || defined(__clang__)
#define AE_LEGACY_PROC_UNUSED __attribute__((unused))
#else
#define AE_LEGACY_PROC_UNUSED
#endif
static ae_legacy_proc_slot ae_legacy_proc_slots[AE_LEGACY_PROC_MAX_SLOTS] AE_LEGACY_PROC_UNUSED;

#define AE_LEGACY_PROC_BUFFER_LIMIT (1024u * 1024u)

static int ae_legacy_proc_reader(void *raw) {
    ae_legacy_proc_stream *stream = (ae_legacy_proc_stream *)raw;
    char buffer[8192];
    for (;;) {
        if (atomic_load_explicit(&stream->stopping, memory_order_acquire)) break;
        struct pollfd ready;
        ready.fd = stream->fd;
        ready.events = POLLIN;
        ready.revents = 0;
        const int polled = poll(&ready, 1, 100);
        if (polled < 0) {
            if (errno == EINTR) continue;
            break;
        }
        if (polled == 0) continue;
        const ssize_t got = read(stream->fd, buffer, sizeof buffer);
        if (got < 0 && errno == EINTR) continue;
        mtx_lock(&stream->lock);
        if (got > 0) {
            while (stream->len - stream->pos >= AE_LEGACY_PROC_BUFFER_LIMIT
                   && !atomic_load_explicit(&stream->stopping, memory_order_acquire)) {
                cnd_wait(&stream->cond, &stream->lock);
            }
            if (atomic_load_explicit(&stream->stopping, memory_order_acquire)) {
                mtx_unlock(&stream->lock);
                break;
            }
            if (stream->pos > 0 && stream->len + (size_t)got > stream->cap) {
                const size_t remaining = stream->len - stream->pos;
                if (remaining > 0) memmove(stream->data, stream->data + stream->pos, remaining);
                stream->len = remaining;
                stream->pos = 0;
            }
            const size_t need = stream->len + (size_t)got;
            if (need > stream->cap) {
                size_t cap = stream->cap == 0 ? 8192u : stream->cap;
                while (cap < need) cap *= 2u;
                char *grown = (char *)realloc(stream->data, cap);
                if (!grown) {
                    stream->eof = 1;
                    cnd_broadcast(&stream->cond);
                    mtx_unlock(&stream->lock);
                    break;
                }
                stream->data = grown;
                stream->cap = cap;
            }
            memcpy(stream->data + stream->len, buffer, (size_t)got);
            stream->len = need;
            cnd_broadcast(&stream->cond);
            mtx_unlock(&stream->lock);
        } else {
            stream->eof = 1;
            cnd_broadcast(&stream->cond);
            mtx_unlock(&stream->lock);
            break;
        }
    }
    return 0;
}

static int ae_legacy_proc_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_LEGACY_PROC_MAX_SLOTS) return -1;
    if (!ae_legacy_proc_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}

static void ae_legacy_proc_release_slot(ae_legacy_proc_slot *slot) {
    atomic_store_explicit(&slot->out.stopping, 1, memory_order_release);
    atomic_store_explicit(&slot->err.stopping, 1, memory_order_release);
    mtx_lock(&slot->out.lock);
    cnd_broadcast(&slot->out.cond);
    mtx_unlock(&slot->out.lock);
    mtx_lock(&slot->err.lock);
    cnd_broadcast(&slot->err.cond);
    mtx_unlock(&slot->err.lock);
    if (slot->out_thread_valid) (void)thrd_join(slot->out_thread, NULL);
    if (slot->err_thread_valid) (void)thrd_join(slot->err_thread, NULL);
    if (slot->out.fd >= 0) close(slot->out.fd);
    if (slot->err.fd >= 0) close(slot->err.fd);
    if (slot->stdin_fd >= 0) close(slot->stdin_fd);
    mtx_destroy(&slot->out.lock);
    cnd_destroy(&slot->out.cond);
    mtx_destroy(&slot->err.lock);
    cnd_destroy(&slot->err.cond);
    free(slot->out.data);
    free(slot->err.data);
    memset(slot, 0, sizeof *slot);
}

static int ae_legacy_proc_init_locks(ae_legacy_proc_slot *slot, const char *what, size_t line, size_t column) {
    const int out_lock = mtx_init(&slot->out.lock, mtx_plain) == thrd_success;
    const int out_cond = out_lock && cnd_init(&slot->out.cond) == thrd_success;
    const int err_lock = out_cond && mtx_init(&slot->err.lock, mtx_plain) == thrd_success;
    const int err_cond = err_lock && cnd_init(&slot->err.cond) == thrd_success;
    if (err_cond) return 1;
    if (err_lock) mtx_destroy(&slot->err.lock);
    if (out_cond) cnd_destroy(&slot->out.cond);
    if (out_lock) mtx_destroy(&slot->out.lock);
    (void)what;
    (void)line;
    (void)column;
    return 0;
}

static int64_t ae_proc_spawn(ae_strview command, size_t line, size_t column) {
    int index = -1;
    for (int i = 0; i < AE_LEGACY_PROC_MAX_SLOTS; i++) {
        if (!ae_legacy_proc_slots[i].used) { index = i; break; }
    }
    if (index < 0) ae_fail("proc_spawn: too many running processes", line, column);
    char *shell_command = ae_legacy_try_cstring(command);
    if (!shell_command) ae_fail("out of memory", line, column);
    int in_pipe[2] = { -1, -1 };
    int out_pipe[2] = { -1, -1 };
    int err_pipe[2] = { -1, -1 };
    int sync_pipe[2] = { -1, -1 };
    if (pipe(in_pipe) != 0 || pipe(out_pipe) != 0 || pipe(err_pipe) != 0 || pipe(sync_pipe) != 0) {
        if (in_pipe[0] >= 0) close(in_pipe[0]);
        if (in_pipe[1] >= 0) close(in_pipe[1]);
        if (out_pipe[0] >= 0) close(out_pipe[0]);
        if (out_pipe[1] >= 0) close(out_pipe[1]);
        if (err_pipe[0] >= 0) close(err_pipe[0]);
        if (err_pipe[1] >= 0) close(err_pipe[1]);
        if (sync_pipe[0] >= 0) close(sync_pipe[0]);
        if (sync_pipe[1] >= 0) close(sync_pipe[1]);
        ae_free(shell_command);
        ae_fail("proc_spawn: cannot create pipes", line, column);
    }
    const pid_t pid = fork();
    if (pid < 0) {
        close(in_pipe[0]); close(in_pipe[1]);
        close(out_pipe[0]); close(out_pipe[1]);
        close(err_pipe[0]); close(err_pipe[1]);
        close(sync_pipe[0]); close(sync_pipe[1]);
        ae_free(shell_command);
        ae_fail("proc_spawn: fork failed", line, column);
    }
    if (pid == 0) {
        close(sync_pipe[0]);
        (void)setpgid(0, 0);
        (void)dup2(in_pipe[0], 0);
        (void)dup2(out_pipe[1], 1);
        (void)dup2(err_pipe[1], 2);
        close(in_pipe[0]); close(in_pipe[1]);
        close(out_pipe[0]); close(out_pipe[1]);
        close(err_pipe[0]); close(err_pipe[1]);
        (void)signal(SIGPIPE, SIG_DFL);
        const char ready = 1;
        while (write(sync_pipe[1], &ready, 1) < 0 && errno == EINTR) {
        }
        close(sync_pipe[1]);
        execl("/bin/sh", "sh", "-c", shell_command, (char *)NULL);
        _exit(127);
    }
    close(sync_pipe[1]);
    (void)setpgid(pid, pid);
    (void)signal(SIGPIPE, SIG_IGN);
    char ready = 0;
    ssize_t synchronized = 0;
    do {
        synchronized = read(sync_pipe[0], &ready, 1);
    } while (synchronized < 0 && errno == EINTR);
    (void)synchronized;
    close(sync_pipe[0]);
    close(in_pipe[0]);
    close(out_pipe[1]);
    close(err_pipe[1]);
    ae_free(shell_command);
    ae_legacy_proc_slot *slot = &ae_legacy_proc_slots[index];
    memset(slot, 0, sizeof *slot);
    slot->pid = pid;
    slot->stdin_fd = in_pipe[1];
    slot->out.fd = out_pipe[0];
    slot->err.fd = err_pipe[0];
    slot->status = -1;
    if (!ae_legacy_proc_init_locks(slot, "proc_spawn", line, column)) {
        close(slot->stdin_fd);
        close(slot->out.fd);
        close(slot->err.fd);
        (void)kill(-pid, SIGKILL);
        int ignored = 0;
        while (waitpid(pid, &ignored, 0) < 0 && errno == EINTR) {
        }
        memset(slot, 0, sizeof *slot);
        ae_fail("proc_spawn: cannot initialize the reader locks", line, column);
    }
    slot->used = 1;
    slot->out_thread_valid = thrd_create(&slot->out_thread, ae_legacy_proc_reader, &slot->out) == thrd_success;
    if (!slot->out_thread_valid) {
        close(slot->out.fd);
        slot->out.fd = -1;
        slot->out.eof = 1;
    }
    slot->err_thread_valid = thrd_create(&slot->err_thread, ae_legacy_proc_reader, &slot->err) == thrd_success;
    if (!slot->err_thread_valid) {
        close(slot->err.fd);
        slot->err.fd = -1;
        slot->err.eof = 1;
    }
    return (int64_t)(index + 1);
}

static int64_t ae_proc_spawn_pty(ae_strview command, size_t line, size_t column) {
    int index = -1;
    for (int i = 0; i < AE_LEGACY_PROC_MAX_SLOTS; i++) {
        if (!ae_legacy_proc_slots[i].used) { index = i; break; }
    }
    if (index < 0) ae_fail("proc_spawn_pty: too many running processes", line, column);
    char *shell_command = ae_legacy_try_cstring(command);
    if (!shell_command) ae_fail("out of memory", line, column);
    const int master = posix_openpt(O_RDWR | O_NOCTTY);
    if (master < 0) {
        ae_free(shell_command);
        ae_fail("proc_spawn_pty: cannot open a pty", line, column);
    }
    if (grantpt(master) != 0 || unlockpt(master) != 0) {
        close(master);
        ae_free(shell_command);
        ae_fail("proc_spawn_pty: cannot grant the pty", line, column);
    }
    const char *slave_name = ptsname(master);
    if (!slave_name) {
        close(master);
        ae_free(shell_command);
        ae_fail("proc_spawn_pty: no slave name", line, column);
    }
    struct winsize size;
    size.ws_row = 24;
    size.ws_col = 80;
    size.ws_xpixel = 0;
    size.ws_ypixel = 0;
    (void)ioctl(master, TIOCSWINSZ, &size);
    int sync_pipe[2];
    if (pipe(sync_pipe) != 0) {
        close(master);
        ae_free(shell_command);
        ae_fail("proc_spawn_pty: cannot create the startup pipe", line, column);
    }
    const pid_t pid = fork();
    if (pid < 0) {
        close(sync_pipe[0]);
        close(sync_pipe[1]);
        close(master);
        ae_free(shell_command);
        ae_fail("proc_spawn_pty: fork failed", line, column);
    }
    if (pid == 0) {
        close(sync_pipe[0]);
        (void)setsid();
        const int slave = open(slave_name, O_RDWR);
        if (slave < 0) _exit(127);
        (void)ioctl(slave, TIOCSCTTY, 0);
        (void)dup2(slave, 0);
        (void)dup2(slave, 1);
        (void)dup2(slave, 2);
        if (slave > 2) close(slave);
        close(master);
        (void)setpgid(0, 0);
        (void)signal(SIGPIPE, SIG_DFL);
        const char ready = 1;
        while (write(sync_pipe[1], &ready, 1) < 0 && errno == EINTR) {
        }
        close(sync_pipe[1]);
        execl("/bin/sh", "sh", "-c", shell_command, (char *)NULL);
        _exit(127);
    }
    close(sync_pipe[1]);
    (void)setpgid(pid, pid);
    (void)signal(SIGPIPE, SIG_IGN);
    char ready = 0;
    ssize_t synchronized = 0;
    do {
        synchronized = read(sync_pipe[0], &ready, 1);
    } while (synchronized < 0 && errno == EINTR);
    (void)synchronized;
    close(sync_pipe[0]);
    ae_free(shell_command);
    ae_legacy_proc_slot *slot = &ae_legacy_proc_slots[index];
    memset(slot, 0, sizeof *slot);
    slot->pid = pid;
    slot->pty = 1;
    slot->stdin_fd = -1;
    slot->out.fd = master;
    slot->err.fd = -1;
    slot->err.eof = 1;
    slot->status = -1;
    if (!ae_legacy_proc_init_locks(slot, "proc_spawn_pty", line, column)) {
        close(master);
        (void)kill(-pid, SIGKILL);
        int ignored = 0;
        while (waitpid(pid, &ignored, 0) < 0 && errno == EINTR) {
        }
        memset(slot, 0, sizeof *slot);
        ae_fail("proc_spawn_pty: cannot initialize the reader locks", line, column);
    }
    slot->used = 1;
    slot->out_thread_valid = thrd_create(&slot->out_thread, ae_legacy_proc_reader, &slot->out) == thrd_success;
    if (!slot->out_thread_valid) {
        close(slot->out.fd);
        slot->out.fd = -1;
        slot->out.eof = 1;
    }
    return (int64_t)(index + 1);
}

static int64_t ae_proc_pty_resize(int64_t handle, int64_t rows, int64_t cols, size_t line, size_t column) {
    const int index = ae_legacy_proc_slot_of(handle);
    if (index < 0) ae_fail("proc_pty_resize on a closed handle", line, column);
    ae_legacy_proc_slot *slot = &ae_legacy_proc_slots[index];
    if (!slot->pty) ae_fail("proc_pty_resize on a pipe session", line, column);
    if (rows <= 0 || cols <= 0) ae_fail("proc_pty_resize expects positive rows and columns", line, column);
    struct winsize size;
    size.ws_row = (unsigned short)rows;
    size.ws_col = (unsigned short)cols;
    size.ws_xpixel = 0;
    size.ws_ypixel = 0;
    return ioctl(slot->out.fd, TIOCSWINSZ, &size) == 0 ? 1 : 0;
}

static ae_string ae_proc_read(int64_t handle, int64_t which, int64_t limit, size_t line, size_t column) {
    const int index = ae_legacy_proc_slot_of(handle);
    if (index < 0) ae_fail("proc_read on a closed handle", line, column);
    if (limit <= 0) return ae_legacy_empty_string(line, column);
    ae_legacy_proc_stream *stream = which == 2 ? &ae_legacy_proc_slots[index].err : &ae_legacy_proc_slots[index].out;
    mtx_lock(&stream->lock);
    while (stream->pos == stream->len && !stream->eof) {
        cnd_wait(&stream->cond, &stream->lock);
    }
    size_t take = stream->len - stream->pos;
    if (take > (size_t)limit) take = (size_t)limit;
    char *out = ae_alloc_try(take + 1u);
    if (!out) {
        mtx_unlock(&stream->lock);
        ae_fail("out of memory", line, column);
    }
    if (take > 0) memcpy(out, stream->data + stream->pos, take);
    out[take] = 0;
    stream->pos += take;
    if (stream->pos == stream->len) {
        stream->len = 0;
        stream->pos = 0;
    }
    cnd_broadcast(&stream->cond);
    mtx_unlock(&stream->lock);
    ae_string result = { out, (int64_t)take };
    return result;
}

static int64_t ae_legacy_proc_wait_read_impl(int64_t handle, int64_t which, int64_t timeout_ms) {
    const int index = ae_legacy_proc_slot_of(handle);
    if (index < 0 || (which != 1 && which != 2)) return -1;
    ae_legacy_proc_stream *stream = which == 2 ? &ae_legacy_proc_slots[index].err : &ae_legacy_proc_slots[index].out;
    struct timespec deadline;
    if (timeout_ms >= 0) {
        (void)timespec_get(&deadline, TIME_UTC);
        const int64_t seconds = timeout_ms / 1000;
        const int64_t nanos = (timeout_ms % 1000) * 1000000;
        deadline.tv_sec += (time_t)seconds;
        deadline.tv_nsec += (long)nanos;
        if (deadline.tv_nsec >= 1000000000L) {
            deadline.tv_sec += 1;
            deadline.tv_nsec -= 1000000000L;
        }
    }
    int ready = 1;
    mtx_lock(&stream->lock);
    while (stream->pos == stream->len && !stream->eof) {
        if (timeout_ms == 0) {
            ready = 0;
            break;
        }
        const int status = timeout_ms < 0
            ? cnd_wait(&stream->cond, &stream->lock)
            : cnd_timedwait(&stream->cond, &stream->lock, &deadline);
        if (status == thrd_timedout) {
            ready = 0;
            break;
        }
        if (status != thrd_success) {
            ready = -1;
            break;
        }
    }
    mtx_unlock(&stream->lock);
    return ready;
}

static int64_t ae_proc_write(int64_t handle, ae_strview data, size_t line, size_t column) {
    const int index = ae_legacy_proc_slot_of(handle);
    if (index < 0) ae_fail("proc_write on a closed handle", line, column);
    ae_legacy_proc_slot *slot = &ae_legacy_proc_slots[index];
    const int target = slot->pty ? slot->out.fd : slot->stdin_fd;
    if (target < 0) ae_fail("proc_write: the child's stdin is closed", line, column);
    size_t written = 0;
    while (written < (size_t)data.len) {
        const ssize_t step = write(target, data.ptr + written, (size_t)data.len - written);
        if (step < 0 && errno == EINTR) continue;
        if (step <= 0) ae_fail("proc_write: the child's stdin is closed", line, column);
        written += (size_t)step;
    }
    return (int64_t)written;
}

static int64_t ae_proc_wait(int64_t handle, size_t line, size_t column) {
    const int index = ae_legacy_proc_slot_of(handle);
    if (index < 0) ae_fail("proc_wait on a closed handle", line, column);
    ae_legacy_proc_slot *slot = &ae_legacy_proc_slots[index];
    if (!slot->waited) {
        int status = 0;
        while (waitpid(slot->pid, &status, 0) < 0) {
            if (errno != EINTR) ae_fail("proc_wait: waitpid failed", line, column);
        }
        (void)kill(-slot->pid, SIGKILL);
        slot->waited = 1;
        slot->status = WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
        if (slot->stdin_fd >= 0) {
            close(slot->stdin_fd);
            slot->stdin_fd = -1;
        }
    }
    return slot->status;
}

static int64_t ae_proc_kill(int64_t handle, size_t line, size_t column) {
    (void)line;
    (void)column;
    const int index = ae_legacy_proc_slot_of(handle);
    if (index < 0) return 0;
    ae_legacy_proc_slot *slot = &ae_legacy_proc_slots[index];
    if (!slot->waited) {
        (void)kill(-slot->pid, SIGKILL);
        int status = 0;
        int reaped = 0;
        for (;;) {
            const pid_t got = waitpid(slot->pid, &status, 0);
            if (got >= 0) {
                reaped = 1;
                break;
            }
            if (errno != EINTR) break;
        }
        slot->waited = 1;
        slot->status = reaped ? (WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status)) : -1;
    }
    (void)kill(-slot->pid, SIGKILL);
    if (slot->stdin_fd >= 0) {
        close(slot->stdin_fd);
        slot->stdin_fd = -1;
    }
    return slot->status;
}

static int64_t ae_proc_close(int64_t handle, size_t line, size_t column) {
    (void)line;
    (void)column;
    const int index = ae_legacy_proc_slot_of(handle);
    if (index < 0) return 0;
    ae_legacy_proc_slot *slot = &ae_legacy_proc_slots[index];
    if (!slot->waited) {
        (void)kill(-slot->pid, SIGKILL);
        int status = 0;
        while (waitpid(slot->pid, &status, 0) < 0 && errno == EINTR) {
        }
    }
    (void)kill(-slot->pid, SIGKILL);
    ae_legacy_proc_release_slot(slot);
    return 0;
}
#endif

// unit: ae_legacy_proc_win_slots
#ifdef _WIN32
/* win32-header */
typedef struct ae_legacy_proc_win_stream {
    void *fd;
    char *data;
    size_t len;
    size_t cap;
    size_t pos;
    int eof;
    _Atomic int stopping;
    _Atomic int discarding;
    void *lock_storage;
    void *cond_storage;
} ae_legacy_proc_win_stream;

typedef struct ae_legacy_proc_win_slot {
    int used;
    int pty;
    int waited;
    int status;
    void *process;
    void *job;
    void *pseudo_console;
    void *stdin_fd;
    ae_legacy_proc_win_stream out;
    ae_legacy_proc_win_stream err;
    void *out_thread;
    void *err_thread;
} ae_legacy_proc_win_slot;

#define AE_LEGACY_PROC_WIN_MAX_SLOTS 32
#if defined(__GNUC__) || defined(__clang__)
#define AE_LEGACY_PROC_WIN_UNUSED __attribute__((unused))
#else
#define AE_LEGACY_PROC_WIN_UNUSED
#endif
static ae_legacy_proc_win_slot ae_legacy_proc_win_slots[AE_LEGACY_PROC_WIN_MAX_SLOTS] AE_LEGACY_PROC_WIN_UNUSED;

#define AE_LEGACY_PROC_WIN_LIMIT (1024u * 1024u)
#define AE_LEGACY_PROC_WIN_LOCK(s) AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&(s)->lock_storage)
#define AE_LEGACY_PROC_WIN_UNLOCK(s) ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&(s)->lock_storage)
#define AE_LEGACY_PROC_WIN_WAIT(s, ms) SleepConditionVariableSRW((struct _RTL_CONDITION_VARIABLE *)&(s)->cond_storage, (struct _RTL_SRWLOCK *)&(s)->lock_storage, (ms), 0)
#define AE_LEGACY_PROC_WIN_WAKE(s) WakeAllConditionVariable((struct _RTL_CONDITION_VARIABLE *)&(s)->cond_storage)

typedef struct {
    short x;
    short y;
} ae_legacy_win_coord;

typedef long (__stdcall *ae_legacy_create_pseudo_console_fn)(ae_legacy_win_coord, void *, void *, unsigned long, void **);
typedef long (__stdcall *ae_legacy_resize_pseudo_console_fn)(void *, ae_legacy_win_coord);
typedef void (__stdcall *ae_legacy_close_pseudo_console_fn)(void *);
typedef int (__stdcall *ae_legacy_init_attr_list_fn)(void *, unsigned long, unsigned long, size_t *);
typedef int (__stdcall *ae_legacy_update_attr_fn)(void *, unsigned long, uintptr_t, void *, size_t, void *, size_t *);
typedef void (__stdcall *ae_legacy_delete_attr_list_fn)(void *);

typedef struct ae_legacy_conpty_api {
    void *module;
    ae_legacy_create_pseudo_console_fn create;
    ae_legacy_resize_pseudo_console_fn resize;
    ae_legacy_close_pseudo_console_fn close;
    ae_legacy_init_attr_list_fn init_list;
    ae_legacy_update_attr_fn update_attr;
    ae_legacy_delete_attr_list_fn delete_list;
} ae_legacy_conpty_api;

static ae_legacy_conpty_api ae_legacy_conpty AE_LEGACY_PROC_WIN_UNUSED;
static int ae_legacy_conpty_state AE_LEGACY_PROC_WIN_UNUSED = 0;

static ae_legacy_conpty_api *ae_legacy_conpty_load(void) { /* win32-header */
    if (ae_legacy_conpty_state == 1) return &ae_legacy_conpty;
    if (ae_legacy_conpty_state == 2) return NULL;
    ae_legacy_conpty_state = 2;
    void *module = GetModuleHandleW(L"kernel32.dll");
    if (!module) return NULL;
#define AE_LEGACY_CONPTY_RESOLVE(field, name) do { \
        void *raw = (void *)GetProcAddress((HMODULE)module, name); \
        if (!raw) return NULL; \
        memcpy(&ae_legacy_conpty.field, &raw, sizeof raw); \
    } while (0)
    AE_LEGACY_CONPTY_RESOLVE(create, "CreatePseudoConsole");
    AE_LEGACY_CONPTY_RESOLVE(resize, "ResizePseudoConsole");
    AE_LEGACY_CONPTY_RESOLVE(close, "ClosePseudoConsole");
    AE_LEGACY_CONPTY_RESOLVE(init_list, "InitializeProcThreadAttributeList");
    AE_LEGACY_CONPTY_RESOLVE(update_attr, "UpdateProcThreadAttribute");
    AE_LEGACY_CONPTY_RESOLVE(delete_list, "DeleteProcThreadAttributeList");
#undef AE_LEGACY_CONPTY_RESOLVE
    ae_legacy_conpty.module = module;
    ae_legacy_conpty_state = 1;
    return &ae_legacy_conpty;
}

static void ae_legacy_proc_win_stream_init(ae_legacy_proc_win_stream *stream, void *fd) { /* win32-header */
    memset(stream, 0, sizeof *stream);
    stream->fd = fd;
    stream->eof = fd ? 0 : 1;
    InitializeSRWLock((struct _RTL_SRWLOCK *)&stream->lock_storage);
    InitializeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&stream->cond_storage);
}

static void ae_legacy_proc_win_stream_wake(ae_legacy_proc_win_stream *stream) { /* win32-header */
    AE_LEGACY_PROC_WIN_LOCK(stream);
    AE_LEGACY_PROC_WIN_WAKE(stream);
    AE_LEGACY_PROC_WIN_UNLOCK(stream);
}

static unsigned long ae_legacy_proc_win_reader(void *raw) { /* win32-header */
    ae_legacy_proc_win_stream *stream = (ae_legacy_proc_win_stream *)raw;
    char buffer[8192];
    for (;;) {
        if (atomic_load_explicit(&stream->stopping, memory_order_acquire)) break;
        DWORD available = 0;
        if (!PeekNamedPipe(stream->fd, NULL, 0, NULL, &available, NULL)) break;
        if (available == 0) {
            Sleep(10);
            continue;
        }
        DWORD want = available < (DWORD)sizeof buffer ? available : (DWORD)sizeof buffer;
        DWORD got = 0;
        if (!ReadFile(stream->fd, buffer, want, &got, NULL) || got == 0) break;
        AE_LEGACY_PROC_WIN_LOCK(stream);
        while (stream->len - stream->pos >= AE_LEGACY_PROC_WIN_LIMIT
               && !atomic_load_explicit(&stream->stopping, memory_order_acquire)
               && !atomic_load_explicit(&stream->discarding, memory_order_acquire)) {
            (void)AE_LEGACY_PROC_WIN_WAIT(stream, 0xFFFFFFFFu);
        }
        if (atomic_load_explicit(&stream->stopping, memory_order_acquire)) {
            AE_LEGACY_PROC_WIN_UNLOCK(stream);
            break;
        }
        if (atomic_load_explicit(&stream->discarding, memory_order_acquire)) {
            stream->len = 0;
            stream->pos = 0;
            AE_LEGACY_PROC_WIN_WAKE(stream);
            AE_LEGACY_PROC_WIN_UNLOCK(stream);
            continue;
        }
        if (stream->pos > 0 && stream->len + (size_t)got > stream->cap) {
            const size_t remaining = stream->len - stream->pos;
            if (remaining > 0) memmove(stream->data, stream->data + stream->pos, remaining);
            stream->len = remaining;
            stream->pos = 0;
        }
        const size_t need = stream->len + (size_t)got;
        if (need > stream->cap) {
            size_t cap = stream->cap == 0 ? 8192u : stream->cap;
            while (cap < need) cap *= 2u;
            char *grown = (char *)realloc(stream->data, cap);
            if (!grown) {
                stream->eof = 1;
                AE_LEGACY_PROC_WIN_WAKE(stream);
                AE_LEGACY_PROC_WIN_UNLOCK(stream);
                break;
            }
            stream->data = grown;
            stream->cap = cap;
        }
        memcpy(stream->data + stream->len, buffer, (size_t)got);
        stream->len = need;
        AE_LEGACY_PROC_WIN_WAKE(stream);
        AE_LEGACY_PROC_WIN_UNLOCK(stream);
    }
    AE_LEGACY_PROC_WIN_LOCK(stream);
    stream->eof = 1;
    AE_LEGACY_PROC_WIN_WAKE(stream);
    AE_LEGACY_PROC_WIN_UNLOCK(stream);
    return 0;
}

static int ae_legacy_proc_win_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_LEGACY_PROC_WIN_MAX_SLOTS) return -1;
    if (!ae_legacy_proc_win_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}

static void ae_legacy_proc_win_release(ae_legacy_proc_win_slot *slot) { /* win32-header */
    if (slot->pseudo_console) {
        if (slot->out.fd && (!slot->out_thread
            || WaitForSingleObject(slot->out_thread, 0) == 0)) {
            CloseHandle(slot->out.fd);
            slot->out.fd = NULL;
        }
        atomic_store_explicit(&slot->out.discarding, 1, memory_order_release);
        AE_LEGACY_PROC_WIN_LOCK(&slot->out);
        slot->out.len = 0;
        slot->out.pos = 0;
        AE_LEGACY_PROC_WIN_WAKE(&slot->out);
        AE_LEGACY_PROC_WIN_UNLOCK(&slot->out);
        ae_legacy_conpty_api *api = ae_legacy_conpty_load();
        if (api) api->close(slot->pseudo_console);
        slot->pseudo_console = NULL;
    }
    atomic_store_explicit(&slot->out.stopping, 1, memory_order_release);
    atomic_store_explicit(&slot->err.stopping, 1, memory_order_release);
    ae_legacy_proc_win_stream_wake(&slot->out);
    ae_legacy_proc_win_stream_wake(&slot->err);
    if (slot->out_thread) {
        (void)WaitForSingleObject(slot->out_thread, 0xFFFFFFFFu);
        CloseHandle(slot->out_thread);
    }
    if (slot->err_thread) {
        (void)WaitForSingleObject(slot->err_thread, 0xFFFFFFFFu);
        CloseHandle(slot->err_thread);
    }
    if (slot->out.fd) CloseHandle(slot->out.fd);
    if (slot->err.fd) CloseHandle(slot->err.fd);
    if (slot->stdin_fd) CloseHandle(slot->stdin_fd);
    if (slot->job) CloseHandle(slot->job);
    if (slot->process) CloseHandle(slot->process);
    free(slot->out.data);
    free(slot->err.data);
    memset(slot, 0, sizeof *slot);
}

static wchar_t *ae_legacy_proc_win_command_line(ae_strview command) { /* win32-header */
    const char *prefix = "cmd.exe /d /s /c \"";
    const size_t prefix_len = strlen(prefix);
    const size_t total = prefix_len + (size_t)command.len + 1u;
    char *narrow = ae_alloc_try(total + 1u);
    if (!narrow) return NULL;
    memcpy(narrow, prefix, prefix_len);
    if (command.len > 0) memcpy(narrow + prefix_len, command.ptr, (size_t)command.len);
    narrow[total - 1u] = '"';
    narrow[total] = 0;
    wchar_t *wide = ae_widen(narrow);
    ae_free(narrow);
    return wide;
}

/* win32-header */
typedef struct {
    STARTUPINFOW base;
    void *attribute_list;
} ae_legacy_startup_info_ex;

static int64_t ae_legacy_proc_win_spawn(ae_strview command, int pty, size_t line, size_t column) { /* win32-header */
    int index = -1;
    for (int i = 0; i < AE_LEGACY_PROC_WIN_MAX_SLOTS; i++) {
        if (!ae_legacy_proc_win_slots[i].used) { index = i; break; }
    }
    if (index < 0) ae_fail("proc_spawn: too many running processes", line, column);
    ae_legacy_conpty_api *conpty = NULL;
    if (pty) {
        conpty = ae_legacy_conpty_load();
        if (!conpty) ae_fail("proc_spawn_pty: ConPTY is not available", line, column);
    }
    wchar_t *wide = ae_legacy_proc_win_command_line(command);
    if (!wide) ae_fail("proc_spawn: invalid command line", line, column);
    HANDLE in_read = NULL;
    HANDLE in_write = NULL;
    HANDLE out_read = NULL;
    HANDLE out_write = NULL;
    HANDLE err_read = NULL;
    HANDLE err_write = NULL;
    void *pseudo_console = NULL;
    void *attribute_list = NULL;
    int attribute_list_ready = 0;
    HANDLE job = NULL;
    PROCESS_INFORMATION process;
    memset(&process, 0, sizeof process);
    SECURITY_ATTRIBUTES attributes;
    memset(&attributes, 0, sizeof attributes);
    attributes.nLength = (DWORD)sizeof attributes;
    attributes.bInheritHandle = TRUE;
    unsigned long failure = 0;
    int created = 0;
    int resume_failed = 0;
    if (pty) {
        ae_legacy_win_coord size;
        size.x = 80;
        size.y = 24;
        if (!CreatePipe(&in_read, &in_write, &attributes, 0)
            || !CreatePipe(&out_read, &out_write, &attributes, 0)
            || !SetHandleInformation(in_write, HANDLE_FLAG_INHERIT, 0)
            || !SetHandleInformation(out_read, HANDLE_FLAG_INHERIT, 0)) {
            failure = GetLastError();
            goto cleanup;
        }
        if (conpty->create(size, in_read, out_write, 0, &pseudo_console) != 0) {
            failure = (unsigned long)GetLastError();
            goto cleanup;
        }
        CloseHandle(in_read);
        in_read = NULL;
        CloseHandle(out_write);
        out_write = NULL;
        size_t bytes = 0;
        (void)conpty->init_list(NULL, 1, 0, &bytes);
        if (bytes == 0) {
            failure = (unsigned long)GetLastError();
            goto cleanup;
        }
        attribute_list = malloc(bytes);
        if (!attribute_list || !conpty->init_list(attribute_list, 1, 0, &bytes)) {
            failure = (unsigned long)GetLastError();
            goto cleanup;
        }
        attribute_list_ready = 1;
        if (!conpty->update_attr(attribute_list, 0, (uintptr_t)0x00020016u,
                                 &pseudo_console, sizeof pseudo_console, NULL, NULL)) {
            failure = (unsigned long)GetLastError();
            goto cleanup;
        }
    } else {
        if (!CreatePipe(&in_read, &in_write, &attributes, 0)
            || !CreatePipe(&out_read, &out_write, &attributes, 0)
            || !CreatePipe(&err_read, &err_write, &attributes, 0)
            || !SetHandleInformation(in_write, HANDLE_FLAG_INHERIT, 0)
            || !SetHandleInformation(out_read, HANDLE_FLAG_INHERIT, 0)
            || !SetHandleInformation(err_read, HANDLE_FLAG_INHERIT, 0)) {
            failure = GetLastError();
            goto cleanup;
        }
    }
    ae_legacy_startup_info_ex startup_ex;
    memset(&startup_ex, 0, sizeof startup_ex);
    STARTUPINFOW *startup = NULL;
    unsigned long creation_flags = CREATE_SUSPENDED;
    if (pty) {
        startup_ex.base.cb = (DWORD)sizeof startup_ex;
        startup_ex.attribute_list = attribute_list;
        startup = (STARTUPINFOW *)&startup_ex;
        creation_flags |= 0x00080000ul;
    } else {
        startup_ex.base.cb = (DWORD)sizeof startup_ex.base;
        startup_ex.base.dwFlags = STARTF_USESTDHANDLES;
        startup_ex.base.hStdInput = in_read;
        startup_ex.base.hStdOutput = out_write;
        startup_ex.base.hStdError = err_write;
        startup = &startup_ex.base;
        creation_flags |= CREATE_NO_WINDOW;
    }
    if (!CreateProcessW(NULL, wide, NULL, NULL, TRUE, creation_flags, NULL, NULL, startup, &process)) {
        failure = GetLastError();
        goto cleanup;
    }
    created = 1;
    if (attribute_list) {
        if (attribute_list_ready) conpty->delete_list(attribute_list);
        free(attribute_list);
        attribute_list = NULL;
        attribute_list_ready = 0;
    }
    job = CreateJobObjectW(NULL, NULL);
    if (job && !AssignProcessToJobObject(job, process.hProcess)) {
        CloseHandle(job);
        job = NULL;
    }
    if (ResumeThread(process.hThread) == 0xFFFFFFFFul) {
        resume_failed = 1;
        (void)TerminateProcess(process.hProcess, 1);
        (void)WaitForSingleObject(process.hProcess, 0xFFFFFFFFu);
        CloseHandle(process.hThread);
        process.hThread = NULL;
        goto cleanup;
    }
    CloseHandle(process.hThread);
    process.hThread = NULL;
    if (!pty) {
        CloseHandle(in_read);
        in_read = NULL;
        CloseHandle(out_write);
        out_write = NULL;
        CloseHandle(err_write);
        err_write = NULL;
    }
    ae_legacy_proc_win_slot *slot = &ae_legacy_proc_win_slots[index];
    memset(slot, 0, sizeof *slot);
    slot->used = 1;
    slot->pty = pty;
    slot->process = process.hProcess;
    slot->job = job;
    slot->pseudo_console = pseudo_console;
    slot->stdin_fd = in_write;
    slot->status = -1;
    ae_legacy_proc_win_stream_init(&slot->out, out_read);
    ae_legacy_proc_win_stream_init(&slot->err, pty ? NULL : err_read);
    process.hProcess = NULL;
    job = NULL;
    pseudo_console = NULL;
    in_write = NULL;
    out_read = NULL;
    err_read = NULL;
    slot->out_thread = CreateThread(NULL, 0, ae_legacy_proc_win_reader, &slot->out, 0, NULL);
    if (!slot->out_thread) slot->out.eof = 1;
    if (!pty) {
        slot->err_thread = CreateThread(NULL, 0, ae_legacy_proc_win_reader, &slot->err, 0, NULL);
        if (!slot->err_thread) slot->err.eof = 1;
    }
    return (int64_t)(index + 1);
cleanup:
    if (attribute_list) {
        if (attribute_list_ready && conpty) conpty->delete_list(attribute_list);
        free(attribute_list);
    }
    if (in_read) CloseHandle(in_read);
    if (in_write) CloseHandle(in_write);
    if (out_read) CloseHandle(out_read);
    if (out_write) CloseHandle(out_write);
    if (err_read) CloseHandle(err_read);
    if (err_write) CloseHandle(err_write);
    if (created && process.hThread) CloseHandle(process.hThread);
    if (created && process.hProcess) {
        (void)TerminateProcess(process.hProcess, 1);
        (void)WaitForSingleObject(process.hProcess, 0xFFFFFFFFu);
        CloseHandle(process.hProcess);
    }
    if (pseudo_console && conpty) conpty->close(pseudo_console);
    if (job) CloseHandle(job);
    free(wide);
    if (resume_failed) ae_fail("proc_spawn: cannot resume the process", line, column);
    if (failure) ae_fail("proc_spawn: cannot start the process", line, column);
    ae_fail("proc_spawn: cannot start the process", line, column);
    return 0;
}

static int64_t ae_proc_spawn(ae_strview command, size_t line, size_t column) {
    return ae_legacy_proc_win_spawn(command, 0, line, column);
}

static int64_t ae_proc_spawn_pty(ae_strview command, size_t line, size_t column) {
    return ae_legacy_proc_win_spawn(command, 1, line, column);
}

static int64_t ae_proc_pty_resize(int64_t handle, int64_t rows, int64_t cols, size_t line, size_t column) { /* win32-header */
    const int index = ae_legacy_proc_win_slot_of(handle);
    if (index < 0) ae_fail("proc_pty_resize on a closed handle", line, column);
    ae_legacy_proc_win_slot *slot = &ae_legacy_proc_win_slots[index];
    if (!slot->pty || !slot->pseudo_console) ae_fail("proc_pty_resize on a pipe session", line, column);
    if (rows <= 0 || cols <= 0) ae_fail("proc_pty_resize expects positive rows and columns", line, column);
    ae_legacy_conpty_api *api = ae_legacy_conpty_load();
    if (!api) return 0;
    ae_legacy_win_coord size;
    size.x = (short)cols;
    size.y = (short)rows;
    return api->resize(slot->pseudo_console, size) == 0 ? 1 : 0;
}

static ae_string ae_proc_read(int64_t handle, int64_t which, int64_t limit, size_t line, size_t column) { /* win32-header */
    const int index = ae_legacy_proc_win_slot_of(handle);
    if (index < 0) ae_fail("proc_read on a closed handle", line, column);
    if (limit <= 0) return ae_legacy_empty_string(line, column);
    ae_legacy_proc_win_stream *stream = which == 2 ? &ae_legacy_proc_win_slots[index].err : &ae_legacy_proc_win_slots[index].out;
    AE_LEGACY_PROC_WIN_LOCK(stream);
    while (stream->pos == stream->len && !stream->eof) {
        (void)AE_LEGACY_PROC_WIN_WAIT(stream, 0xFFFFFFFFu);
    }
    size_t take = stream->len - stream->pos;
    if (take > (size_t)limit) take = (size_t)limit;
    char *out = ae_alloc_try(take + 1u);
    if (!out) {
        AE_LEGACY_PROC_WIN_UNLOCK(stream);
        ae_fail("out of memory", line, column);
    }
    if (take > 0) memcpy(out, stream->data + stream->pos, take);
    out[take] = 0;
    stream->pos += take;
    if (stream->pos == stream->len) {
        stream->len = 0;
        stream->pos = 0;
    }
    AE_LEGACY_PROC_WIN_WAKE(stream);
    AE_LEGACY_PROC_WIN_UNLOCK(stream);
    ae_string result = { out, (int64_t)take };
    return result;
}

static int64_t ae_legacy_proc_wait_read_impl(int64_t handle, int64_t which, int64_t timeout_ms) { /* win32-header */
    const int index = ae_legacy_proc_win_slot_of(handle);
    if (index < 0 || (which != 1 && which != 2)) return -1;
    ae_legacy_proc_win_stream *stream = which == 2 ? &ae_legacy_proc_win_slots[index].err : &ae_legacy_proc_win_slots[index].out;
    const int64_t started = ae_mono_ms();
    int ready = 1;
    AE_LEGACY_PROC_WIN_LOCK(stream);
    while (stream->pos == stream->len && !stream->eof) {
        if (timeout_ms == 0) {
            ready = 0;
            break;
        }
        unsigned long wait_ms = 0xFFFFFFFFu;
        if (timeout_ms > 0) {
            const int64_t elapsed = ae_mono_ms() - started;
            if (elapsed >= timeout_ms) {
                ready = 0;
                break;
            }
            const int64_t remaining = timeout_ms - elapsed;
            wait_ms = remaining > (int64_t)0xFFFFFFFEu ? 0xFFFFFFFEu : (unsigned long)remaining;
        }
        if (!AE_LEGACY_PROC_WIN_WAIT(stream, wait_ms)) {
            ready = 0;
            break;
        }
    }
    AE_LEGACY_PROC_WIN_UNLOCK(stream);
    return ready;
}

static int64_t ae_proc_write(int64_t handle, ae_strview data, size_t line, size_t column) { /* win32-header */
    const int index = ae_legacy_proc_win_slot_of(handle);
    if (index < 0) ae_fail("proc_write on a closed handle", line, column);
    ae_legacy_proc_win_slot *slot = &ae_legacy_proc_win_slots[index];
    if (!slot->stdin_fd) ae_fail("proc_write: the child's stdin is closed", line, column);
    if (data.len <= 0) return 0;
    size_t written = 0;
    while (written < (size_t)data.len) {
        const size_t remaining = (size_t)data.len - written;
        const DWORD request = remaining > 0x40000000u ? 0x40000000u : (DWORD)remaining;
        DWORD step = 0;
        if (!WriteFile(slot->stdin_fd, data.ptr + written, request, &step, NULL) || step == 0) {
            ae_fail("proc_write: the child's stdin is closed", line, column);
        }
        written += (size_t)step;
    }
    return (int64_t)written;
}

static int64_t ae_proc_wait(int64_t handle, size_t line, size_t column) { /* win32-header */
    const int index = ae_legacy_proc_win_slot_of(handle);
    if (index < 0) ae_fail("proc_wait on a closed handle", line, column);
    ae_legacy_proc_win_slot *slot = &ae_legacy_proc_win_slots[index];
    if (!slot->waited) {
        if (WaitForSingleObject(slot->process, 0xFFFFFFFFu) != 0) ae_fail("proc_wait: waiting failed", line, column);
        DWORD status = 0;
        if (!GetExitCodeProcess(slot->process, &status)) ae_fail("proc_wait: exit status failed", line, column);
        slot->waited = 1;
        slot->status = (int)status;
    }
    if (slot->job) (void)TerminateJobObject(slot->job, 1);
    if (slot->stdin_fd) {
        CloseHandle(slot->stdin_fd);
        slot->stdin_fd = NULL;
    }
    return slot->status;
}

static int64_t ae_proc_kill(int64_t handle, size_t line, size_t column) { /* win32-header */
    (void)line;
    (void)column;
    const int index = ae_legacy_proc_win_slot_of(handle);
    if (index < 0) return 0;
    ae_legacy_proc_win_slot *slot = &ae_legacy_proc_win_slots[index];
    if (!slot->waited) {
        if (slot->job) (void)TerminateJobObject(slot->job, 1);
        else (void)TerminateProcess(slot->process, 1);
        (void)WaitForSingleObject(slot->process, 0xFFFFFFFFu);
        DWORD status = 0;
        (void)GetExitCodeProcess(slot->process, &status);
        slot->status = (int)status;
        slot->waited = 1;
    }
    if (slot->job) (void)TerminateJobObject(slot->job, 1);
    if (slot->stdin_fd) {
        CloseHandle(slot->stdin_fd);
        slot->stdin_fd = NULL;
    }
    return slot->status;
}

static int64_t ae_proc_close(int64_t handle, size_t line, size_t column) { /* win32-header */
    (void)line;
    (void)column;
    const int index = ae_legacy_proc_win_slot_of(handle);
    if (index < 0) return 0;
    ae_legacy_proc_win_slot *slot = &ae_legacy_proc_win_slots[index];
    if (!slot->waited) {
        if (slot->job) (void)TerminateJobObject(slot->job, 1);
        else (void)TerminateProcess(slot->process, 1);
        (void)WaitForSingleObject(slot->process, 0xFFFFFFFFu);
        DWORD status = 0;
        (void)GetExitCodeProcess(slot->process, &status);
        slot->status = (int)status;
        slot->waited = 1;
    } else if (slot->job) {
        (void)TerminateJobObject(slot->job, 1);
    }
    ae_legacy_proc_win_release(slot);
    return 0;
}
#endif

// unit: ae_legacy_tls_slots
// ---- legacy TLS client sessions ---------------------------------------
// Linux resolves OpenSSL at run time so generated programs carry no extra
// link dependency; Windows resolves SChannel from secur32.dll. Certificate
// verification and host-name matching stay enabled in both backends.
#ifndef _WIN32
typedef struct ae_legacy_tls_slot {
    void *ssl;
    void *ctx;
    int fd;
    int used;
} ae_legacy_tls_slot;

#define AE_LEGACY_TLS_MAX_SLOTS 64
#if defined(__GNUC__) || defined(__clang__)
#define AE_LEGACY_TLS_UNUSED __attribute__((unused))
#else
#define AE_LEGACY_TLS_UNUSED
#endif
static ae_legacy_tls_slot ae_legacy_tls_slots[AE_LEGACY_TLS_MAX_SLOTS] AE_LEGACY_TLS_UNUSED;

typedef struct ae_legacy_tls_api {
    void *ssl_lib;
    void *crypto_lib;
    void *(*tls_client_method)(void);
    void *(*ssl_ctx_new)(void *);
    void (*ssl_ctx_free)(void *);
    int (*ssl_ctx_set_default_verify_paths)(void *);
    void (*ssl_ctx_set_verify)(void *, int, void *);
    void *(*ssl_new)(void *);
    void (*ssl_free)(void *);
    int (*ssl_set_fd)(void *, int);
    int (*ssl_connect)(void *);
    int (*ssl_write)(void *, const void *, int);
    int (*ssl_read)(void *, void *, int);
    int (*ssl_pending)(const void *);
    int (*ssl_get_error)(const void *, int);
    long (*ssl_get_verify_result)(const void *);
    void *(*ssl_get0_param)(void *);
    int (*ssl_set1_host)(void *, const char *);
    int (*x509_verify_param_set1_ip_asc)(void *, const char *);
    int (*ssl_shutdown)(void *);
    int (*ssl_ctrl)(void *, int, long, void *);
    unsigned long (*err_get_error)(void);
    char *(*err_error_string_n)(unsigned long, char *, size_t);
} ae_legacy_tls_api;

static ae_legacy_tls_api ae_legacy_tls AE_LEGACY_TLS_UNUSED;
static int ae_legacy_tls_state AE_LEGACY_TLS_UNUSED = 0;

static int ae_legacy_tls_load(void) {
    if (ae_legacy_tls_state != 0) return ae_legacy_tls_state == 1;
    ae_legacy_tls_state = 2;
    ae_legacy_tls.ssl_lib = dlopen("libssl.so.3", RTLD_NOW);
    if (!ae_legacy_tls.ssl_lib) ae_legacy_tls.ssl_lib = dlopen("libssl.so", RTLD_NOW);
    if (!ae_legacy_tls.ssl_lib) return 0;
    ae_legacy_tls.crypto_lib = dlopen("libcrypto.so.3", RTLD_NOW);
    if (!ae_legacy_tls.crypto_lib) ae_legacy_tls.crypto_lib = dlopen("libcrypto.so", RTLD_NOW);
    if (!ae_legacy_tls.crypto_lib) return 0;
#define AE_LEGACY_TLS_RESOLVE(field, library, symbol) do { \
        void *resolved = dlsym(ae_legacy_tls.library, symbol); \
        if (!resolved) return 0; \
        memcpy(&ae_legacy_tls.field, &resolved, sizeof resolved); \
    } while (0)
    AE_LEGACY_TLS_RESOLVE(tls_client_method, ssl_lib, "TLS_client_method");
    AE_LEGACY_TLS_RESOLVE(ssl_ctx_new, ssl_lib, "SSL_CTX_new");
    AE_LEGACY_TLS_RESOLVE(ssl_ctx_free, ssl_lib, "SSL_CTX_free");
    AE_LEGACY_TLS_RESOLVE(ssl_ctx_set_default_verify_paths, ssl_lib, "SSL_CTX_set_default_verify_paths");
    AE_LEGACY_TLS_RESOLVE(ssl_ctx_set_verify, ssl_lib, "SSL_CTX_set_verify");
    AE_LEGACY_TLS_RESOLVE(ssl_new, ssl_lib, "SSL_new");
    AE_LEGACY_TLS_RESOLVE(ssl_free, ssl_lib, "SSL_free");
    AE_LEGACY_TLS_RESOLVE(ssl_set_fd, ssl_lib, "SSL_set_fd");
    AE_LEGACY_TLS_RESOLVE(ssl_connect, ssl_lib, "SSL_connect");
    AE_LEGACY_TLS_RESOLVE(ssl_write, ssl_lib, "SSL_write");
    AE_LEGACY_TLS_RESOLVE(ssl_read, ssl_lib, "SSL_read");
    AE_LEGACY_TLS_RESOLVE(ssl_pending, ssl_lib, "SSL_pending");
    AE_LEGACY_TLS_RESOLVE(ssl_get_error, ssl_lib, "SSL_get_error");
    AE_LEGACY_TLS_RESOLVE(ssl_get_verify_result, ssl_lib, "SSL_get_verify_result");
    AE_LEGACY_TLS_RESOLVE(ssl_get0_param, ssl_lib, "SSL_get0_param");
    AE_LEGACY_TLS_RESOLVE(ssl_set1_host, ssl_lib, "SSL_set1_host");
    AE_LEGACY_TLS_RESOLVE(x509_verify_param_set1_ip_asc, crypto_lib, "X509_VERIFY_PARAM_set1_ip_asc");
    AE_LEGACY_TLS_RESOLVE(ssl_shutdown, ssl_lib, "SSL_shutdown");
    AE_LEGACY_TLS_RESOLVE(ssl_ctrl, ssl_lib, "SSL_ctrl");
    AE_LEGACY_TLS_RESOLVE(err_get_error, crypto_lib, "ERR_get_error");
    AE_LEGACY_TLS_RESOLVE(err_error_string_n, crypto_lib, "ERR_error_string_n");
#undef AE_LEGACY_TLS_RESOLVE
    ae_legacy_tls_state = 1;
    return 1;
}

static void ae_legacy_tls_last_error(char *out, size_t size) {
    const unsigned long code = ae_legacy_tls.err_get_error();
    if (code == 0) {
        snprintf(out, size, "no OpenSSL error recorded");
        return;
    }
    ae_legacy_tls.err_error_string_n(code, out, size);
}

static int ae_legacy_tls_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_LEGACY_TLS_MAX_SLOTS) return -1;
    if (!ae_legacy_tls_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}

static int64_t ae_legacy_tls_os_connect(ae_strview host, int64_t port, size_t line, size_t column) {
    if (!ae_legacy_tls_load()) ae_fail("tls_connect: libssl.so.3 is not available", line, column);
    if (host.len < 0) ae_fail("tls_connect: the host name is not valid UTF-8", line, column);
    const int64_t fd = ae_net_tcp_connect(host, port, line, column);
    void *ctx = ae_legacy_tls.ssl_ctx_new(ae_legacy_tls.tls_client_method());
    if (!ctx) {
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail("tls_connect: cannot create a TLS context", line, column);
    }
    (void)ae_legacy_tls.ssl_ctx_set_default_verify_paths(ctx);
    ae_legacy_tls.ssl_ctx_set_verify(ctx, 1, NULL);
    void *ssl = ae_legacy_tls.ssl_new(ctx);
    if (!ssl) {
        ae_legacy_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail("tls_connect: cannot create a TLS session", line, column);
    }
    if (ae_legacy_tls.ssl_set_fd(ssl, (int)fd) != 1) {
        ae_legacy_tls.ssl_free(ssl);
        ae_legacy_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail("tls_connect: cannot bind the socket", line, column);
    }
    char *host_name = (char *)malloc((size_t)host.len + 1u);
    if (!host_name) {
        ae_legacy_tls.ssl_free(ssl);
        ae_legacy_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail("tls_connect: out of memory", line, column);
    }
    if (host.len > 0) memcpy(host_name, host.ptr, (size_t)host.len);
    host_name[host.len] = 0;
    int is_ip = 0;
    for (int64_t i = 0; i < host.len; i++) {
        const char ch = host_name[i];
        if (ch == ':') { is_ip = 1; break; }
        if (ch != '.' && (ch < '0' || ch > '9')) { is_ip = 0; break; }
        if (i + 1 == host.len && ch >= '0' && ch <= '9') is_ip = 1;
    }
    int host_ok = 0;
    if (is_ip) {
        void *param = ae_legacy_tls.ssl_get0_param(ssl);
        host_ok = param && ae_legacy_tls.x509_verify_param_set1_ip_asc(param, host_name) == 1;
    } else {
        host_ok = ae_legacy_tls.ssl_set1_host(ssl, host_name) == 1;
    }
    if (!is_ip) (void)ae_legacy_tls.ssl_ctrl(ssl, 55, 0, (void *)host_name);
    if (!host_ok) {
        free(host_name);
        ae_legacy_tls.ssl_free(ssl);
        ae_legacy_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail("tls_connect: cannot configure certificate host verification", line, column);
    }
    if (ae_legacy_tls.ssl_connect(ssl) != 1) {
        char message[320];
        char detail[240];
        ae_legacy_tls_last_error(detail, sizeof detail);
        snprintf(message, sizeof message, "tls_connect: handshake failed: %s", detail);
        free(host_name);
        ae_legacy_tls.ssl_free(ssl);
        ae_legacy_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail(message, line, column);
    }
    const long verify_result = ae_legacy_tls.ssl_get_verify_result(ssl);
    if (verify_result != 0) {
        char message[160];
        snprintf(message, sizeof message, "tls_connect: certificate verification failed (%ld)", verify_result);
        free(host_name);
        ae_legacy_tls.ssl_free(ssl);
        ae_legacy_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail(message, line, column);
    }
    free(host_name);
    int slot = -1;
    for (int i = 0; i < AE_LEGACY_TLS_MAX_SLOTS; i++) {
        if (!ae_legacy_tls_slots[i].used) { slot = i; break; }
    }
    if (slot < 0) {
        ae_legacy_tls.ssl_free(ssl);
        ae_legacy_tls.ssl_ctx_free(ctx);
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(intptr_t)fd);
        ae_fail("tls_connect: too many open TLS connections", line, column);
    }
    ae_legacy_tls_slots[slot].ssl = ssl;
    ae_legacy_tls_slots[slot].ctx = ctx;
    ae_legacy_tls_slots[slot].fd = (int)fd;
    ae_legacy_tls_slots[slot].used = 1;
    return (int64_t)(slot + 1);
}

static int64_t ae_legacy_tls_os_send(int64_t handle, ae_strview data, size_t line, size_t column) {
    const int slot = ae_legacy_tls_slot_of(handle);
    if (slot < 0) ae_fail("tls_send on a closed handle", line, column);
    if (data.len <= 0) return 0;
    void *ssl = ae_legacy_tls_slots[slot].ssl;
    int64_t total = 0;
    while (total < data.len) {
        const int64_t remaining = data.len - total;
        const int chunk = remaining > 0x7fffffff ? 0x7fffffff : (int)remaining;
        const int written = ae_legacy_tls.ssl_write(ssl, data.ptr + total, chunk);
        if (written > 0) {
            total += written;
            continue;
        }
        const int err = ae_legacy_tls.ssl_get_error(ssl, written);
        if (err == 2 || err == 3) continue;
        char message[320];
        char detail[240];
        ae_legacy_tls_last_error(detail, sizeof detail);
        snprintf(message, sizeof message, "tls_send failed: %s", detail);
        ae_fail(message, line, column);
    }
    return total;
}

static ae_string ae_legacy_tls_os_recv(int64_t handle, int64_t limit, size_t line, size_t column) {
    const int slot = ae_legacy_tls_slot_of(handle);
    if (slot < 0) ae_fail("tls_recv on a closed handle", line, column);
    if (limit <= 0) return ae_legacy_empty_string(line, column);
    const size_t wanted = (size_t)limit;
    char *buffer = ae_alloc_try(wanted + 1u);
    if (!buffer) ae_fail("out of memory", line, column);
    const int request = wanted > 0x7fffffff ? 0x7fffffff : (int)wanted;
    void *ssl = ae_legacy_tls_slots[slot].ssl;
    for (;;) {
        const int got = ae_legacy_tls.ssl_read(ssl, buffer, request);
        if (got > 0) {
            buffer[got] = 0;
            ae_string result = { buffer, (int64_t)got };
            return result;
        }
        const int err = ae_legacy_tls.ssl_get_error(ssl, got);
        if (err == 6 || (got == 0 && err == 5 && errno == 0)) {
            ae_free(buffer);
            return ae_legacy_empty_string(line, column);
        }
        if (err == 2 || err == 3) continue;
        char message[320];
        char detail[240];
        ae_legacy_tls_last_error(detail, sizeof detail);
        snprintf(message, sizeof message, "tls_recv failed: %s", detail);
        ae_free(buffer);
        ae_fail(message, line, column);
    }
}

static int64_t ae_legacy_tls_os_wait_read(int64_t handle, int64_t timeout_ms) {
    const int index = ae_legacy_tls_slot_of(handle);
    if (index < 0 || timeout_ms < 0 || timeout_ms > 3600000) return -1;
    ae_legacy_tls_slot *slot = &ae_legacy_tls_slots[index];
    if (slot->fd < 0) return -1;
    if (ae_legacy_tls_state == 1 && ae_legacy_tls.ssl_pending
        && ae_legacy_tls.ssl_pending(slot->ssl) > 0) return 1;
    struct pollfd ready;
    ready.fd = slot->fd;
    ready.events = POLLIN;
    ready.revents = 0;
    int polled;
    do {
        polled = poll(&ready, 1, (int)timeout_ms);
    } while (polled < 0 && errno == EINTR);
    if (polled < 0) return -1;
    return polled > 0 ? 1 : 0;
}

static int64_t ae_legacy_tls_os_close(int64_t handle, size_t line, size_t column) {
    (void)line;
    (void)column;
    const int slot = ae_legacy_tls_slot_of(handle);
    if (slot < 0) return 0;
    (void)ae_legacy_tls.ssl_shutdown(ae_legacy_tls_slots[slot].ssl);
    ae_legacy_tls.ssl_free(ae_legacy_tls_slots[slot].ssl);
    ae_legacy_tls.ssl_ctx_free(ae_legacy_tls_slots[slot].ctx);
    (void)ae_net_tcp_os_close((ae_net_tcp_socket)ae_legacy_tls_slots[slot].fd);
    memset(&ae_legacy_tls_slots[slot], 0, sizeof ae_legacy_tls_slots[slot]);
    return 0;
}
#endif

#ifdef _WIN32
/* win32-header */
typedef struct ae_legacy_tls_slot {
    void *ssl;
    void *ctx;
    ae_net_tcp_socket fd;
    int have_socket;
    int used;
    uintptr_t cred[2];
    uintptr_t ctxt[2];
    int have_cred;
    int have_ctxt;
    unsigned long header_size;
    unsigned long trailer_size;
    unsigned long max_message;
    unsigned char *in;
    unsigned long in_len;
    unsigned long in_cap;
    unsigned char *pending;
    unsigned long pending_len;
    unsigned long pending_pos;
    unsigned long pending_cap;
} ae_legacy_tls_slot;

#define AE_LEGACY_TLS_MAX_SLOTS 64
#if defined(__GNUC__) || defined(__clang__)
#define AE_LEGACY_TLS_UNUSED __attribute__((unused))
#else
#define AE_LEGACY_TLS_UNUSED
#endif
static ae_legacy_tls_slot ae_legacy_tls_slots[AE_LEGACY_TLS_MAX_SLOTS] AE_LEGACY_TLS_UNUSED;

typedef struct ae_legacy_sec_handle {
    uintptr_t lower;
    uintptr_t upper;
} ae_legacy_sec_handle;

typedef struct ae_legacy_sec_buffer {
    unsigned long cb_buffer;
    unsigned long buffer_type;
    void *pv_buffer;
} ae_legacy_sec_buffer;

typedef struct ae_legacy_sec_buffer_desc {
    unsigned long version;
    unsigned long count;
    ae_legacy_sec_buffer *buffers;
} ae_legacy_sec_buffer_desc;

typedef struct ae_legacy_sec_stream_sizes {
    unsigned long header;
    unsigned long trailer;
    unsigned long maximum_message;
    unsigned long buffers;
    unsigned long block_size;
} ae_legacy_sec_stream_sizes;

#define AE_LEGACY_SEC_E_OK 0L
#define AE_LEGACY_SEC_I_CONTINUE_NEEDED 0x00090312L
#define AE_LEGACY_SEC_I_INCOMPLETE_CREDENTIALS 0x0009031DL
#define AE_LEGACY_SEC_I_CONTEXT_EXPIRED 0x00090317L
#define AE_LEGACY_SEC_E_INCOMPLETE_MESSAGE ((long)0x80090318)
#define AE_LEGACY_SECPKG_CRED_OUTBOUND 2UL
#define AE_LEGACY_SECBUFFER_VERSION 0UL
#define AE_LEGACY_SECBUFFER_EMPTY 0UL
#define AE_LEGACY_SECBUFFER_DATA 1UL
#define AE_LEGACY_SECBUFFER_TOKEN 2UL
#define AE_LEGACY_SECBUFFER_EXTRA 5UL
#define AE_LEGACY_SECBUFFER_STREAM_TRAILER 6UL
#define AE_LEGACY_SECBUFFER_STREAM_HEADER 7UL
#define AE_LEGACY_SECPKG_ATTR_STREAM_SIZES 4UL
#define AE_LEGACY_ISC_FLAGS (0x00000004UL | 0x00000008UL | 0x00000010UL | 0x00000100UL | 0x00004000UL | 0x00008000UL)

typedef long (__stdcall *ae_legacy_acquire_credentials_fn)(wchar_t *, wchar_t *, unsigned long, void *, void *, void *, void *, ae_legacy_sec_handle *, void *);
typedef long (__stdcall *ae_legacy_initialize_context_fn)(ae_legacy_sec_handle *, ae_legacy_sec_handle *, wchar_t *, unsigned long, unsigned long, unsigned long, ae_legacy_sec_buffer_desc *, unsigned long, ae_legacy_sec_handle *, ae_legacy_sec_buffer_desc *, unsigned long *, void *);
typedef long (__stdcall *ae_legacy_query_context_attributes_fn)(ae_legacy_sec_handle *, unsigned long, void *);
typedef long (__stdcall *ae_legacy_encrypt_message_fn)(ae_legacy_sec_handle *, unsigned long, ae_legacy_sec_buffer_desc *, unsigned long);
typedef long (__stdcall *ae_legacy_decrypt_message_fn)(ae_legacy_sec_handle *, ae_legacy_sec_buffer_desc *, unsigned long, unsigned long *);
typedef long (__stdcall *ae_legacy_free_context_buffer_fn)(void *);
typedef long (__stdcall *ae_legacy_delete_security_context_fn)(ae_legacy_sec_handle *);
typedef long (__stdcall *ae_legacy_free_credentials_handle_fn)(ae_legacy_sec_handle *);

typedef struct ae_legacy_schannel_api {
    void *library;
    ae_legacy_acquire_credentials_fn acquire;
    ae_legacy_initialize_context_fn initialize;
    ae_legacy_query_context_attributes_fn query;
    ae_legacy_encrypt_message_fn encrypt;
    ae_legacy_decrypt_message_fn decrypt;
    ae_legacy_free_context_buffer_fn free_buffer;
    ae_legacy_delete_security_context_fn delete_context;
    ae_legacy_free_credentials_handle_fn free_credentials;
} ae_legacy_schannel_api;

static ae_legacy_schannel_api ae_legacy_schannel AE_LEGACY_TLS_UNUSED;
static int ae_legacy_schannel_state AE_LEGACY_TLS_UNUSED = 0;

static int ae_legacy_schannel_load(void) { /* win32-header */
    if (ae_legacy_schannel_state != 0) return ae_legacy_schannel_state == 1;
    ae_legacy_schannel_state = 2;
    ae_legacy_schannel.library = (void *)LoadLibraryW(L"secur32.dll");
    if (!ae_legacy_schannel.library) return 0;
#define AE_LEGACY_SCHANNEL_RESOLVE(field, symbol) do { \
        void *resolved = (void *)GetProcAddress((HMODULE)ae_legacy_schannel.library, symbol); \
        if (!resolved) return 0; \
        memcpy(&ae_legacy_schannel.field, &resolved, sizeof resolved); \
    } while (0)
    AE_LEGACY_SCHANNEL_RESOLVE(acquire, "AcquireCredentialsHandleW");
    AE_LEGACY_SCHANNEL_RESOLVE(initialize, "InitializeSecurityContextW");
    AE_LEGACY_SCHANNEL_RESOLVE(query, "QueryContextAttributesW");
    AE_LEGACY_SCHANNEL_RESOLVE(encrypt, "EncryptMessage");
    AE_LEGACY_SCHANNEL_RESOLVE(decrypt, "DecryptMessage");
    AE_LEGACY_SCHANNEL_RESOLVE(free_buffer, "FreeContextBuffer");
    AE_LEGACY_SCHANNEL_RESOLVE(delete_context, "DeleteSecurityContext");
    AE_LEGACY_SCHANNEL_RESOLVE(free_credentials, "FreeCredentialsHandle");
#undef AE_LEGACY_SCHANNEL_RESOLVE
    ae_legacy_schannel_state = 1;
    return 1;
}

static int ae_legacy_tls_win_send_all(ae_net_tcp_socket fd, const char *data, unsigned long length) {
    unsigned long sent = 0;
    while (sent < length) {
        const int64_t written = ae_net_tcp_os_send(fd, data + sent, (int64_t)(length - sent));
        if (written <= 0) return 0;
        sent += (unsigned long)written;
    }
    return 1;
}

static unsigned long ae_legacy_tls_win_fill(ae_legacy_tls_slot *slot) { /* win32-header */
    if (slot->in_len == slot->in_cap) {
        const unsigned long grown = slot->in_cap == 0 ? 16384UL : slot->in_cap * 2UL;
        unsigned char *next = (unsigned char *)realloc(slot->in, grown);
        if (!next) ae_fail("out of memory", 0, 0);
        slot->in = next;
        slot->in_cap = grown;
    }
    const int64_t got = ae_net_tcp_os_recv(slot->fd, (char *)slot->in + slot->in_len, (int64_t)(slot->in_cap - slot->in_len));
    if (got <= 0) return 0;
    slot->in_len += (unsigned long)got;
    return (unsigned long)got;
}

static void ae_legacy_tls_win_release_slot(ae_legacy_tls_slot *slot) { /* win32-header */
    if (slot->have_ctxt) {
        (void)ae_legacy_schannel.delete_context((ae_legacy_sec_handle *)&slot->ctxt);
    }
    if (slot->have_cred) {
        (void)ae_legacy_schannel.free_credentials((ae_legacy_sec_handle *)&slot->cred);
    }
    if (slot->have_socket) {
        (void)ae_net_tcp_os_close(slot->fd);
    }
    free(slot->in);
    free(slot->pending);
    memset(slot, 0, sizeof *slot);
}

static int ae_legacy_tls_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_LEGACY_TLS_MAX_SLOTS) return -1;
    if (!ae_legacy_tls_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}

static int64_t ae_legacy_tls_os_connect(ae_strview host, int64_t port, size_t line, size_t column) { /* win32-header */
    if (!ae_legacy_schannel_load()) ae_fail("tls_connect: secur32.dll is not available", line, column);
    if (host.len < 0 || host.len > 0x7fffffff) ae_fail("tls_connect: the host name is not valid UTF-8", line, column);
    const int64_t raw_fd = ae_net_tcp_connect(host, port, line, column);
    int slot_index = -1;
    for (int i = 0; i < AE_LEGACY_TLS_MAX_SLOTS; i++) {
        if (!ae_legacy_tls_slots[i].used) { slot_index = i; break; }
    }
    if (slot_index < 0) {
        (void)ae_net_tcp_os_close((ae_net_tcp_socket)(uintptr_t)raw_fd);
        ae_fail("tls_connect: too many open TLS connections", line, column);
    }
    ae_legacy_tls_slot *slot = &ae_legacy_tls_slots[slot_index];
    memset(slot, 0, sizeof *slot);
    slot->fd = (ae_net_tcp_socket)(uintptr_t)raw_fd;
    slot->have_socket = 1;
    int units = host.len > 0
        ? MultiByteToWideChar(CP_UTF8, 0, host.ptr, (int)host.len, NULL, 0)
        : 0;
    if (units <= 0) {
        ae_legacy_tls_win_release_slot(slot);
        ae_fail("tls_connect: the host name is not valid UTF-8", line, column);
    }
    wchar_t *target = (wchar_t *)malloc(((size_t)units + 1u) * sizeof(wchar_t));
    if (!target) {
        ae_legacy_tls_win_release_slot(slot);
        ae_fail("tls_connect: out of memory", line, column);
    }
    if (MultiByteToWideChar(CP_UTF8, 0, host.ptr, (int)host.len, target, units) != units) {
        free(target);
        ae_legacy_tls_win_release_slot(slot);
        ae_fail("tls_connect: the host name is not valid UTF-8", line, column);
    }
    target[units] = 0;
    wchar_t package[] = L"Microsoft Unified Security Protocol Provider";
    long status = ae_legacy_schannel.acquire(NULL, package, AE_LEGACY_SECPKG_CRED_OUTBOUND,
                                             NULL, NULL, NULL, NULL,
                                             (ae_legacy_sec_handle *)&slot->cred, NULL);
    if (status != AE_LEGACY_SEC_E_OK) {
        free(target);
        ae_legacy_tls_win_release_slot(slot);
        ae_fail("tls_connect: cannot acquire an SChannel credential", line, column);
    }
    slot->have_cred = 1;
    unsigned long input_length = 0;
    for (int round = 0; round < 16; round++) {
        ae_legacy_sec_buffer output = { 0, AE_LEGACY_SECBUFFER_TOKEN, NULL };
        ae_legacy_sec_buffer_desc output_desc = { AE_LEGACY_SECBUFFER_VERSION, 1, &output };
        ae_legacy_sec_buffer input = { input_length, AE_LEGACY_SECBUFFER_TOKEN, input_length ? slot->in : NULL };
        ae_legacy_sec_buffer_desc input_desc = { AE_LEGACY_SECBUFFER_VERSION, 1, &input };
        unsigned long attributes = 0;
        status = ae_legacy_schannel.initialize(
            (ae_legacy_sec_handle *)&slot->cred,
            slot->have_ctxt ? (ae_legacy_sec_handle *)&slot->ctxt : NULL,
            target, AE_LEGACY_ISC_FLAGS, 0, 0,
            input_length ? &input_desc : NULL, 0,
            (ae_legacy_sec_handle *)&slot->ctxt, &output_desc, &attributes, NULL);
        slot->have_ctxt = 1;
        if (output.cb_buffer) {
            if (!ae_legacy_tls_win_send_all(slot->fd, (const char *)output.pv_buffer, output.cb_buffer)) {
                (void)ae_legacy_schannel.free_buffer(output.pv_buffer);
                free(target);
                ae_legacy_tls_win_release_slot(slot);
                ae_fail("tls_connect: cannot send the handshake token", line, column);
            }
            (void)ae_legacy_schannel.free_buffer(output.pv_buffer);
        }
        if (status == AE_LEGACY_SEC_E_OK) break;
        if (status != AE_LEGACY_SEC_I_CONTINUE_NEEDED
            && status != AE_LEGACY_SEC_I_INCOMPLETE_CREDENTIALS
            && status != AE_LEGACY_SEC_E_INCOMPLETE_MESSAGE) {
            char message[96];
            snprintf(message, sizeof message, "tls_connect: handshake failed (0x%08lx)", (unsigned long)status);
            free(target);
            ae_legacy_tls_win_release_slot(slot);
            ae_fail(message, line, column);
        }
        input_length = ae_legacy_tls_win_fill(slot);
        if (input_length == 0) {
            free(target);
            ae_legacy_tls_win_release_slot(slot);
            ae_fail("tls_connect: the server closed during the handshake", line, column);
        }
    }
    if (status != AE_LEGACY_SEC_E_OK) {
        free(target);
        ae_legacy_tls_win_release_slot(slot);
        ae_fail("tls_connect: the handshake did not complete", line, column);
    }
    free(target);
    ae_legacy_sec_stream_sizes sizes;
    memset(&sizes, 0, sizeof sizes);
    if (ae_legacy_schannel.query((ae_legacy_sec_handle *)&slot->ctxt, AE_LEGACY_SECPKG_ATTR_STREAM_SIZES, &sizes) != AE_LEGACY_SEC_E_OK) {
        ae_legacy_tls_win_release_slot(slot);
        ae_fail("tls_connect: cannot query the stream sizes", line, column);
    }
    slot->header_size = sizes.header;
    slot->trailer_size = sizes.trailer;
    slot->max_message = sizes.maximum_message;
    slot->used = 1;
    return (int64_t)(slot_index + 1);
}

static int64_t ae_legacy_tls_os_send(int64_t handle, ae_strview data, size_t line, size_t column) { /* win32-header */
    const int index = ae_legacy_tls_slot_of(handle);
    if (index < 0) ae_fail("tls_send on a closed handle", line, column);
    if (data.len <= 0) return 0;
    ae_legacy_tls_slot *slot = &ae_legacy_tls_slots[index];
    const unsigned long max_plain = slot->max_message ? slot->max_message : 16384UL;
    size_t offset = 0;
    while (offset < (size_t)data.len) {
        const size_t remaining = (size_t)data.len - offset;
        const unsigned long plain = remaining < (size_t)max_plain ? (unsigned long)remaining : max_plain;
        const unsigned long total = slot->header_size + plain + slot->trailer_size;
        unsigned char *buffer = (unsigned char *)malloc(total ? total : 1u);
        if (!buffer) ae_fail("out of memory", line, column);
        if (plain > 0) memcpy(buffer + slot->header_size, data.ptr + offset, (size_t)plain);
        ae_legacy_sec_buffer buffers[4];
        buffers[0].cb_buffer = slot->header_size;
        buffers[0].buffer_type = AE_LEGACY_SECBUFFER_STREAM_HEADER;
        buffers[0].pv_buffer = buffer;
        buffers[1].cb_buffer = plain;
        buffers[1].buffer_type = AE_LEGACY_SECBUFFER_DATA;
        buffers[1].pv_buffer = buffer + slot->header_size;
        buffers[2].cb_buffer = slot->trailer_size;
        buffers[2].buffer_type = AE_LEGACY_SECBUFFER_STREAM_TRAILER;
        buffers[2].pv_buffer = buffer + slot->header_size + plain;
        buffers[3].cb_buffer = 0;
        buffers[3].buffer_type = AE_LEGACY_SECBUFFER_EMPTY;
        buffers[3].pv_buffer = NULL;
        ae_legacy_sec_buffer_desc desc = { AE_LEGACY_SECBUFFER_VERSION, 4, buffers };
        const long status = ae_legacy_schannel.encrypt((ae_legacy_sec_handle *)&slot->ctxt, 0, &desc, 0);
        if (status != AE_LEGACY_SEC_E_OK) {
            free(buffer);
            ae_fail("tls_send: encryption failed", line, column);
        }
        const int ok = ae_legacy_tls_win_send_all(slot->fd, (const char *)buffer, total);
        free(buffer);
        if (!ok) ae_fail("tls_send: the connection closed", line, column);
        offset += (size_t)plain;
    }
    return data.len;
}

static ae_string ae_legacy_tls_os_recv(int64_t handle, int64_t limit, size_t line, size_t column) { /* win32-header */
    const int index = ae_legacy_tls_slot_of(handle);
    if (index < 0) ae_fail("tls_recv on a closed handle", line, column);
    if (limit <= 0) return ae_legacy_empty_string(line, column);
    ae_legacy_tls_slot *slot = &ae_legacy_tls_slots[index];
    if (slot->pending_len > slot->pending_pos) {
        const unsigned long available = slot->pending_len - slot->pending_pos;
        const unsigned long take = available < (unsigned long)limit ? available : (unsigned long)limit;
        char *held = (char *)ae_alloc_try((size_t)take + 1u);
        if (!held) ae_fail("out of memory", line, column);
        memcpy(held, slot->pending + slot->pending_pos, take);
        held[take] = 0;
        slot->pending_pos += take;
        if (slot->pending_pos == slot->pending_len) {
            slot->pending_len = 0;
            slot->pending_pos = 0;
        }
        ae_string result = { held, (int64_t)take };
        return result;
    }
    for (;;) {
        unsigned long record = 0;
        for (;;) {
            if (slot->in_len >= 5) {
                record = 5UL + (((unsigned long)slot->in[3] << 8) | (unsigned long)slot->in[4]);
                if (slot->in_len >= record) break;
            }
            if (ae_legacy_tls_win_fill(slot) == 0) return ae_legacy_empty_string(line, column);
        }
        ae_legacy_sec_buffer buffers[4];
        buffers[0].cb_buffer = record;
        buffers[0].buffer_type = AE_LEGACY_SECBUFFER_DATA;
        buffers[0].pv_buffer = slot->in;
        for (int i = 1; i < 4; i++) {
            buffers[i].cb_buffer = 0;
            buffers[i].buffer_type = AE_LEGACY_SECBUFFER_EMPTY;
            buffers[i].pv_buffer = NULL;
        }
        ae_legacy_sec_buffer_desc desc = { AE_LEGACY_SECBUFFER_VERSION, 4, buffers };
        unsigned long quality = 0;
        const long status = ae_legacy_schannel.decrypt((ae_legacy_sec_handle *)&slot->ctxt, &desc, 0, &quality);
        if (status == AE_LEGACY_SEC_E_INCOMPLETE_MESSAGE) {
            if (ae_legacy_tls_win_fill(slot) == 0) return ae_legacy_empty_string(line, column);
            continue;
        }
        if (status == AE_LEGACY_SEC_I_CONTEXT_EXPIRED) {
            slot->in_len = 0;
            return ae_legacy_empty_string(line, column);
        }
        if (status != AE_LEGACY_SEC_E_OK) ae_fail("tls_recv: decryption failed", line, column);
        const unsigned long plain = buffers[0].cb_buffer;
        const unsigned char *plain_ptr = (const unsigned char *)buffers[0].pv_buffer;
        const unsigned long remaining = slot->in_len > record ? slot->in_len - record : 0;
        if (plain > (unsigned long)limit) {
            const unsigned long keep = plain - (unsigned long)limit;
            if (slot->pending_cap < keep) {
                unsigned char *grown = (unsigned char *)realloc(slot->pending, keep);
                if (!grown) ae_fail("out of memory", line, column);
                slot->pending = grown;
                slot->pending_cap = keep;
            }
            memcpy(slot->pending, plain_ptr + (unsigned long)limit, keep);
            slot->pending_len = keep;
            slot->pending_pos = 0;
            const unsigned long take = (unsigned long)limit;
            char *out = (char *)ae_alloc_try((size_t)take + 1u);
            if (!out) ae_fail("out of memory", line, column);
            memcpy(out, plain_ptr, take);
            out[take] = 0;
            if (remaining) memmove(slot->in, slot->in + record, remaining);
            slot->in_len = remaining;
            ae_string result = { out, (int64_t)take };
            return result;
        }
        char *out = (char *)ae_alloc_try((size_t)plain + 1u);
        if (!out) ae_fail("out of memory", line, column);
        if (plain > 0) memcpy(out, plain_ptr, plain);
        out[plain] = 0;
        if (remaining) memmove(slot->in, slot->in + record, remaining);
        slot->in_len = remaining;
        ae_string result = { out, (int64_t)plain };
        return result;
    }
}

static int64_t ae_legacy_tls_os_wait_read(int64_t handle, int64_t timeout_ms) {
    const int index = ae_legacy_tls_slot_of(handle);
    if (index < 0 || timeout_ms < 0 || timeout_ms > 3600000) return -1;
    ae_legacy_tls_slot *slot = &ae_legacy_tls_slots[index];
    if (slot->pending_len > slot->pending_pos) return 1;
    if (slot->in_len >= 5) {
        const unsigned long record = 5UL + (((unsigned long)slot->in[3] << 8) | (unsigned long)slot->in[4]);
        if (slot->in_len >= record) return 1;
    }
    if (!slot->have_socket) return -1;
    const int ready = ae_net_tcp_os_wait_read(slot->fd, timeout_ms, 0, 0);
    return ready < 0 ? -1 : (ready > 0 ? 1 : 0);
}

static int64_t ae_legacy_tls_os_close(int64_t handle, size_t line, size_t column) { /* win32-header */
    (void)line;
    (void)column;
    const int slot = ae_legacy_tls_slot_of(handle);
    if (slot < 0) return 0;
    ae_legacy_tls_win_release_slot(&ae_legacy_tls_slots[slot]);
    return 0;
}
#endif

static int64_t ae_tls_connect(ae_strview host, int64_t port, size_t line, size_t column) {
    return ae_legacy_tls_os_connect(host, port, line, column);
}

static int64_t ae_tls_send(int64_t handle, ae_strview data, size_t line, size_t column) {
    return ae_legacy_tls_os_send(handle, data, line, column);
}

static ae_string ae_tls_recv(int64_t handle, int64_t limit, size_t line, size_t column) {
    return ae_legacy_tls_os_recv(handle, limit, line, column);
}

static int64_t ae_tls_close(int64_t handle, size_t line, size_t column) {
    return ae_legacy_tls_os_close(handle, line, column);
}

static int64_t ae_legacy_tls_wait_read_impl(int64_t handle, int64_t timeout_ms) {
    return ae_legacy_tls_os_wait_read(handle, timeout_ms);
}

// These two entry points are declared by std/net/tls.ae and std/std/proc.ae;
// they stay externally visible because foreign declarations cannot bind to
// internal linkage.
// unit: ae_proc_wait_read_ffi
int64_t ae_proc_wait_read_ffi(int64_t handle, int64_t which, int64_t timeout_ms) {
    return ae_legacy_proc_wait_read_impl(handle, which, timeout_ms);
}
// unit: -

// unit: ae_tls_wait_read_ffi
int64_t ae_tls_wait_read_ffi(int64_t handle, int64_t timeout_ms) {
    return ae_legacy_tls_wait_read_impl(handle, timeout_ms);
}
// unit: -
