// Terminal raw mode and single-key reads. Windows flips the console mode
// bits and enables virtual-terminal input/output; Linux uses termios. A read
// returns the bytes that arrived (one key, or a whole escape sequence), or an
// empty string on timeout and end of input.
#define AE_TERM_STDIN 0xFFFFFFF6u
#define AE_TERM_STDOUT 0xFFFFFFF5u

#if defined(__GNUC__) || defined(__clang__)
#define AE_TERM_UNUSED __attribute__((unused))
#else
#define AE_TERM_UNUSED
#endif
#ifdef _WIN32
extern int DeviceIoControl(void *device, unsigned long code, void *in, unsigned long in_size, void *out, unsigned long out_size, unsigned long *returned, void *overlapped);
extern unsigned long GetFinalPathNameByHandleW(void *handle, wchar_t *path, unsigned long capacity, unsigned long flags);
extern unsigned char CreateSymbolicLinkW(const wchar_t *link, const wchar_t *target, unsigned long flags);
extern unsigned long GetLastError(void);
extern void *GetStdHandle(unsigned long which);
extern int GetConsoleMode(void *handle, unsigned long *mode);
extern int SetConsoleMode(void *handle, unsigned long mode);
extern int SetConsoleCtrlHandler(int (__stdcall *handler)(unsigned long), int add);
extern int PeekConsoleInputW(void *handle, void *records, unsigned long length, unsigned long *read);
extern int ReadConsoleInputW(void *handle, void *records, unsigned long length, unsigned long *read);
extern unsigned long WaitForSingleObject(void *handle, unsigned long ms);
extern int ReadFile(void *handle, void *buffer, unsigned long bytes, unsigned long *read, void *overlapped);
static unsigned long ae_term_saved_mode AE_TERM_UNUSED = 0;
static unsigned long ae_term_saved_out_mode AE_TERM_UNUSED = 0;
static int ae_term_saved_in_valid AE_TERM_UNUSED = 0;
static int ae_term_saved_out_valid AE_TERM_UNUSED = 0;
static volatile int ae_term_raw_active AE_TERM_UNUSED = 0;
#else
#include <termios.h>
#include <sys/select.h>
#include <sys/ioctl.h>
#include <execinfo.h>
static struct termios ae_term_saved_termios AE_TERM_UNUSED;
static const int ae_term_signals[] AE_TERM_UNUSED = { SIGINT, SIGTERM, SIGHUP, SIGQUIT };
static struct sigaction ae_term_previous_actions[4] AE_TERM_UNUSED;
static unsigned char ae_term_signal_installed[4] AE_TERM_UNUSED;
static volatile sig_atomic_t ae_term_raw_active AE_TERM_UNUSED = 0;
#endif
static int ae_term_guard_installed AE_TERM_UNUSED = 0;

static void ae_term_restore_modes(void) {
#ifdef _WIN32
    if (!ae_term_raw_active) return;
    if (ae_term_saved_in_valid) {
        void *input = GetStdHandle(AE_TERM_STDIN);
        (void)SetConsoleMode(input, ae_term_saved_mode);
    }
    if (ae_term_saved_out_valid) {
        void *output = GetStdHandle(AE_TERM_STDOUT);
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

static inline int64_t ae_term_raw_on(size_t line, size_t column) {
    (void)line;
    (void)column;
#ifdef _WIN32
    void *input = GetStdHandle(AE_TERM_STDIN);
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
    void *output = GetStdHandle(AE_TERM_STDOUT);
    unsigned long out_mode = 0;
    if (GetConsoleMode(output, &out_mode)) {
        if (!was_active) {
            ae_term_saved_out_mode = out_mode;
            ae_term_saved_out_valid = 1;
        }
        (void)SetConsoleMode(output, out_mode | 0x0004u); // ENABLE_VIRTUAL_TERMINAL_PROCESSING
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

static inline int64_t ae_term_raw_off(size_t line, size_t column) {
    (void)line;
    (void)column;
#ifdef _WIN32
    if (!ae_term_raw_active) return 0;
    ae_term_restore_modes();
    return 1;
#else
    if (!ae_term_raw_active) return 0;
    ae_term_restore_modes();
    ae_term_restore_signal_handlers();
    return 1;
#endif
}

#ifdef _WIN32
typedef struct ae_console_screen_buffer_info {
    short size_x;
    short size_y;
    short cursor_x;
    short cursor_y;
    unsigned short attributes;
    short left;
    short top;
    short right;
    short bottom;
    short max_x;
    short max_y;
} ae_console_screen_buffer_info;
extern __declspec(dllimport) int GetConsoleScreenBufferInfo(void *handle, ae_console_screen_buffer_info *info);
#endif

static inline int64_t ae_term_cols(size_t line, size_t column) {
    (void)line;
    (void)column;
#ifdef _WIN32
    void *output = GetStdHandle(AE_TERM_STDOUT);
    ae_console_screen_buffer_info info;
    if (!GetConsoleScreenBufferInfo(output, &info)) return 0;
    const int width = (int)info.right - (int)info.left + 1;
    return width > 0 ? (int64_t)width : 0;
#else
    struct winsize ws;
    if (ioctl(1, TIOCGWINSZ, &ws) != 0) return 0;
    return (int64_t)ws.ws_col;
#endif
}

static inline int64_t ae_term_rows(size_t line, size_t column) {
    (void)line;
    (void)column;
#ifdef _WIN32
    void *output = GetStdHandle(AE_TERM_STDOUT);
    ae_console_screen_buffer_info info;
    if (!GetConsoleScreenBufferInfo(output, &info)) return 0;
    const int height = (int)info.bottom - (int)info.top + 1;
    return height > 0 ? (int64_t)height : 0;
#else
    struct winsize ws;
    if (ioctl(1, TIOCGWINSZ, &ws) != 0) return 0;
    return (int64_t)ws.ws_row;
#endif
}

#ifndef _WIN32
static volatile sig_atomic_t ae_term_sigwinch_flag = 0;
static int ae_term_sigwinch_installed = 0;
static void ae_term_on_sigwinch(int sig) {
    (void)sig;
    ae_term_sigwinch_flag = 1;
}
#endif

int64_t ae_term_resize_pending_ffi(void) {
#ifdef _WIN32
    void *input = GetStdHandle(AE_TERM_STDIN);
    typedef struct ae_console_input_record {
        unsigned short event_type;
        unsigned short reserved;
        unsigned char payload[16];
    } ae_console_input_record;
    ae_console_input_record record;
    unsigned long got = 0;
    if (PeekConsoleInputW(input, &record, 1, &got) && got == 1 && record.event_type == 0x0004u) {
        (void)ReadConsoleInputW(input, &record, 1, &got);
        return got == 1 ? 1 : 0;
    }
#else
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

static inline ae_str ae_term_read_key(int64_t timeout_ms, size_t line, size_t column) {
    (void)line;
    (void)column;
    char buffer[64];
#ifdef _WIN32
    void *input = GetStdHandle(AE_TERM_STDIN);
    if (!input || input == (void *)(uintptr_t)-1) return ae_str_from_parts("", 0, false);
    unsigned long mode = 0;
    // Console and redirected-pipe handles need different readiness probing.
    if (GetConsoleMode(input, &mode)) {
        const unsigned long wait = timeout_ms < 0 ? 0xFFFFFFFFu
            : timeout_ms >= 0xFFFFFFFE ? 0xFFFFFFFEu : (unsigned long)timeout_ms;
        if (WaitForSingleObject(input, wait) != 0) return ae_str_from_parts("", 0, false);
        unsigned long got = 0;
        if (!ReadFile(input, buffer, (unsigned long)sizeof buffer, &got, NULL) || got == 0) {
            return ae_str_from_parts("", 0, false);
        }
        char *out = (char *)ae_alloc_try((size_t)got);
        if (!out) ae_trap("out of memory");
        memcpy(out, buffer, (size_t)got);
        return ae_str_from_parts(out, (int64_t)got, true);
    }
    extern int PeekNamedPipe(void *pipe, void *buffer, unsigned long size,
                             unsigned long *read, unsigned long *available,
                             unsigned long *left);
    extern void Sleep(unsigned long ms);
    extern unsigned long long GetTickCount64(void);
    const unsigned long long started = GetTickCount64();
    for (;;) {
        unsigned long available = 0;
        if (!PeekNamedPipe(input, NULL, 0, NULL, &available, NULL)) {
            return ae_str_from_parts("", 0, false);
        }
        if (available > 0) {
            unsigned long request = available < (unsigned long)sizeof buffer
                ? available : (unsigned long)sizeof buffer;
            unsigned long got = 0;
            if (!ReadFile(input, buffer, request, &got, NULL) || got == 0) {
                return ae_str_from_parts("", 0, false);
            }
            char *out = (char *)ae_alloc_try((size_t)got);
            if (!out) ae_trap("out of memory");
            memcpy(out, buffer, (size_t)got);
            return ae_str_from_parts(out, (int64_t)got, true);
        }
        if (timeout_ms == 0) return ae_str_from_parts("", 0, false);
        unsigned long pause_ms = 10;
        if (timeout_ms > 0) {
            const unsigned long long elapsed = GetTickCount64() - started;
            if (elapsed >= (unsigned long long)timeout_ms) {
                return ae_str_from_parts("", 0, false);
            }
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
    if (select(1, &set, NULL, NULL, limit_ptr) <= 0) return ae_str_from_parts("", 0, false);
    const ssize_t got = read(0, buffer, sizeof buffer);
    if (got <= 0) return ae_str_from_parts("", 0, false);
    char *out = (char *)ae_alloc_try((size_t)got);
    if (!out) ae_trap("out of memory");
    memcpy(out, buffer, (size_t)got);
    return ae_str_from_parts(out, (int64_t)got, true);
#endif
}

// Subprocess sessions with three independent streams. Each child gets its
// own stdin pipe and one reader thread per output pipe, so reading stdout
// never blocks on a child that is filling stderr. The child runs in its own
// process group, which `proc_kill` signals as a whole.
#ifndef _WIN32
#include <sys/wait.h>
#include <signal.h>
#include <fcntl.h>
#include <threads.h>
#include <poll.h>

typedef struct ae_proc_stream {
    int fd;
    char *data;
    size_t len;
    size_t cap;
    size_t pos;
    int eof;
    _Atomic int stopping;
    mtx_t lock;
    cnd_t cond;
} ae_proc_stream;

typedef struct ae_proc_slot {
    int used;
    int pty;
    pid_t pid;
    int stdin_fd;
    ae_proc_stream out;
    ae_proc_stream err;
    thrd_t out_thread;
    thrd_t err_thread;
    int out_thread_valid;
    int err_thread_valid;
    int waited;
    int status;
} ae_proc_slot;

#define AE_PROC_MAX_SLOTS 32
#if defined(__GNUC__) || defined(__clang__)
#define AE_PROC_UNUSED __attribute__((unused))
#else
#define AE_PROC_UNUSED
#endif
static ae_proc_slot ae_proc_slots[AE_PROC_MAX_SLOTS] AE_PROC_UNUSED;

#define AE_PROC_BUFFER_LIMIT (1024u * 1024u)

static int ae_proc_reader(void *arg) {
    ae_proc_stream *stream = (ae_proc_stream *)arg;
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
            while (stream->len - stream->pos >= AE_PROC_BUFFER_LIMIT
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
                size_t cap = stream->cap == 0 ? 8192 : stream->cap;
                while (cap < need) cap *= 2;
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

static int ae_proc_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_PROC_MAX_SLOTS) return -1;
    if (!ae_proc_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}

static void ae_proc_release_slot(ae_proc_slot *slot) {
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
#endif

#ifdef _WIN32
typedef struct {
    unsigned long cb;
    wchar_t *lpReserved;
    wchar_t *lpDesktop;
    wchar_t *lpTitle;
    unsigned long dwX;
    unsigned long dwY;
    unsigned long dwXSize;
    unsigned long dwYSize;
    unsigned long dwXCountChars;
    unsigned long dwYCountChars;
    unsigned long dwFillAttribute;
    unsigned long dwFlags;
    unsigned short wShowWindow;
    unsigned short cbReserved2;
    unsigned char *lpReserved2;
    void *hStdInput;
    void *hStdOutput;
    void *hStdError;
} ae_proc_win_startup_info;
typedef struct {
    ae_proc_win_startup_info base;
    void *attribute_list;
} ae_proc_win_startup_info_ex;
typedef struct {
    void *hProcess;
    void *hThread;
    unsigned long process_id;
    unsigned long thread_id;
} ae_proc_win_process_info;
typedef struct {
    short x;
    short y;
} ae_proc_win_coord;
typedef struct {
    unsigned long length;
    void *descriptor;
    int inherit;
} ae_proc_win_security_attributes;

struct _RTL_SRWLOCK;
struct _RTL_CONDITION_VARIABLE;
struct _SECURITY_ATTRIBUTES;
extern void InitializeSRWLock(struct _RTL_SRWLOCK *lock);
extern void AcquireSRWLockExclusive(struct _RTL_SRWLOCK *lock);
extern void ReleaseSRWLockExclusive(struct _RTL_SRWLOCK *lock);
extern void InitializeConditionVariable(struct _RTL_CONDITION_VARIABLE *cv);
extern int SleepConditionVariableSRW(struct _RTL_CONDITION_VARIABLE *cv, struct _RTL_SRWLOCK *lock, unsigned long ms, unsigned long flags);
extern void WakeAllConditionVariable(struct _RTL_CONDITION_VARIABLE *cv);
extern void Sleep(unsigned long ms);
extern int CreatePipe(void **read_pipe, void **write_pipe, void *attributes, unsigned long size);
extern int SetHandleInformation(void *object, unsigned long mask, unsigned long flags);
extern int PeekNamedPipe(void *pipe, void *buffer, unsigned long size, unsigned long *read, unsigned long *available, unsigned long *left);
extern int ReadFile(void *file, void *buffer, unsigned long bytes, unsigned long *read, void *overlapped);
extern int WriteFile(void *file, const void *buffer, unsigned long bytes, unsigned long *written, void *overlapped);
extern void *CreateThread(struct _SECURITY_ATTRIBUTES *attributes, size_t stack, unsigned long (*start)(void *), void *parameter, unsigned long flags, unsigned long *id);
extern int CreateProcessW(wchar_t *application, wchar_t *command, void *process_attributes,
                          void *thread_attributes, int inherit_handles, unsigned long flags,
                          void *environment, wchar_t *directory, void *startup, void *info);
extern void *CreateJobObjectW(void *attributes, const wchar_t *name);
extern int AssignProcessToJobObject(void *job, void *process);
extern int TerminateJobObject(void *job, unsigned int exit_code);
extern int TerminateProcess(void *process, unsigned int exit_code);
extern unsigned long ResumeThread(void *thread);
extern int GetExitCodeProcess(void *process, unsigned long *code);
extern unsigned long WaitForSingleObject(void *handle, unsigned long milliseconds);
extern int CloseHandle(void *handle);
extern unsigned long GetLastError(void);
extern long CreatePseudoConsole(ae_proc_win_coord size, void *input, void *output, unsigned long flags, void **pseudo_console);
extern long ResizePseudoConsole(void *pseudo_console, ae_proc_win_coord size);
extern void ClosePseudoConsole(void *pseudo_console);
extern int InitializeProcThreadAttributeList(void *list, unsigned long count, unsigned long flags, size_t *size);
extern int UpdateProcThreadAttribute(void *list, unsigned long flags, size_t attribute, void *value, size_t size, void *previous, size_t *return_size);
extern void DeleteProcThreadAttributeList(void *list);

#define AE_PROC_WIN_MAX_SLOTS 32
#if defined(__GNUC__) || defined(__clang__)
#define AE_PROC_WIN_UNUSED __attribute__((unused))
#else
#define AE_PROC_WIN_UNUSED
#endif
#define AE_PROC_WIN_BUFFER_LIMIT (1024u * 1024u)
typedef struct {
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
} ae_proc_win_stream;
typedef struct {
    int used;
    int pty;
    int waited;
    int status;
    void *process;
    void *job;
    void *pseudo_console;
    void *stdin_fd;
    ae_proc_win_stream out;
    ae_proc_win_stream err;
    void *out_thread;
    void *err_thread;
} ae_proc_win_slot;
static ae_proc_win_slot ae_proc_win_slots[AE_PROC_WIN_MAX_SLOTS] AE_PROC_WIN_UNUSED;

#define AE_PROC_WIN_LOCK(s) AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&(s)->lock_storage)
#define AE_PROC_WIN_UNLOCK(s) ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&(s)->lock_storage)
#define AE_PROC_WIN_WAIT(s, ms) SleepConditionVariableSRW((struct _RTL_CONDITION_VARIABLE *)&(s)->cond_storage, (struct _RTL_SRWLOCK *)&(s)->lock_storage, (ms), 0)
#define AE_PROC_WIN_WAKE_ALL(s) WakeAllConditionVariable((struct _RTL_CONDITION_VARIABLE *)&(s)->cond_storage)

static void ae_proc_win_stream_init(ae_proc_win_stream *stream, void *fd) {
    memset(stream, 0, sizeof *stream);
    stream->fd = fd;
    stream->eof = fd ? 0 : 1;
    InitializeSRWLock((struct _RTL_SRWLOCK *)&stream->lock_storage);
    InitializeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&stream->cond_storage);
}
static void ae_proc_win_stream_wake(ae_proc_win_stream *stream) {
    AE_PROC_WIN_LOCK(stream);
    AE_PROC_WIN_WAKE_ALL(stream);
    AE_PROC_WIN_UNLOCK(stream);
}
static unsigned long ae_proc_win_reader(void *arg) {
    ae_proc_win_stream *stream = (ae_proc_win_stream *)arg;
    char buffer[8192];
    for (;;) {
        if (atomic_load_explicit(&stream->stopping, memory_order_acquire)) break;
        unsigned long available = 0;
        if (!PeekNamedPipe(stream->fd, NULL, 0, NULL, &available, NULL)) break;
        if (available == 0) {
            Sleep(10);
            continue;
        }
        unsigned long want = available < sizeof buffer ? available : (unsigned long)sizeof buffer;
        unsigned long got = 0;
        if (!ReadFile(stream->fd, buffer, want, &got, NULL) || got == 0) break;
        AE_PROC_WIN_LOCK(stream);
        while (stream->len - stream->pos >= AE_PROC_WIN_BUFFER_LIMIT
               && !atomic_load_explicit(&stream->stopping, memory_order_acquire)
               && !atomic_load_explicit(&stream->discarding, memory_order_acquire)) {
            (void)AE_PROC_WIN_WAIT(stream, 0xFFFFFFFFu);
        }
        if (atomic_load_explicit(&stream->stopping, memory_order_acquire)) {
            AE_PROC_WIN_UNLOCK(stream);
            break;
        }
        if (atomic_load_explicit(&stream->discarding, memory_order_acquire)) {
            stream->len = 0;
            stream->pos = 0;
            AE_PROC_WIN_WAKE_ALL(stream);
            AE_PROC_WIN_UNLOCK(stream);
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
            size_t cap = stream->cap == 0 ? 8192 : stream->cap;
            while (cap < need) cap *= 2;
            char *grown = (char *)realloc(stream->data, cap);
            if (!grown) {
                stream->eof = 1;
                AE_PROC_WIN_WAKE_ALL(stream);
                AE_PROC_WIN_UNLOCK(stream);
                break;
            }
            stream->data = grown;
            stream->cap = cap;
        }
        memcpy(stream->data + stream->len, buffer, (size_t)got);
        stream->len = need;
        AE_PROC_WIN_WAKE_ALL(stream);
        AE_PROC_WIN_UNLOCK(stream);
    }
    AE_PROC_WIN_LOCK(stream);
    stream->eof = 1;
    AE_PROC_WIN_WAKE_ALL(stream);
    AE_PROC_WIN_UNLOCK(stream);
    return 0;
}
static int ae_proc_win_slot_of(int64_t handle) {
    if (handle < 1 || handle > AE_PROC_WIN_MAX_SLOTS) return -1;
    if (!ae_proc_win_slots[handle - 1].used) return -1;
    return (int)(handle - 1);
}
static void ae_proc_win_release(ae_proc_win_slot *slot) {
    if (slot->pseudo_console) {
        if (slot->out.fd && (!slot->out_thread
            || WaitForSingleObject(slot->out_thread, 0) == 0)) {
            CloseHandle(slot->out.fd);
            slot->out.fd = NULL;
        }
        atomic_store_explicit(&slot->out.discarding, 1, memory_order_release);
        AE_PROC_WIN_LOCK(&slot->out);
        slot->out.len = 0;
        slot->out.pos = 0;
        AE_PROC_WIN_WAKE_ALL(&slot->out);
        AE_PROC_WIN_UNLOCK(&slot->out);
        ClosePseudoConsole(slot->pseudo_console);
        slot->pseudo_console = NULL;
    }
    atomic_store_explicit(&slot->out.stopping, 1, memory_order_release);
    atomic_store_explicit(&slot->err.stopping, 1, memory_order_release);
    ae_proc_win_stream_wake(&slot->out);
    ae_proc_win_stream_wake(&slot->err);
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
static wchar_t *ae_proc_win_command_line(ae_str command) {
    const char *prefix = "cmd.exe /d /s /c \"";
    const size_t prefix_len = strlen(prefix);
    const size_t narrow_len = prefix_len + (size_t)command.len + 1u;
    char *narrow = (char *)malloc(narrow_len + 1u);
    if (!narrow) return NULL;
    memcpy(narrow, prefix, prefix_len);
    if (command.len > 0) memcpy(narrow + prefix_len, command.ptr, (size_t)command.len);
    narrow[narrow_len - 1u] = '"';
    narrow[narrow_len] = 0;
    const int units = MultiByteToWideChar(65001, 0, narrow, (int)narrow_len, NULL, 0);
    wchar_t *wide = NULL;
    if (units > 0) {
        wide = (wchar_t *)malloc(((size_t)units + 1u) * sizeof(wchar_t));
        if (wide && MultiByteToWideChar(65001, 0, narrow, (int)narrow_len, wide, units) == units) {
            wide[units] = 0;
        } else {
            free(wide);
            wide = NULL;
        }
    }
    free(narrow);
    return wide;
}
static int64_t ae_proc_win_spawn(ae_str command, int pty, size_t line, size_t column) {
    int index = -1;
    for (int i = 0; i < AE_PROC_WIN_MAX_SLOTS; i++) {
        if (!ae_proc_win_slots[i].used) { index = i; break; }
    }
    if (index < 0) ae_fail_at("proc_spawn: too many running processes", line, column);
    void *in_read = NULL;
    void *in_write = NULL;
    void *out_read = NULL;
    void *out_write = NULL;
    void *err_read = NULL;
    void *err_write = NULL;
    void *pseudo_console = NULL;
    void *attribute_list = NULL;
    int attribute_list_ready = 0;
    void *job = NULL;
    wchar_t *wide = ae_proc_win_command_line(command);
    if (!wide) ae_fail_at("proc_spawn: invalid command line", line, column);
    ae_proc_win_security_attributes attributes;
    memset(&attributes, 0, sizeof attributes);
    attributes.length = (unsigned long)sizeof attributes;
    attributes.inherit = 1;
    int created = 0;
    if (pty) {
        if (!CreatePipe(&in_read, &in_write, &attributes, 0)
            || !CreatePipe(&out_read, &out_write, &attributes, 0)
            || !SetHandleInformation(in_write, 1u, 0u)
            || !SetHandleInformation(out_read, 1u, 0u)) goto cleanup;
        ae_proc_win_coord size;
        size.x = 80;
        size.y = 24;
        if (CreatePseudoConsole(size, in_read, out_write, 0, &pseudo_console) != 0) goto cleanup;
        CloseHandle(in_read);
        in_read = NULL;
        CloseHandle(out_write);
        out_write = NULL;
        size_t bytes = 0;
        (void)InitializeProcThreadAttributeList(NULL, 1, 0, &bytes);
        if (bytes == 0) goto cleanup;
        attribute_list = malloc(bytes);
        if (!attribute_list || !InitializeProcThreadAttributeList(attribute_list, 1, 0, &bytes)) goto cleanup;
        attribute_list_ready = 1;
        if (!UpdateProcThreadAttribute(attribute_list, 0, 0x00020016u, pseudo_console, sizeof pseudo_console, NULL, NULL)) goto cleanup;
    } else {
        if (!CreatePipe(&in_read, &in_write, &attributes, 0)
            || !CreatePipe(&out_read, &out_write, &attributes, 0)
            || !CreatePipe(&err_read, &err_write, &attributes, 0)
            || !SetHandleInformation(in_write, 1u, 0u)
            || !SetHandleInformation(out_read, 1u, 0u)
            || !SetHandleInformation(err_read, 1u, 0u)) goto cleanup;
    }
    ae_proc_win_startup_info_ex startup_ex;
    memset(&startup_ex, 0, sizeof startup_ex);
    void *startup_ptr = NULL;
    unsigned long creation_flags = 0x00000004ul;
    if (pty) {
        startup_ex.base.cb = (unsigned long)sizeof startup_ex;
        startup_ex.attribute_list = attribute_list;
        startup_ptr = &startup_ex;
        creation_flags |= 0x00080000ul;
    } else {
        startup_ex.base.cb = (unsigned long)sizeof startup_ex.base;
        startup_ex.base.dwFlags = 0x00000100ul;
        startup_ex.base.hStdInput = in_read;
        startup_ex.base.hStdOutput = out_write;
        startup_ex.base.hStdError = err_write;
        startup_ptr = &startup_ex.base;
        creation_flags |= 0x08000000ul;
    }
    ae_proc_win_process_info process;
    memset(&process, 0, sizeof process);
    // ConPTY delivers its console through the process attribute list; inheriting
    // the parent's standard handles would attach the child to the wrong console.
    if (!CreateProcessW(NULL, wide, NULL, NULL, pty ? 0 : 1, creation_flags, NULL, NULL, startup_ptr, &process)) goto cleanup;
    created = 1;
    job = CreateJobObjectW(NULL, NULL);
    if (job && !AssignProcessToJobObject(job, process.hProcess)) {
        CloseHandle(job);
        job = NULL;
    }
    if (ResumeThread(process.hThread) == 0xFFFFFFFFu) {
        (void)TerminateProcess(process.hProcess, 1);
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
        process.hThread = NULL;
        process.hProcess = NULL;
        created = 0;
        goto cleanup;
    }
    CloseHandle(process.hThread);
    process.hThread = NULL;
    if (attribute_list) {
        DeleteProcThreadAttributeList(attribute_list);
        free(attribute_list);
        attribute_list = NULL;
        attribute_list_ready = 0;
    }
    if (!pty) {
        CloseHandle(in_read); in_read = NULL;
        CloseHandle(out_write); out_write = NULL;
        CloseHandle(err_write); err_write = NULL;
    }
    ae_proc_win_slot *slot = &ae_proc_win_slots[index];
    memset(slot, 0, sizeof *slot);
    slot->used = 1;
    slot->pty = pty;
    slot->process = process.hProcess;
    slot->job = job;
    slot->pseudo_console = pseudo_console;
    slot->stdin_fd = in_write;
    slot->status = -1;
    ae_proc_win_stream_init(&slot->out, out_read);
    ae_proc_win_stream_init(&slot->err, pty ? NULL : err_read);
    if (pty) {
        err_read = NULL;
        err_write = NULL;
    }
    slot->out_thread = CreateThread(NULL, 0, ae_proc_win_reader, &slot->out, 0, NULL);
    if (!slot->out_thread) {
        slot->out.eof = 1;
    }
    if (!pty) {
        slot->err_thread = CreateThread(NULL, 0, ae_proc_win_reader, &slot->err, 0, NULL);
        if (!slot->err_thread) slot->err.eof = 1;
    }
    free(wide);
    return (int64_t)(index + 1);
cleanup:
    if (attribute_list) {
        if (attribute_list_ready) DeleteProcThreadAttributeList(attribute_list);
        free(attribute_list);
    }
    if (in_read) CloseHandle(in_read);
    if (in_write) CloseHandle(in_write);
    if (out_read) CloseHandle(out_read);
    if (out_write) CloseHandle(out_write);
    if (err_read) CloseHandle(err_read);
    if (err_write) CloseHandle(err_write);
    if (pseudo_console) ClosePseudoConsole(pseudo_console);
    if (job) CloseHandle(job);
    if (created && process.hProcess) CloseHandle(process.hProcess);
    free(wide);
    ae_fail_at(created ? "proc_spawn: cannot resume the process" : "proc_spawn: cannot start the process", line, column);
    return 0;
}
#endif

static inline int64_t ae_proc_spawn(ae_str command, size_t line, size_t column) {
#ifndef _WIN32
    int index = -1;
    for (int i = 0; i < AE_PROC_MAX_SLOTS; i++) {
        if (!ae_proc_slots[i].used) { index = i; break; }
    }
    if (index < 0) ae_fail_at("proc_spawn: too many running processes", line, column);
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
        ae_fail_at("proc_spawn: cannot create pipes", line, column);
    }
    const pid_t pid = fork();
    if (pid < 0) {
        close(in_pipe[0]); close(in_pipe[1]);
        close(out_pipe[0]); close(out_pipe[1]);
        close(err_pipe[0]); close(err_pipe[1]);
        close(sync_pipe[0]); close(sync_pipe[1]);
        ae_fail_at("proc_spawn: fork failed", line, column);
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
        while (write(sync_pipe[1], &ready, 1) < 0 && errno == EINTR) {}
        close(sync_pipe[1]);
        execl("/bin/sh", "sh", "-c", command.ptr, (char *)NULL);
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
    ae_proc_slot *slot = &ae_proc_slots[index];
    memset(slot, 0, sizeof *slot);
    slot->used = 1;
    slot->pid = pid;
    slot->stdin_fd = in_pipe[1];
    slot->status = -1;
    slot->out.fd = out_pipe[0];
    slot->err.fd = err_pipe[0];
    if (mtx_init(&slot->out.lock, mtx_plain) != thrd_success || cnd_init(&slot->out.cond) != thrd_success
        || mtx_init(&slot->err.lock, mtx_plain) != thrd_success || cnd_init(&slot->err.cond) != thrd_success) {
        close(slot->stdin_fd);
        close(slot->out.fd);
        close(slot->err.fd);
        (void)kill(-pid, SIGKILL);
        memset(slot, 0, sizeof *slot);
        ae_fail_at("proc_spawn: cannot initialize the reader locks", line, column);
    }
    slot->out_thread_valid = thrd_create(&slot->out_thread, ae_proc_reader, &slot->out) == thrd_success;
    if (!slot->out_thread_valid) {
        close(slot->out.fd);
        slot->out.fd = -1;
        slot->out.eof = 1;
    }
    slot->err_thread_valid = thrd_create(&slot->err_thread, ae_proc_reader, &slot->err) == thrd_success;
    if (!slot->err_thread_valid) {
        close(slot->err.fd);
        slot->err.fd = -1;
        slot->err.eof = 1;
    }
    return (int64_t)(index + 1);
#else
    return ae_proc_win_spawn(command, 0, line, column);
#endif
}

static inline int64_t ae_proc_spawn_pty(ae_str command, size_t line, size_t column) {
#ifndef _WIN32
    int index = -1;
    for (int i = 0; i < AE_PROC_MAX_SLOTS; i++) {
        if (!ae_proc_slots[i].used) { index = i; break; }
    }
    if (index < 0) ae_fail_at("proc_spawn_pty: too many running processes", line, column);
    const int master = posix_openpt(O_RDWR | O_NOCTTY);
    if (master < 0) ae_fail_at("proc_spawn_pty: cannot open a pty", line, column);
    if (grantpt(master) != 0 || unlockpt(master) != 0) {
        close(master);
        ae_fail_at("proc_spawn_pty: cannot grant the pty", line, column);
    }
    const char *slave_name = ptsname(master);
    if (!slave_name) {
        close(master);
        ae_fail_at("proc_spawn_pty: no slave name", line, column);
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
        ae_fail_at("proc_spawn_pty: cannot create the startup pipe", line, column);
    }
    const pid_t pid = fork();
    if (pid < 0) {
        close(sync_pipe[0]);
        close(sync_pipe[1]);
        close(master);
        ae_fail_at("proc_spawn_pty: fork failed", line, column);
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
        while (write(sync_pipe[1], &ready, 1) < 0 && errno == EINTR) {}
        close(sync_pipe[1]);
        execl("/bin/sh", "sh", "-c", command.ptr, (char *)NULL);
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
    ae_proc_slot *slot = &ae_proc_slots[index];
    memset(slot, 0, sizeof *slot);
    slot->used = 1;
    slot->pid = pid;
    slot->pty = 1;
    slot->stdin_fd = -1;
    slot->status = -1;
    slot->out.fd = master;
    slot->err.fd = -1;
    slot->err.eof = 1;
    if (mtx_init(&slot->out.lock, mtx_plain) != thrd_success || cnd_init(&slot->out.cond) != thrd_success
        || mtx_init(&slot->err.lock, mtx_plain) != thrd_success || cnd_init(&slot->err.cond) != thrd_success) {
        close(master);
        (void)kill(-pid, SIGKILL);
        memset(slot, 0, sizeof *slot);
        ae_fail_at("proc_spawn_pty: cannot initialize the reader locks", line, column);
    }
    slot->out_thread_valid = thrd_create(&slot->out_thread, ae_proc_reader, &slot->out) == thrd_success;
    if (!slot->out_thread_valid) {
        close(slot->out.fd);
        slot->out.fd = -1;
        slot->out.eof = 1;
    }
    return (int64_t)(index + 1);
#else
    return ae_proc_win_spawn(command, 1, line, column);
#endif
}

static inline int64_t ae_proc_pty_resize(int64_t handle, int64_t rows, int64_t cols, size_t line, size_t column) {
#ifndef _WIN32
    const int index = ae_proc_slot_of(handle);
    if (index < 0) ae_fail_at("proc_pty_resize on a closed handle", line, column);
    ae_proc_slot *slot = &ae_proc_slots[index];
    if (!slot->pty) ae_fail_at("proc_pty_resize on a pipe session", line, column);
    if (rows <= 0 || cols <= 0) ae_fail_at("proc_pty_resize expects positive rows and columns", line, column);
    struct winsize size;
    size.ws_row = (unsigned short)rows;
    size.ws_col = (unsigned short)cols;
    size.ws_xpixel = 0;
    size.ws_ypixel = 0;
    return ioctl(slot->out.fd, TIOCSWINSZ, &size) == 0 ? 1 : 0;
#else
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0) ae_fail_at("proc_pty_resize on a closed handle", line, column);
    ae_proc_win_slot *slot = &ae_proc_win_slots[index];
    if (!slot->pty || !slot->pseudo_console) ae_fail_at("proc_pty_resize on a pipe session", line, column);
    if (rows <= 0 || cols <= 0) ae_fail_at("proc_pty_resize expects positive rows and columns", line, column);
    ae_proc_win_coord size;
    size.x = (short)cols;
    size.y = (short)rows;
    return ResizePseudoConsole(slot->pseudo_console, size) == 0 ? 1 : 0;
#endif
}

static inline ae_str ae_proc_read(int64_t handle, int64_t which, int64_t limit, size_t line, size_t column) {
#ifndef _WIN32
    const int index = ae_proc_slot_of(handle);
    if (index < 0) ae_fail_at("proc_read on a closed handle", line, column);
    if (limit < 0) limit = 0;
    if (limit == 0) return ae_str_from_parts("", 0, false);
    ae_proc_stream *stream = which == 2 ? &ae_proc_slots[index].err : &ae_proc_slots[index].out;
    mtx_lock(&stream->lock);
    while (stream->pos == stream->len && !stream->eof) {
        cnd_wait(&stream->cond, &stream->lock);
    }
    size_t take = stream->len - stream->pos;
    if (take > (size_t)limit) take = (size_t)limit;
    char *out = (char *)ae_alloc_try(take + 1u);
    if (!out) {
        mtx_unlock(&stream->lock);
        ae_trap("out of memory");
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
    return ae_str_from_parts(out, (int64_t)take, true);
#else
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0) ae_fail_at("proc_read on a closed handle", line, column);
    if (limit < 0) limit = 0;
    if (limit == 0) return ae_str_from_parts("", 0, false);
    ae_proc_win_stream *stream = which == 2 ? &ae_proc_win_slots[index].err : &ae_proc_win_slots[index].out;
    AE_PROC_WIN_LOCK(stream);
    while (stream->pos == stream->len && !stream->eof) {
        (void)AE_PROC_WIN_WAIT(stream, 0xFFFFFFFFu);
    }
    size_t take = stream->len - stream->pos;
    if (take > (size_t)limit) take = (size_t)limit;
    char *out = (char *)ae_alloc_try(take + 1u);
    if (!out) {
        AE_PROC_WIN_UNLOCK(stream);
        ae_trap("out of memory");
    }
    if (take > 0) memcpy(out, stream->data + stream->pos, take);
    out[take] = 0;
    stream->pos += take;
    if (stream->pos == stream->len) {
        stream->len = 0;
        stream->pos = 0;
    }
    AE_PROC_WIN_WAKE_ALL(stream);
    AE_PROC_WIN_UNLOCK(stream);
    return ae_str_from_parts(out, (int64_t)take, true);
#endif
}

static int64_t ae_proc_wait_read_ffi(int64_t handle, int64_t which, int64_t timeout_ms) {
#ifndef _WIN32
    const int index = ae_proc_slot_of(handle);
    if (index < 0 || (which != 1 && which != 2)) return -1;
    ae_proc_stream *stream = which == 2 ? &ae_proc_slots[index].err : &ae_proc_slots[index].out;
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
#else
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0 || (which != 1 && which != 2)) return -1;
    ae_proc_win_stream *stream = which == 2 ? &ae_proc_win_slots[index].err : &ae_proc_win_slots[index].out;
    extern unsigned long long GetTickCount64(void);
    const unsigned long long started = GetTickCount64();
    AE_PROC_WIN_LOCK(stream);
    while (stream->pos == stream->len && !stream->eof) {
        unsigned long wait_ms = 0xFFFFFFFFu;
        if (timeout_ms == 0) {
            AE_PROC_WIN_UNLOCK(stream);
            return 0;
        }
        if (timeout_ms > 0) {
            const unsigned long long elapsed = GetTickCount64() - started;
            if (elapsed >= (unsigned long long)timeout_ms) {
                AE_PROC_WIN_UNLOCK(stream);
                return 0;
            }
            wait_ms = (unsigned long)((unsigned long long)timeout_ms - elapsed);
        }
        if (!AE_PROC_WIN_WAIT(stream, wait_ms)) {
            AE_PROC_WIN_UNLOCK(stream);
            return 0;
        }
    }
    AE_PROC_WIN_UNLOCK(stream);
    return 1;
#endif
}

static inline int64_t ae_proc_write(int64_t handle, ae_str data, size_t line, size_t column) {
#ifndef _WIN32
    const int index = ae_proc_slot_of(handle);
    if (index < 0) ae_fail_at("proc_write on a closed handle", line, column);
    ae_proc_slot *slot = &ae_proc_slots[index];
    const int target = slot->pty ? slot->out.fd : slot->stdin_fd;
    if (target < 0) ae_fail_at("proc_write: the child's stdin is closed", line, column);
    size_t written = 0;
    while (written < (size_t)data.len) {
        const ssize_t step = write(target, data.ptr + written, (size_t)data.len - written);
        if (step <= 0) ae_fail_at("proc_write: the child's stdin is closed", line, column);
        written += (size_t)step;
    }
    return (int64_t)written;
#else
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0) ae_fail_at("proc_write on a closed handle", line, column);
    ae_proc_win_slot *slot = &ae_proc_win_slots[index];
    if (!slot->stdin_fd) ae_fail_at("proc_write: the child's stdin is closed", line, column);
    size_t written = 0;
    while (written < (size_t)data.len) {
        const size_t remaining = (size_t)data.len - written;
        const unsigned long request = remaining > 0x40000000u ? 0x40000000u : (unsigned long)remaining;
        unsigned long step = 0;
        if (!WriteFile(slot->stdin_fd, data.ptr + written, request, &step, NULL) || step == 0) {
            ae_fail_at("proc_write: the child's stdin is closed", line, column);
        }
        written += (size_t)step;
    }
    return (int64_t)written;
#endif
}

static inline int64_t ae_proc_wait(int64_t handle, size_t line, size_t column) {
#ifndef _WIN32
    const int index = ae_proc_slot_of(handle);
    if (index < 0) ae_fail_at("proc_wait on a closed handle", line, column);
    ae_proc_slot *slot = &ae_proc_slots[index];
    if (!slot->waited) {
        int status = 0;
        while (waitpid(slot->pid, &status, 0) < 0) {
            if (errno != EINTR) ae_fail_at("proc_wait: waitpid failed", line, column);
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
#else
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0) ae_fail_at("proc_wait on a closed handle", line, column);
    ae_proc_win_slot *slot = &ae_proc_win_slots[index];
    if (!slot->waited) {
        if (WaitForSingleObject(slot->process, 0xFFFFFFFFu) != 0) ae_fail_at("proc_wait: waiting failed", line, column);
        unsigned long status = 0;
        if (!GetExitCodeProcess(slot->process, &status)) ae_fail_at("proc_wait: exit status failed", line, column);
        slot->waited = 1;
        slot->status = (int)status;
    }
    if (slot->job) (void)TerminateJobObject(slot->job, 1);
    if (slot->stdin_fd) {
        CloseHandle(slot->stdin_fd);
        slot->stdin_fd = NULL;
    }
    return slot->status;
#endif
}

static inline int64_t ae_proc_kill(int64_t handle, size_t line, size_t column) {
#ifndef _WIN32
    (void)line;
    (void)column;
    const int index = ae_proc_slot_of(handle);
    if (index < 0) return 0;
    ae_proc_slot *slot = &ae_proc_slots[index];
    if (!slot->waited) {
        (void)kill(-slot->pid, SIGKILL);
        int status = 0;
        while (waitpid(slot->pid, &status, 0) < 0) {
            if (errno != EINTR) break;
        }
        slot->waited = 1;
        slot->status = WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
    }
    (void)kill(-slot->pid, SIGKILL);
    if (slot->stdin_fd >= 0) {
        close(slot->stdin_fd);
        slot->stdin_fd = -1;
    }
    return slot->status;
#else
    (void)line;
    (void)column;
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0) return 0;
    ae_proc_win_slot *slot = &ae_proc_win_slots[index];
    if (!slot->waited) {
        if (slot->job) (void)TerminateJobObject(slot->job, 1);
        else (void)TerminateProcess(slot->process, 1);
        (void)WaitForSingleObject(slot->process, 0xFFFFFFFFu);
        unsigned long status = 0;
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
#endif
}

static inline int64_t ae_proc_close(int64_t handle, size_t line, size_t column) {
#ifndef _WIN32
    (void)line;
    (void)column;
    const int index = ae_proc_slot_of(handle);
    if (index < 0) return 0;
    ae_proc_slot *slot = &ae_proc_slots[index];
    if (!slot->waited) {
        (void)kill(-slot->pid, SIGKILL);
        int status = 0;
        while (waitpid(slot->pid, &status, 0) < 0) {
            if (errno != EINTR) break;
        }
    }
    (void)kill(-slot->pid, SIGKILL);
    ae_proc_release_slot(slot);
    return 0;
#else
    (void)line;
    (void)column;
    const int index = ae_proc_win_slot_of(handle);
    if (index < 0) return 0;
    ae_proc_win_slot *slot = &ae_proc_win_slots[index];
    if (!slot->waited) {
        if (slot->job) (void)TerminateJobObject(slot->job, 1);
        else (void)TerminateProcess(slot->process, 1);
        (void)WaitForSingleObject(slot->process, 0xFFFFFFFFu);
        unsigned long status = 0;
        (void)GetExitCodeProcess(slot->process, &status);
        slot->status = (int)status;
        slot->waited = 1;
    } else if (slot->job) {
        (void)TerminateJobObject(slot->job, 1);
    }
    ae_proc_win_release(slot);
    return 0;
#endif
}

// Advisory whole-file locks. Each lock opens its own descriptor (or handle),
// so two locks conflict even inside one process. A handle is a slot number
// plus one; zero means the lock was unavailable (a non-blocking conflict) or
// the file could not be opened.
#ifndef _WIN32
#include <unistd.h>
#include <fcntl.h>
#include <sys/file.h>
#else
// The pure runtime does not include <windows.h>: the handful of Win32 entry
// points it uses are declared here, with the OVERLAPPED layout LockFileEx
// takes on the 64-bit targets this compiler emits.
typedef struct ae_lock_overlapped {
    void *internal;
    void *internal_high;
    unsigned long offset;
    unsigned long offset_high;
    void *event;
} ae_lock_overlapped;
extern void *CreateFileW(const wchar_t *path, unsigned long access, unsigned long share, void *security, unsigned long disposition, unsigned long flags, void *template_file);
extern int LockFileEx(void *handle, unsigned long flags, unsigned long reserved, unsigned long low, unsigned long high, ae_lock_overlapped *overlapped);
extern int UnlockFileEx(void *handle, unsigned long reserved, unsigned long low, unsigned long high, ae_lock_overlapped *overlapped);
extern int CloseHandle(void *handle);
#endif

typedef struct ae_lock_slot {
    int used;
    uint64_t generation;
    int64_t fd;
} ae_lock_slot;

#define AE_LOCK_MAX_SLOTS 32
#if defined(__GNUC__) || defined(__clang__)
#define AE_LOCK_UNUSED __attribute__((unused))
#else
#define AE_LOCK_UNUSED
#endif
static ae_lock_slot ae_lock_slots[AE_LOCK_MAX_SLOTS] AE_LOCK_UNUSED;
static atomic_flag ae_lock_table_flag AE_LOCK_UNUSED = ATOMIC_FLAG_INIT;

static inline void ae_lock_table_acquire(void) {
    while (atomic_flag_test_and_set_explicit(&ae_lock_table_flag, memory_order_acquire)) {}
}

static inline void ae_lock_table_release(void) {
    atomic_flag_clear_explicit(&ae_lock_table_flag, memory_order_release);
}

static inline int ae_lock_reserve(uint64_t *generation) {
    ae_lock_table_acquire();
    int found = -1;
    for (int i = 0; i < AE_LOCK_MAX_SLOTS; i++) {
        if (ae_lock_slots[i].used == 0) {
            found = i;
            ae_lock_slots[i].used = 2;
            ae_lock_slots[i].generation += 1u;
            ae_lock_slots[i].fd = 0;
            *generation = ae_lock_slots[i].generation;
            break;
        }
    }
    ae_lock_table_release();
    return found;
}

static inline void ae_lock_abort_reservation(int index) {
    ae_lock_table_acquire();
    ae_lock_slots[index].used = 0;
    ae_lock_slots[index].fd = 0;
    ae_lock_table_release();
}

static inline int64_t ae_lock_commit(int index, uint64_t generation, int64_t fd) {
    ae_lock_table_acquire();
    ae_lock_slots[index].used = 1;
    ae_lock_slots[index].fd = fd;
    ae_lock_table_release();
    return (int64_t)((generation << 16) | (uint64_t)(index + 1));
}

static inline int64_t ae_lock_file(ae_str path, int64_t exclusive, int64_t wait, size_t line, size_t column) {
    (void)line;
    (void)column;
    uint64_t generation = 0;
    const int index = ae_lock_reserve(&generation);
    if (index < 0) return -3;
#ifndef _WIN32
    char *narrow = (char *)ae_alloc_try((size_t)path.len + 1u);
    if (!narrow) {
        ae_lock_abort_reservation(index);
        return -1;
    }
    memcpy(narrow, path.ptr, (size_t)path.len);
    narrow[path.len] = 0;
    const int fd = exclusive != 0
        ? open(narrow, O_RDWR | O_CREAT, 0666)
        : open(narrow, O_RDONLY);
    free(narrow);
    if (fd < 0) {
        ae_lock_abort_reservation(index);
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
        ae_lock_abort_reservation(index);
        return wait == 0 && (failure == EWOULDBLOCK || failure == EAGAIN) ? -2 : -1;
    }
    return ae_lock_commit(index, generation, fd);
#else
    extern unsigned long GetLastError(void);
    wchar_t *wide = ae_path_wide(path);
    if (!wide) {
        ae_lock_abort_reservation(index);
        return -1;
    }
    const unsigned long access = exclusive != 0 ? 0xC0000000ul : 0x80000000ul;
    const unsigned long disposition = exclusive != 0 ? 4ul : 3ul;
    void *handle = CreateFileW(wide, access, 0x3ul, NULL, disposition, 0ul, NULL);
    free(wide);
    if (handle == (void *)-1) {
        ae_lock_abort_reservation(index);
        return -1;
    }
    ae_lock_overlapped overlapped;
    memset(&overlapped, 0, sizeof overlapped);
    unsigned long flags = 0;
    if (exclusive != 0) flags |= 0x2ul; // LOCKFILE_EXCLUSIVE_LOCK
    if (wait == 0) flags |= 0x1ul;      // LOCKFILE_FAIL_IMMEDIATELY
    if (!LockFileEx(handle, flags, 0, 0xFFFFFFFFul, 0xFFFFFFFFul, &overlapped)) {
        const unsigned long failure = GetLastError();
        CloseHandle(handle);
        ae_lock_abort_reservation(index);
        return wait == 0 && failure == 33ul ? -2 : -1;
    }
    return ae_lock_commit(index, generation, (int64_t)(intptr_t)handle);
#endif
}

static inline int64_t ae_unlock_file(int64_t handle, size_t line, size_t column) {
    (void)line;
    (void)column;
    if (handle <= 0) return 0;
    const uint64_t raw = (uint64_t)handle;
    const int index = (int)(raw & 0xFFFFu) - 1;
    if (index < 0 || index >= AE_LOCK_MAX_SLOTS) return 0;
    const uint64_t generation = raw >> 16;
    ae_lock_table_acquire();
    ae_lock_slot *slot = &ae_lock_slots[index];
    if (slot->used != 1 || slot->generation != generation) {
        ae_lock_table_release();
        return 0;
    }
    slot->used = 2;
    const int64_t fd = slot->fd;
    slot->fd = 0;
    ae_lock_table_release();
#ifndef _WIN32
    (void)flock((int)fd, LOCK_UN);
    close((int)fd);
#else
    void *handle_ptr = (void *)(intptr_t)fd;
    ae_lock_overlapped overlapped;
    memset(&overlapped, 0, sizeof overlapped);
    (void)UnlockFileEx(handle_ptr, 0, 0xFFFFFFFFul, 0xFFFFFFFFul, &overlapped);
    CloseHandle(handle_ptr);
#endif
    ae_lock_table_acquire();
    slot->used = 0;
    slot->fd = 0;
    ae_lock_table_release();
    return 1;
}

static inline int64_t ae_net_udp_bind(int64_t port, size_t line, size_t column) {
    if (port < 0 || port > 65535) ae_fail_at("udp_bind expects a port in 0..65535", line, column);
    const ae_net_tcp_socket fd = ae_net_tcp_os_socket_kind(2, line, column);
    if (fd == AE_NET_TCP_BAD) ae_net_tcp_fail("udp_bind", ae_net_tcp_last_error(), line, column);
    if (ae_net_tcp_os_reuse(fd) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("udp_bind", ae_net_tcp_last_error(), line, column); }
    if (ae_net_tcp_os_bind(fd, 0x7f000001u, (uint16_t)port) != 0) { (void)ae_net_tcp_os_close(fd); ae_net_tcp_fail("udp_bind bind", ae_net_tcp_last_error(), line, column); }
    return (int64_t)fd;
}
static inline int64_t ae_net_udp_port(int64_t handle, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("udp_port on a closed handle", line, column);
    const uint16_t port = ae_net_tcp_os_port((ae_net_tcp_socket)(intptr_t)handle);
    if (port == 0) ae_net_tcp_fail("udp_port", ae_net_tcp_last_error(), line, column);
    return (int64_t)port;
}
static inline int64_t ae_net_udp_send_to(int64_t handle, ae_str host, int64_t port, ae_str data, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("udp_send_to on a closed handle", line, column);
    if (port < 1 || port > 65535) ae_fail_at("udp_send_to expects a port in 1..65535", line, column);
    if (data.len < 0 || data.len > 65507) ae_fail_at("udp_send_to payload limit is 65507 bytes", line, column);
    const uint32_t addr = ae_net_tcp_resolve_host(host, line, column);
    const int64_t sent = ae_net_tcp_os_sendto((ae_net_tcp_socket)(intptr_t)handle, addr, (uint16_t)port, data.ptr, data.len);
    if (sent < 0) ae_net_tcp_fail("udp_send_to", ae_net_tcp_last_error(), line, column);
    return sent;
}
static inline ae_read_result ae_net_udp_recv_timeout(int64_t handle, int64_t limit, int64_t ms, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("udp_recv_timeout on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail_at("udp_recv_timeout expects a limit in 1..1048576", line, column);
    if (ms < 1 || ms > 3600000) ae_fail_at("udp_recv_timeout expects a deadline in 1..3600000 ms", line, column);
    const ae_net_tcp_socket fd = (ae_net_tcp_socket)(intptr_t)handle;
    ae_net_tcp_os_timeout(fd, ms);
    char *buffer = (char *)malloc((size_t)limit + 1);
    if (!buffer) ae_trap("out of memory");
    const int64_t got = ae_net_tcp_os_recvfrom(fd, buffer, limit);
    const long code = got < 0 ? ae_net_tcp_last_error() : 0;
    ae_net_tcp_os_timeout(fd, 0);
    ae_read_result out;
    out.status = 1;
    out.text = ae_str_from_parts("", 0, false);
    out.error = ae_str_from_parts("", 0, false);
    if (got < 0) {
        free(buffer);
        if (ae_net_tcp_os_timed_out(code)) {
            out.error = ae_str_from_parts("timed out", 9, false);
            return out;
        }
        ae_net_tcp_fail("udp_recv_timeout", code, line, column);
    }
    buffer[got] = 0;
    out.status = 0;
    out.text = ae_str_from_parts(buffer, got, true);
    return out;
}
static inline ae_str ae_net_udp_recv_from(int64_t handle, int64_t limit, size_t line, size_t column) {
    if (handle == 0) ae_fail_at("udp_recv_from on a closed handle", line, column);
    if (limit < 1 || limit > 1048576) ae_fail_at("udp_recv_from expects a limit in 1..1048576", line, column);
    char *buffer = (char *)malloc((size_t)limit + 1);
    if (!buffer) ae_trap("out of memory");
    const int64_t got = ae_net_tcp_os_recvfrom((ae_net_tcp_socket)(intptr_t)handle, buffer, limit);
    if (got < 0) { free(buffer); ae_net_tcp_fail("udp_recv_from", ae_net_tcp_last_error(), line, column); }
    buffer[got] = 0;
    return ae_str_from_parts(buffer, got, true);
}
// Wrapping/saturating/checked integer helpers (the `wrapping_*`,
// `saturating_*` and `checked_*` methods). GCC and Clang both provide the
// overflow builtins, so the helper family is one macro set instantiated per
// width below; matching the checked semantics of the main runtime.
#define AE_WRAP_BIN_S(T, U, OP, a, b) do { U u = (U)((U)(a) OP (U)(b)); T r; memcpy(&r, &u, sizeof(r)); return r; } while (0)
#define AE_WRAP_NEG_S(T, U, a) do { U u = (U)(0 - (U)(a)); T r; memcpy(&r, &u, sizeof(r)); return r; } while (0)
#define AE_SAT_ADD_S(T, MIN, MAX, a, b) do { T r; if (__builtin_add_overflow((a), (b), &r)) return (b) > 0 ? (MAX) : (MIN); return r; } while (0)
#define AE_SAT_SUB_S(T, MIN, MAX, a, b) do { T r; if (__builtin_sub_overflow((a), (b), &r)) return (b) < 0 ? (MAX) : (MIN); return r; } while (0)
#define AE_SAT_MUL_S(T, MIN, MAX, a, b) do { T r; if (__builtin_mul_overflow((a), (b), &r)) return (((a) > 0) == ((b) > 0)) ? (MAX) : (MIN); return r; } while (0)
#define AE_SAT_ADD_U(T, MAX, a, b) do { T r; if (__builtin_add_overflow((a), (b), &r)) return (MAX); return r; } while (0)
#define AE_SAT_SUB_U(T, MAX, a, b) do { T r; if (__builtin_sub_overflow((a), (b), &r)) return 0; return r; } while (0)
#define AE_SAT_MUL_U(T, MAX, a, b) do { T r; if (__builtin_mul_overflow((a), (b), &r)) return (MAX); return r; } while (0)
#define AE_OPT_ADD_S(T, MIN, MAX, a, b, out) return !__builtin_add_overflow((a), (b), (out))
#define AE_OPT_SUB_S(T, MIN, MAX, a, b, out) return !__builtin_sub_overflow((a), (b), (out))
#define AE_OPT_MUL_S(T, MIN, MAX, a, b, out) return !__builtin_mul_overflow((a), (b), (out))
#define AE_OPT_ADD_U(T, MAX, a, b, out) return !__builtin_add_overflow((a), (b), (out))
#define AE_OPT_SUB_U(T, MAX, a, b, out) return !__builtin_sub_overflow((a), (b), (out))
#define AE_OPT_MUL_U(T, MAX, a, b, out) return !__builtin_mul_overflow((a), (b), (out))
#define AE_OPT_DIV_S(T, MIN, a, b, out) do { if ((b) == 0 || ((a) == (MIN) && (b) == -1)) return false; *(out) = (T)((a) / (b)); return true; } while (0)
#define AE_OPT_MOD_S(T, MIN, a, b, out) do { if ((b) == 0 || ((a) == (MIN) && (b) == -1)) return false; *(out) = (T)((a) % (b)); return true; } while (0)
#define AE_OPT_NEG_S(T, MIN, a, out) do { if ((a) == (MIN)) return false; *(out) = (T)(-(a)); return true; } while (0)
#define AE_OPT_DIV_U(T, MAX, a, b, out) do { if ((b) == 0) return false; *(out) = (T)((a) / (b)); return true; } while (0)
#define AE_OPT_MOD_U(T, MAX, a, b, out) do { if ((b) == 0) return false; *(out) = (T)((a) % (b)); return true; } while (0)

// parse_int: status 0 = value, 1 = empty/sign-only, 2 = not a base-10
// integer, 3 = out of i64 range. The emitter turns the status into the
// Result enum's Ok/Err payload.
typedef struct { int64_t status; int64_t value; } ae_parse_i64_result;
static inline ae_parse_i64_result ae_parse_i64(ae_str text) {
    int64_t at = 0;
    bool negative = false;
    if (text.len > 0 && (text.ptr[0] == '-' || text.ptr[0] == '+')) {
        negative = text.ptr[0] == '-';
        at = 1;
    }
    if (at >= text.len) {
        ae_parse_i64_result bad = { 1, 0 };
        return bad;
    }
    uint64_t magnitude = 0;
    const uint64_t limit = negative ? (uint64_t)INT64_MAX + 1u : (uint64_t)INT64_MAX;
    for (; at < text.len; at++) {
        const char c = text.ptr[at];
        if (c < '0' || c > '9') {
            ae_parse_i64_result bad = { 2, 0 };
            return bad;
        }
        const uint64_t digit = (uint64_t)(c - '0');
        if (magnitude > (limit - digit) / 10u) {
            ae_parse_i64_result bad = { 3, 0 };
            return bad;
        }
        magnitude = magnitude * 10u + digit;
    }
    ae_parse_i64_result out = { 0, negative ? (int64_t)(0u - magnitude) : (int64_t)magnitude };
    return out;
}

// parse_f64: correctly-rounded decimal parse (strtod), the f64 companion to
// parse_int. The whole string must be a decimal literal; a partial read or no
// conversion traps at the call site. A short stack buffer holds the
// NUL-terminated copy strtod needs, so no allocator is touched.
static inline double ae_parse_f64(ae_str text, size_t line, size_t column) {
    char buffer[512];
    if (text.len <= 0 || (size_t)text.len >= sizeof buffer) ae_fail_at("invalid float literal", line, column);
    memcpy(buffer, text.ptr, (size_t)text.len);
    buffer[text.len] = '\0';
    char *end = NULL;
    const double value = strtod(buffer, &end);
    if (end == buffer || *end != '\0') ae_fail_at("invalid float literal", line, column);
    return value;
}

// to_i64: status 0 = value, 1 = not finite, 2 = outside the i64 range,
// 3 = not an exact integer. The emitter turns the status into IntResult's
// Ok/Err payload.
typedef struct { int64_t status; int64_t value; } ae_f64_to_i64_result;
static inline ae_f64_to_i64_result ae_f64_to_i64_checked(double value) {
    ae_f64_to_i64_result out;
    if (!isfinite(value)) {
        out.status = 1;
        out.value = 0;
        return out;
    }
    if (value < -9223372036854775808.0 || value >= 9223372036854775808.0) {
        out.status = 2;
        out.value = 0;
        return out;
    }
    const int64_t converted = (int64_t)value;
    if ((double)converted != value) {
        out.status = 3;
        out.value = 0;
        return out;
    }
    out.status = 0;
    out.value = converted;
    return out;
}

// Token cursors (the `tokenize`/`for t in cursor` form): the cursor holds a
// view of the base text and an inline copy of the separator, so a temporary
// separator is safe and iterating allocates nothing. Boundaries match
// `split`: a trailing separator yields a final empty token, and empty input
// yields one empty token.
#define AE_TOKENS_SEP_MAX 16
typedef struct {
    ae_str text;
    char sep[AE_TOKENS_SEP_MAX];
    int64_t sep_len;
    int64_t pos;
    bool done;
    ae_str current;
} ae_tokens;
static inline ae_tokens ae_tokens_new_at(ae_str text, ae_str sep, size_t line, size_t column) {
    if (sep.len <= 0) ae_fail_at("empty separator", line, column);
    if (sep.len > AE_TOKENS_SEP_MAX) ae_fail_at("token separator longer than 16 bytes", line, column);
    ae_tokens cursor;
    cursor.text = text;
    memcpy(cursor.sep, sep.ptr, (size_t)sep.len);
    cursor.sep_len = sep.len;
    cursor.pos = 0;
    cursor.done = false;
    cursor.current = ae_str_from_parts("", 0, false);
    return cursor;
}
static inline ae_tokens ae_tokens_new(ae_str text, ae_str sep) {
    return ae_tokens_new_at(text, sep, 0, 0);
}
static inline void ae_tokens_reset(ae_tokens *cursor) {
    cursor->pos = 0;
    cursor->done = false;
    cursor->current = ae_str_from_parts("", 0, false);
}
static inline bool ae_tokens_next(ae_tokens *cursor) {
    if (cursor->done) return false;
    const int64_t start = cursor->pos;
    int64_t at = -1;
    if (cursor->sep_len == 1) {
        const char *hit = (const char *)memchr(cursor->text.ptr + start, cursor->sep[0], (size_t)(cursor->text.len - start));
        if (hit) at = (int64_t)(hit - cursor->text.ptr);
    } else {
        const char first = cursor->sep[0];
        for (int64_t i = start; i + cursor->sep_len <= cursor->text.len; ) {
            const char *hit = (const char *)memchr(
                cursor->text.ptr + i,
                first,
                (size_t)(cursor->text.len - cursor->sep_len - i + 1)
            );
            if (!hit) break;
            i = (int64_t)(hit - cursor->text.ptr);
            if (memcmp(hit, cursor->sep, (size_t)cursor->sep_len) == 0) {
                at = i;
                break;
            }
            i += 1;
        }
    }
    if (at < 0) {
        cursor->current = ae_str_from_parts(cursor->text.ptr + start, cursor->text.len - start, false);
        cursor->pos = cursor->text.len;
        cursor->done = true;
    } else {
        cursor->current = ae_str_from_parts(cursor->text.ptr + start, at - start, false);
        cursor->pos = at + cursor->sep_len;
    }
    return true;
}
static inline ae_str ae_tokens_current(const ae_tokens *cursor) { return cursor->current; }

// Atomic cells (spec/concurrency.md §8): one process-lifetime C11 atomic
// behind a copy-semantics handle. Copying the struct shares the cell;
// nothing frees it; every operation is seq_cst.
typedef struct { _Atomic int64_t *cell; } ae_atomic;
static inline ae_atomic ae_cell_new(int64_t seed) {
    _Atomic int64_t *cell = (_Atomic int64_t *)malloc(sizeof(_Atomic int64_t));
    if (!cell) ae_trap("out of memory");
    atomic_store_explicit(cell, seed, memory_order_seq_cst);
    ae_atomic value = { cell };
    return value;
}
static inline int64_t ae_cell_load(ae_atomic a) {
    return atomic_load_explicit(a.cell, memory_order_seq_cst);
}
static inline void ae_cell_store(ae_atomic a, int64_t value) {
    atomic_store_explicit(a.cell, value, memory_order_seq_cst);
}
static inline int64_t ae_cell_add(ae_atomic a, int64_t value) {
    return atomic_fetch_add_explicit(a.cell, value, memory_order_seq_cst);
}
static inline bool ae_cell_cas(ae_atomic a, int64_t expected, int64_t replacement) {
    int64_t observed = expected;
    return atomic_compare_exchange_strong_explicit(
        a.cell,
        &observed,
        replacement,
        memory_order_seq_cst,
        memory_order_seq_cst
    );
}

// JSON reader (ADR-0238): a path query over a string, with the kind checks
// and distinct "missing", "wrong shape" and "syntax" errors the language
// reports as Result payloads. There is no container type to own or release.
typedef struct { ae_str f0; } ae_json_text;
typedef struct { int64_t f0; } ae_json_number;
typedef struct { bool f0; } ae_json_flag;
typedef struct { int64_t status; union { ae_json_text v0; ae_json_text v1; } u; } ae_json_read_result;
typedef struct { int64_t status; union { ae_json_number v0; ae_json_text v1; } u; } ae_json_int_result;
typedef struct { int64_t status; union { ae_json_flag v0; ae_json_text v1; } u; } ae_json_bool_result;
static inline ae_str ae_json_error(const char *text) { return ae_str_alloc_copy(text, (int64_t)strlen(text)); }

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

static inline void ae_json_ws(const char *t, int64_t n, int64_t *i) {
    while (*i < n) {
        const char c = t[*i];
        if (c != ' ' && c != '\t' && c != '\n' && c != '\r') break;
        *i += 1;
    }
}
static inline int ae_json_hex(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}
static inline int ae_json_utf8(char *out, unsigned cp) {
    if (cp < 0x80u) { out[0] = (char)cp; return 1; }
    if (cp < 0x800u) { out[0] = (char)(0xC0u | (cp >> 6)); out[1] = (char)(0x80u | (cp & 0x3Fu)); return 2; }
    if (cp < 0x10000u) { out[0] = (char)(0xE0u | (cp >> 12)); out[1] = (char)(0x80u | ((cp >> 6) & 0x3Fu)); out[2] = (char)(0x80u | (cp & 0x3Fu)); return 3; }
    out[0] = (char)(0xF0u | (cp >> 18)); out[1] = (char)(0x80u | ((cp >> 12) & 0x3Fu)); out[2] = (char)(0x80u | ((cp >> 6) & 0x3Fu)); out[3] = (char)(0x80u | (cp & 0x3Fu)); return 4;
}
static inline int ae_json_skip_string(const char *t, int64_t n, int64_t *i) {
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
static inline int ae_json_skip_value(const char *t, int64_t n, int64_t *i, int depth) {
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
static inline int ae_json_decode(const char *t, int64_t n, int64_t *i, ae_str *out, size_t line, size_t column) {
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
    char *buffer = (char *)ae_std_alloc((int64_t)((size_t)raw + 1), (int64_t)line, (int64_t)column);
    int64_t s = *i + 1;
    int64_t k = 0;
    while (s < j) {
        const unsigned char c = (unsigned char)t[s];
        if (c != '\\') { buffer[k] = (char)c; k += 1; s += 1; continue; }
        s += 1;
        if (s >= j) { free(buffer); return 0; }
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
                if (s + 4 > j) { free(buffer); return 0; }
                for (int d = 0; d < 4; d++) {
                    const int v = ae_json_hex(t[s + d]);
                    if (v < 0) { free(buffer); return 0; }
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
                if (cp == 0) { free(buffer); return 0; }
                k += ae_json_utf8(buffer + k, cp);
                break;
            }
            default: free(buffer); return 0;
        }
    }
    buffer[k] = 0;
    out->ptr = buffer;
    out->len = k;
    out->owned = true;
    *i = j + 1;
    return 1;
}
static inline int ae_json_kind(const char *t, int64_t n, int64_t start) {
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
static inline int ae_json_member(const char *t, int64_t n, int64_t *pos, const char *key, int64_t key_len, int64_t *vs, int64_t *ve, int *found, size_t line, size_t column) {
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
            ae_str name;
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
static inline int ae_json_element(const char *t, int64_t n, int64_t *pos, int64_t index, int64_t *vs, int64_t *ve, int *found) {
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
static inline int ae_json_path_check(const char *path, int64_t plen, char *why, size_t why_cap) {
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
static inline int ae_json_locate(const char *t, int64_t n, const char *path, int64_t plen, int64_t *vs, int64_t *ve, int *kind, char *why, size_t why_cap, size_t line, size_t column) {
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
static inline int ae_json_count(const char *t, int64_t n, int64_t start, int kind) {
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
static inline ae_json_read_result ae_json_get(ae_str doc, ae_str path, size_t line, size_t column) {

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    if (ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) != AE_JSON_OK) {
        ae_json_read_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    ae_str value;
    if (kind == AE_JSON_STRING) {
        int64_t at = vs;
        if (!ae_json_decode(doc.ptr, doc.len, &at, &value, line, column)) {
            ae_json_read_result out = { 1, { .v1 = { ae_json_error("JSON string could not be decoded") } } };
            return out;
        }
    } else {
        value = ae_str_alloc_copy(doc.ptr + vs, ve - vs);
    }
    ae_json_read_result out = { 0, { .v0 = { value } } };
    return out;
}
static inline ae_json_int_result ae_json_int(ae_str doc, ae_str path, size_t line, size_t column) {

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    if (ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) != AE_JSON_OK) {
        ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    if (kind != AE_JSON_NUMBER) {
        snprintf(why, sizeof why, "'%.*s' is %s, not a number", (int)path.len, path.ptr, ae_json_kind_name(kind));
        ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    int64_t i = vs;
    int negative = 0;
    if (i < ve && doc.ptr[i] == '-') { negative = 1; i += 1; }
    if (i >= ve) {
        snprintf(why, sizeof why, "'%.*s' is not an integer", (int)path.len, path.ptr);
        ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    int64_t value = 0;
    for (; i < ve; i++) {
        const char d = doc.ptr[i];
        if (d < '0' || d > '9') {
            // A fraction or exponent is a real number; this reader has no float type.
            snprintf(why, sizeof why, "'%.*s' is not an integer", (int)path.len, path.ptr);
            ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
            return out;
        }
        const int digit = d - '0';
        if (value > (INT64_MAX - digit) / 10) {
            snprintf(why, sizeof why, "'%.*s' does not fit in i64", (int)path.len, path.ptr);
            ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
            return out;
        }
        value = value * 10 + digit;
    }
    ae_json_int_result out = { 0, { .v0 = { negative ? -value : value } } };
    return out;
}
static inline ae_json_bool_result ae_json_bool(ae_str doc, ae_str path, size_t line, size_t column) {

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    if (ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) != AE_JSON_OK) {
        ae_json_bool_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    const int64_t width = ve - vs;
    bool value = false;
    if (kind == AE_JSON_BOOL && width == 4 && memcmp(doc.ptr + vs, "true", 4) == 0) value = true;
    else if (!(kind == AE_JSON_BOOL && width == 5 && memcmp(doc.ptr + vs, "false", 5) == 0)) {
        snprintf(why, sizeof why, "'%.*s' is %s, not a boolean", (int)path.len, path.ptr, ae_json_kind_name(kind));
        ae_json_bool_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    ae_json_bool_result out = { 0, { .v0 = { value } } };
    return out;
}
static inline ae_json_int_result ae_json_len(ae_str doc, ae_str path, size_t line, size_t column) {

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    if (ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) != AE_JSON_OK) {
        ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    if (kind != AE_JSON_ARRAY && kind != AE_JSON_OBJECT) {
        snprintf(why, sizeof why, "'%.*s' is %s; only arrays and objects have a member count", (int)path.len, path.ptr, ae_json_kind_name(kind));
        ae_json_int_result out = { 1, { .v1 = { ae_json_error(why) } } };
        return out;
    }
    const int64_t count = ae_json_count(doc.ptr, doc.len, vs, kind);
    if (count < 0) {
        ae_json_int_result out = { 1, { .v1 = { ae_json_error("JSON syntax error while counting members") } } };
        return out;
    }
    ae_json_int_result out = { 0, { .v0 = { count } } };
    return out;
}
static inline bool ae_json_has(ae_str doc, ae_str path, size_t line, size_t column) {

    int64_t vs = 0;
    int64_t ve = 0;
    int kind = 0;
    char why[192];
    return ae_json_locate(doc.ptr, doc.len, path.ptr, path.len, &vs, &ve, &kind, why, sizeof why, line, column) == AE_JSON_OK;
}


// Child processes (ADR-0238): stdout and stderr share one pipe, so the
// child's own write order survives; a second CLOEXEC pipe tells "could not
// start the program" apart from a child that exits 127. A non-zero exit
// status is a result, not an error.
typedef struct { int64_t status; int64_t code; ae_str output; ae_str error; } ae_command_result;
static inline ae_command_result ae_command_ok_value(ae_str output, int64_t code) {
    ae_command_result out;
    out.status = 0;
    out.code = code;
    out.output = output;
    out.error = ae_str_from_parts("", 0, false);
    return out;
}
static inline ae_command_result ae_command_fail_value(ae_str error) {
    ae_command_result out;
    out.status = 1;
    out.code = 0;
    out.output = ae_str_from_parts("", 0, false);
    out.error = error;
    return out;
}
static inline ae_str ae_command_literal(const char *text) {
    return ae_str_alloc_copy(text, (int64_t)strlen(text));
}
static inline ae_str ae_command_status_error(const char *what, unsigned long code) {
    char buffer[160];
    const int length = snprintf(buffer, sizeof buffer, "%s (status %lu)", what, code);
    if (length < 0) return ae_command_literal(what);
    const int64_t used = length < (int)sizeof buffer ? (int64_t)length : (int64_t)sizeof buffer - 1;
    return ae_str_alloc_copy(buffer, used);
}
#ifndef _WIN32
static inline ae_command_result ae_run_command_value(ae_str program, ae_vec *args, size_t line, size_t column) {
    int fds[2];
    if (pipe(fds) != 0) return ae_command_fail_value(ae_io_error());
    int errors[2];
    if (pipe(errors) != 0) {
        const ae_str failure = ae_io_error();
        close(fds[0]);
        close(fds[1]);
        return ae_command_fail_value(failure);
    }
    (void)fcntl(errors[1], F_SETFD, FD_CLOEXEC);
    const pid_t pid = fork();
    if (pid < 0) {
        const ae_str failure = ae_io_error();
        close(fds[0]);
        close(fds[1]);
        close(errors[0]);
        close(errors[1]);
        return ae_command_fail_value(failure);
    }
    if (pid == 0) {
        if (dup2(fds[1], STDOUT_FILENO) < 0 || dup2(fds[1], STDERR_FILENO) < 0) _exit(127);
        close(fds[0]);
        close(fds[1]);
        close(errors[0]);
        char **argv = (char **)malloc(sizeof(char *) * (size_t)(args->len + 2));
        if (!argv) _exit(127);
        argv[0] = (char *)program.ptr;
        for (int64_t i = 0; i < args->len; i++) {
            argv[i + 1] = (char *)((ae_str *)ae_vec_at(args, i, line, column))->ptr;
        }
        argv[args->len + 1] = NULL;
        execvp(program.ptr, argv);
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
        int ignored = 0;
        close(fds[0]);
        while (waitpid(pid, &ignored, 0) < 0 && errno == EINTR) {}
        return ae_command_fail_value(ae_command_status_error("cannot start the program", (unsigned long)exec_error));
    }
    int64_t capacity = 4096;
    int64_t length = 0;
    char *buffer = (char *)ae_std_alloc(capacity, (int64_t)line, (int64_t)column);
    for (;;) {
        if (length == capacity) {
            char *grown = (char *)ae_std_alloc(capacity * 2, (int64_t)line, (int64_t)column);
            memcpy(grown, buffer, (size_t)length);
            free(buffer);
            buffer = grown;
            capacity = capacity * 2;
        }
        const ssize_t got = read(fds[0], buffer + length, (size_t)(capacity - length));
        if (got < 0) {
            if (errno == EINTR) continue;
            const ae_str failure = ae_io_error();
            free(buffer);
            close(fds[0]);
            return ae_command_fail_value(failure);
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
            const ae_str failure = ae_io_error();
            free(buffer);
            return ae_command_fail_value(failure);
        }
    }
    // A signaled child is reported the way a shell reports it.
    const int64_t code = WIFEXITED(status) ? (int64_t)WEXITSTATUS(status)
                                           : (int64_t)(128 + (WIFSIGNALED(status) ? WTERMSIG(status) : 0));
    return ae_command_ok_value(ae_str_from_parts(buffer, length, true), code);
}
#else
// The Win32 path declares the few kernel32 entry points it needs instead of
// including <windows.h>, whose prototypes would collide with the fiber,
// thread and lock declarations elsewhere in this preamble.
typedef struct {
    unsigned long cb;
    wchar_t *lpReserved;
    wchar_t *lpDesktop;
    wchar_t *lpTitle;
    unsigned long dwX;
    unsigned long dwY;
    unsigned long dwXSize;
    unsigned long dwYSize;
    unsigned long dwXCountChars;
    unsigned long dwYCountChars;
    unsigned long dwFillAttribute;
    unsigned long dwFlags;
    unsigned short wShowWindow;
    unsigned short cbReserved2;
    unsigned char *lpReserved2;
    void *hStdInput;
    void *hStdOutput;
    void *hStdError;
} ae_startup_info;
typedef struct {
    void *hProcess;
    void *hThread;
    unsigned long process_id;
    unsigned long thread_id;
} ae_process_info;
extern int CreatePipe(void **read_pipe, void **write_pipe, void *attributes, unsigned long size);
extern int SetHandleInformation(void *object, unsigned long mask, unsigned long flags);
extern void *GetStdHandle(unsigned long which);
extern int CreateProcessW(wchar_t *application, wchar_t *command, void *process_attributes,
                          void *thread_attributes, int inherit_handles, unsigned long flags,
                          void *environment, wchar_t *directory, void *startup,
                          void *info);
extern int ReadFile(void *file, void *buffer, unsigned long bytes, unsigned long *read, void *overlapped);
extern int GetExitCodeProcess(void *process, unsigned long *code);
extern unsigned long GetLastError(void);
extern unsigned long WaitForSingleObject(void *handle, unsigned long milliseconds);
extern int CloseHandle(void *handle);
static inline ae_command_result ae_run_command_value(ae_str program, ae_vec *args, size_t line, size_t column) {
    // Quotes and trailing backslashes are refused instead of escaped: guessing
    // the quoting rules wrong silently changes what the child runs.
    for (int64_t i = 0; i < args->len; i++) {
        const ae_str arg = *(ae_str *)ae_vec_at(args, i, line, column);
        for (int64_t k = 0; k < arg.len; k++) {
            if (arg.ptr[k] == '"') {
                return ae_command_fail_value(ae_command_literal("command arguments must not contain a double quote"));
            }
        }
        if (arg.len > 0 && arg.ptr[arg.len - 1] == '\\') {
            return ae_command_fail_value(ae_command_literal("command arguments must not end with a backslash"));
        }
    }
    for (int64_t k = 0; k < program.len; k++) {
        if (program.ptr[k] == '"') {
            return ae_command_fail_value(ae_command_literal("the program name must not contain a double quote"));
        }
    }
    int64_t width = program.len + 3;
    for (int64_t i = 0; i < args->len; i++) {
        width += ((ae_str *)ae_vec_at(args, i, line, column))->len + 3;
    }
    char *command = (char *)ae_std_alloc(width, (int64_t)line, (int64_t)column);
    int64_t at = 0;
    command[at++] = '"';
    memcpy(command + at, program.ptr, (size_t)program.len);
    at += program.len;
    command[at++] = '"';
    for (int64_t i = 0; i < args->len; i++) {
        const ae_str arg = *(ae_str *)ae_vec_at(args, i, line, column);
        bool spaced = false;
        for (int64_t k = 0; k < arg.len; k++) {
            if (arg.ptr[k] == ' ' || arg.ptr[k] == '\t') { spaced = true; break; }
        }
        command[at++] = ' ';
        if (spaced) command[at++] = '"';
        memcpy(command + at, arg.ptr, (size_t)arg.len);
        at += arg.len;
        if (spaced) command[at++] = '"';
    }
    command[at] = 0;
    const int needed = MultiByteToWideChar(65001, 0, command, -1, NULL, 0);
    wchar_t *wide = NULL;
    if (needed > 0) {
        wide = (wchar_t *)ae_std_alloc((int64_t)(sizeof(wchar_t) * (size_t)needed), (int64_t)line, (int64_t)column);
        if (MultiByteToWideChar(65001, 0, command, -1, wide, needed) <= 0) {
            free(wide);
            wide = NULL;
        }
    }
    free(command);
    if (!wide) return ae_command_fail_value(ae_command_literal("out of memory"));
    void *read_end = NULL;
    void *write_end = NULL;
    if (!CreatePipe(&read_end, &write_end, NULL, 0)) {
        free(wide);
        return ae_command_fail_value(ae_command_status_error("cannot create a pipe", GetLastError()));
    }
    // CreatePipe with no security attributes makes both ends private; the
    // child needs the write end, so mark that one inheritable.
    (void)SetHandleInformation(write_end, 1u, 1u);
    ae_startup_info startup;
    memset(&startup, 0, sizeof startup);
    startup.cb = (unsigned long)sizeof startup;
    startup.dwFlags = 256u; // STARTF_USESTDHANDLES
    startup.hStdInput = GetStdHandle(0xFFFFFFF6u); // STD_INPUT_HANDLE
    startup.hStdOutput = write_end;
    startup.hStdError = write_end;
    ae_process_info process;
    memset(&process, 0, sizeof process);
    const int started = CreateProcessW(NULL, wide, NULL, NULL, 1, 0x08000000u, NULL, NULL, &startup, &process);
    const unsigned long failure = started ? 0 : GetLastError();
    free(wide);
    CloseHandle(write_end);
    if (!started) {
        CloseHandle(read_end);
        return ae_command_fail_value(ae_command_status_error("cannot start the program", failure));
    }
    CloseHandle(process.hThread);
    int64_t capacity = 4096;
    int64_t length = 0;
    char *buffer = (char *)ae_std_alloc(capacity, (int64_t)line, (int64_t)column);
    for (;;) {
        if (length == capacity) {
            char *grown = (char *)ae_std_alloc(capacity * 2, (int64_t)line, (int64_t)column);
            memcpy(grown, buffer, (size_t)length);
            free(buffer);
            buffer = grown;
            capacity = capacity * 2;
        }
        unsigned long got = 0;
        const int64_t room = capacity - length;
        const unsigned long request = (unsigned long)(room > 0x7FFFFFFF ? 0x7FFFFFFF : room);
        if (!ReadFile(read_end, buffer + length, request, &got, NULL)) {
            const unsigned long code = GetLastError();
            if (code == 109u) break; // ERROR_BROKEN_PIPE: the child closed its end
            const ae_str failure = ae_command_status_error("cannot read the program output", code);
            free(buffer);
            CloseHandle(read_end);
            CloseHandle(process.hProcess);
            return ae_command_fail_value(failure);
        }
        if (got == 0) break;
        length += (int64_t)got;
    }
    CloseHandle(read_end);
    buffer[length] = 0;
    (void)WaitForSingleObject(process.hProcess, 0xFFFFFFFFu);
    unsigned long status = 0;
    (void)GetExitCodeProcess(process.hProcess, &status);
    CloseHandle(process.hProcess);
    return ae_command_ok_value(ae_str_from_parts(buffer, length, true), (int64_t)status);
}
#endif
