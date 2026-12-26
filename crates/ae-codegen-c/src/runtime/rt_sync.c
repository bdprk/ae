// Cooperative task executor (spec/concurrency.md, ADR-0218): tasks are
// stackful coroutines. Win32 uses fibers; POSIX uses C11 threads with a
// turnstile so exactly one task runs at a time until it yields.
#ifndef _WIN32
#include <threads.h>
#endif
// unit: ae_task_entry_fn
typedef void (*ae_task_entry_fn)(void *);
// unit: ae_exec ae_task_node ae_exec_state ae_task_sched_fiber ae_task_in_task ae_task_current
#ifdef _WIN32
extern void *ConvertThreadToFiber(void *param);
extern void *CreateFiber(size_t stack, void (*start)(void *), void *param);
extern void SwitchToFiber(void *fiber);
extern void DeleteFiber(void *fiber);
extern int ConvertFiberToThread(void);
#endif
typedef struct { void *state; } ae_exec;
typedef struct ae_task_node {
    ae_task_entry_fn entry;
    void *ctx;
#ifdef _WIN32
    void *fiber;
#else
    thrd_t thrd;
    mtx_t mu;
    cnd_t cv;
    int started;
    int turn;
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
static _Thread_local ae_task_node *ae_task_current = NULL;
#endif
// unit: -
#ifdef _WIN32
static void ae_task_trampoline(void *param) {
    ae_task_node *node = (ae_task_node *)param;
    node->entry(node->ctx);
    node->done = 1;
    SwitchToFiber(ae_task_sched_fiber);
}
#else
static int ae_task_trampoline_posix(void *param) {
    ae_task_node *node = (ae_task_node *)param;
    ae_task_current = node;
    mtx_lock(&node->mu);
    while (!node->turn) cnd_wait(&node->cv, &node->mu);
    mtx_unlock(&node->mu);
    node->entry(node->ctx);
    mtx_lock(&node->mu);
    node->done = 1;
    node->turn = 0;
    cnd_signal(&node->cv);
    mtx_unlock(&node->mu);
    ae_task_current = NULL;
    return 0;
}
#endif
static inline void ae_task_yield(void) {
#ifdef _WIN32
    if (ae_task_in_task && ae_task_sched_fiber) {
        SwitchToFiber(ae_task_sched_fiber);
    }
#else
    ae_task_node *node = ae_task_current;
    if (!node) return;
    mtx_lock(&node->mu);
    node->turn = 0;
    cnd_signal(&node->cv);
    while (!node->turn) cnd_wait(&node->cv, &node->mu);
    mtx_unlock(&node->mu);
#endif
}
static inline ae_exec ae_exec_new(void) {
    ae_exec_state *s = (ae_exec_state *)calloc(1, sizeof(ae_exec_state));
    if (!s) ae_trap("out of memory");
    ae_exec value = { s };
    return value;
}
static inline void ae_task_spawn(ae_exec ex, ae_task_entry_fn entry, void *ctx) {
    ae_exec_state *s = (ae_exec_state *)ex.state;
    ae_task_node *node = (ae_task_node *)calloc(1, sizeof(ae_task_node));
    if (!node) ae_trap("out of memory");
    node->entry = entry;
    node->ctx = ctx;
#ifndef _WIN32
    mtx_init(&node->mu, mtx_plain);
    cnd_init(&node->cv);
#endif
    if (s->tail) {
        s->tail->next = node;
        s->tail = node;
    } else {
        s->head = s->tail = node;
    }
}
static inline int64_t ae_exec_run(ae_exec ex) {
    ae_exec_state *s = (ae_exec_state *)ex.state;
#ifdef _WIN32
    void *prev_sched = ae_task_sched_fiber;
    int converted = 0;
    if (!ae_task_sched_fiber) {
        void *f = ConvertThreadToFiber(NULL);
        if (f) {
            ae_task_sched_fiber = f;
            converted = 1;
        }
    }
    int64_t completed = 0;
    while (s->head) {
        ae_task_node *node = s->head;
        s->head = node->next;
        if (!s->head) s->tail = NULL;
        node->next = NULL;
        if (!node->fiber) {
            node->fiber = CreateFiber(65536, ae_task_trampoline, node);
            if (!node->fiber) ae_trap("out of memory");
        }
        ae_task_in_task = 1;
        SwitchToFiber(node->fiber);
        ae_task_in_task = 0;
        if (node->done) {
            DeleteFiber(node->fiber);
            free(node->ctx);
            free(node);
            completed += 1;
        } else if (s->tail) {
            s->tail->next = node;
            s->tail = node;
        } else {
            s->head = s->tail = node;
        }
    }
    ae_task_sched_fiber = prev_sched;
    if (converted) ConvertFiberToThread();
    return completed;
#else
    int64_t completed = 0;
    while (s->head) {
        ae_task_node *node = s->head;
        s->head = node->next;
        if (!s->head) s->tail = NULL;
        node->next = NULL;
        if (!node->started) {
            node->started = 1;
            if (thrd_create(&node->thrd, ae_task_trampoline_posix, node) != thrd_success) {
                ae_trap("task thread creation failed");
            }
        }
        mtx_lock(&node->mu);
        node->turn = 1;
        cnd_signal(&node->cv);
        while (node->turn && !node->done) cnd_wait(&node->cv, &node->mu);
        mtx_unlock(&node->mu);
        if (node->done) {
            thrd_join(node->thrd, NULL);
            free(node->ctx);
            mtx_destroy(&node->mu);
            cnd_destroy(&node->cv);
            free(node);
            completed += 1;
        } else if (s->tail) {
            s->tail->next = node;
            s->tail = node;
        } else {
            s->head = s->tail = node;
        }
    }
    return completed;
#endif
}

#ifndef _WIN32
#include <dlfcn.h>
#endif
#define AE_BACKTRACE_FRAMES 64
static int ae_backtrace_requested(void) {
    const char *trace = getenv("AE_BACKTRACE");
    return trace && *trace && *trace != '0';
}

static void ae_backtrace_capture(void **frames, unsigned short *count) {
#ifdef _WIN32
    extern unsigned short __stdcall RtlCaptureStackBackTrace(unsigned long frames_to_skip, unsigned long frames_to_capture, void **frames, unsigned long *hash);
    *count = RtlCaptureStackBackTrace(0, AE_BACKTRACE_FRAMES, frames, NULL);
#else
    const int got = backtrace(frames, AE_BACKTRACE_FRAMES);
    *count = got < 0 ? 0 : (unsigned short)got;
#endif
}

static void ae_backtrace_write(void *const *frames, unsigned short count) {
    if (count == 0) return;
    fprintf(stderr, "ae: backtrace:\n");
#ifdef _WIN32
    for (unsigned short i = 0; i < count; i++) fprintf(stderr, "  %p\n", frames[i]);
#else
    // addr2line turns the runtime frames into function + file:line pairs when
    // the binary was built with debug info; a stripped binary falls back to
    // module+offset so the trace still identifies the failing component.
    for (unsigned short i = 0; i < count; i++) {
        Dl_info info;
        if (dladdr(frames[i], &info) == 0 || info.dli_fname == NULL || info.dli_fbase == NULL) {
            fprintf(stderr, "  %p\n", frames[i]);
            continue;
        }
        const unsigned long offset = (unsigned long)((const char *)frames[i] - (const char *)info.dli_fbase);
        char cmd[4600];
        snprintf(cmd, sizeof cmd, "addr2line -f -C -e '%s' 0x%lx 2>/dev/null", info.dli_fname, offset);
        FILE *proc = popen(cmd, "r");
        if (proc == NULL) {
            fprintf(stderr, "  %s+0x%lx\n", info.dli_fname, offset);
            continue;
        }
        char function[512] = {0};
        char location[1024] = {0};
        if (fgets(function, sizeof function, proc) == NULL || fgets(location, sizeof location, proc) == NULL) {
            pclose(proc);
            fprintf(stderr, "  %s+0x%lx\n", info.dli_fname, offset);
            continue;
        }
        pclose(proc);
        function[strcspn(function, "\r\n")] = 0;
        location[strcspn(location, "\r\n")] = 0;
        if (strcmp(function, "??") == 0 && (strcmp(location, "??:0") == 0 || strcmp(location, "??:?") == 0)) {
            fprintf(stderr, "  %s+0x%lx\n", info.dli_fname, offset);
        } else {
            fprintf(stderr, "  %s (%s+0x%lx)\n", location, function, offset);
        }
    }
#endif
}

// OS threads (spec/concurrency.md §12): spawn runs a void fn(void*) on an
// operating-system thread; the language layer packages the typed return value
// and captured slots into the context, and wait joins before reading them
// out. A child failure is recorded on its handle instead of ending the
// process; the first join that observes it reports and exits, matching an
// immediate abort at the observation point.
// unit: ae_thread_spawn_ctx ae_thread_join ae_thread_handle ae_thread_check_latch ae_thread_hook_installed
#define AE_HAS_THREADS 1
#ifdef _WIN32
extern void ExitThread(unsigned long exit_code);
#else
#include <threads.h>
#endif
typedef struct {
    int failed;
    const char *message;
    size_t line;
    size_t column;
    void *frames[AE_BACKTRACE_FRAMES];
    unsigned short frame_count;
} ae_thread_failure;
static _Thread_local ae_thread_failure *ae_thread_current_failure = NULL;
static ae_thread_failure ae_thread_latched = { 0 };
typedef void (*ae_thread_entry_fn)(void *);
typedef struct { ae_thread_entry_fn fn; void *ctx; ae_thread_failure *failure; } ae_thread_job;
typedef struct { void *native; void *ctx; } ae_thread_slot;
static int ae_thread_hook_installed = 0;
#ifdef _WIN32
typedef struct { void *native; ae_thread_failure failure; } ae_thread_handle;
struct _SECURITY_ATTRIBUTES;
extern void *CreateThread(struct _SECURITY_ATTRIBUTES *attributes, size_t stack, unsigned long (*start)(void *), void *parameter, unsigned long flags, unsigned long *id);
extern unsigned long WaitForSingleObject(void *handle, unsigned long milliseconds);
extern int CloseHandle(void *handle);
static unsigned long ae_thread_body(void *raw) {
    ae_thread_job *job = (ae_thread_job *)raw;
    ae_thread_current_failure = job->failure;
    job->fn(job->ctx);
    ae_thread_current_failure = NULL;
    free(raw);
    return 0;
}
#else
typedef struct { thrd_t native; ae_thread_failure failure; } ae_thread_handle;
static int ae_thread_body(void *raw) {
    ae_thread_job *job = (ae_thread_job *)raw;
    ae_thread_current_failure = job->failure;
    job->fn(job->ctx);
    ae_thread_current_failure = NULL;
    free(raw);
    return 0;
}
#endif
static void ae_thread_report_failure(const ae_thread_failure *failure) {
    fprintf(stderr, "ae:%zu:%zu: %s\n", failure->line, failure->column, failure->message);
    ae_backtrace_write(failure->frames, failure->frame_count);
    fflush(stdout);
    _Exit(1);
}
static void ae_thread_check_latch(void) {
    if (ae_thread_latched.failed) ae_thread_report_failure(&ae_thread_latched);
}
// unit: -
static inline ae_thread_slot *ae_thread_spawn_ctx(ae_thread_entry_fn entry, void *ctx) {
    ae_thread_handle *handle = (ae_thread_handle *)malloc(sizeof(ae_thread_handle));
    if (!handle) return NULL;
    handle->failure.failed = 0;
    handle->failure.message = NULL;
    handle->failure.line = 0;
    handle->failure.column = 0;
    handle->failure.frame_count = 0;
    ae_thread_job *job = (ae_thread_job *)malloc(sizeof(ae_thread_job));
    if (!job) {
        free(handle);
        return NULL;
    }
    job->fn = entry;
    job->ctx = ctx;
    job->failure = &handle->failure;
    if (!ae_thread_hook_installed) {
        atexit(ae_thread_check_latch);
        ae_thread_hook_installed = 1;
    }
#ifdef _WIN32
    handle->native = CreateThread(NULL, 0, ae_thread_body, job, 0, NULL);
    if (!handle->native) {
        free(job);
        free(handle);
        return NULL;
    }
#else
    if (thrd_create(&handle->native, ae_thread_body, job) != thrd_success) {
        free(job);
        free(handle);
        return NULL;
    }
#endif
    ae_thread_slot *slot = (ae_thread_slot *)malloc(sizeof(ae_thread_slot));
    if (!slot) return NULL;
    slot->native = handle;
    slot->ctx = ctx;
    return slot;
}
static inline bool ae_thread_join(void *opaque) {
    ae_thread_handle *handle = (ae_thread_handle *)opaque;
    if (!handle) return false;
#ifdef _WIN32
    if (WaitForSingleObject(handle->native, 0xFFFFFFFFu) != 0) return false;
    CloseHandle(handle->native);
#else
    if (thrd_join(handle->native, NULL) != thrd_success) return false;
#endif
    if (handle->failure.failed) {
        ae_thread_failure failure = handle->failure;
        ae_thread_latched.failed = 0;
        ae_thread_report_failure(&failure);
    }
    free(handle);
    return true;
}
static inline void ae_thread_release(ae_thread_slot **slot) {
    if (slot && *slot) {
        free(*slot);
        *slot = NULL;
    }
}
static inline ae_thread_slot *ae_thread_take(ae_thread_slot **slot) {
    ae_thread_slot *value = *slot;
    *slot = NULL;
    return value;
}
static _Noreturn void ae_fail_at(const char *msg, size_t line, size_t column) {
#ifdef AE_HAS_THREADS
    if (ae_thread_current_failure) {
        ae_thread_current_failure->failed = 1;
        ae_thread_current_failure->message = msg;
        ae_thread_current_failure->line = line;
        ae_thread_current_failure->column = column;
        if (ae_backtrace_requested()) {
            ae_backtrace_capture(ae_thread_current_failure->frames, &ae_thread_current_failure->frame_count);
        }
        ae_thread_latched = *ae_thread_current_failure;
#ifdef _WIN32
        ExitThread(1);
#else
        thrd_exit(1);
#endif
    }
#endif
    fprintf(stderr, "ae:%zu:%zu: %s\n", line, column, msg);
    if (ae_backtrace_requested()) {
        void *frames[64];
        unsigned short count = 0;
        ae_backtrace_capture(frames, &count);
        ae_backtrace_write(frames, count);
    }
    fflush(stdout);
    exit(1);
}

// Shared boxes: copy-semantics handles share one allocation for the process
// lifetime; the registry releases them at exit instead of leaking permanently.
#define AE_SHARED_UNUSED AE_LOCK_UNUSED
typedef struct { void *box; } ae_shared;
static void **ae_shared_registry AE_SHARED_UNUSED = NULL;
static int ae_shared_registry_len AE_SHARED_UNUSED = 0;
static int ae_shared_registry_cap AE_SHARED_UNUSED = 0;
static int ae_shared_cleanup_installed AE_SHARED_UNUSED = 0;
static atomic_flag ae_shared_registry_lock AE_SHARED_UNUSED = ATOMIC_FLAG_INIT;
static void ae_shared_cleanup(void) {
    for (int i = 0; i < ae_shared_registry_len; i++) free(ae_shared_registry[i]);
    free(ae_shared_registry);
    ae_shared_registry = NULL;
    ae_shared_registry_len = 0;
    ae_shared_registry_cap = 0;
}
static void ae_shared_register(void *box) {
    while (atomic_flag_test_and_set_explicit(&ae_shared_registry_lock, memory_order_acquire)) {}
    if (ae_shared_registry_len == ae_shared_registry_cap) {
        const int capacity = ae_shared_registry_cap == 0 ? 64 : ae_shared_registry_cap * 2;
        void **grown = (void **)realloc(ae_shared_registry, (size_t)capacity * sizeof(void *));
        if (!grown) {
            atomic_flag_clear_explicit(&ae_shared_registry_lock, memory_order_release);
            ae_trap("out of memory");
        }
        ae_shared_registry = grown;
        ae_shared_registry_cap = capacity;
    }
    ae_shared_registry[ae_shared_registry_len++] = box;
    if (!ae_shared_cleanup_installed) {
        ae_shared_cleanup_installed = 1;
        atexit(ae_shared_cleanup);
    }
    atomic_flag_clear_explicit(&ae_shared_registry_lock, memory_order_release);
}
static inline ae_shared ae_shared_new(const void *value, size_t size) {
    void *box = malloc(size > 0 ? size : 1);
    if (!box) ae_trap("out of memory");
    if (size > 0) memcpy(box, value, size);
    ae_shared_register(box);
    ae_shared handle = { box };
    return handle;
}

// Mutexes and guards: one process-lifetime OS mutex behind a copy-semantics
// handle; mutex_lock returns an owned guard whose release unlocks it.
static void **ae_mutex_registry AE_LOCK_UNUSED = NULL;
static int ae_mutex_registry_len AE_LOCK_UNUSED = 0;
static int ae_mutex_registry_cap AE_LOCK_UNUSED = 0;
static int ae_mutex_cleanup_installed AE_LOCK_UNUSED = 0;
static atomic_flag ae_mutex_registry_lock AE_LOCK_UNUSED = ATOMIC_FLAG_INIT;
static void ae_mutex_cleanup(void) {
    for (int i = 0; i < ae_mutex_registry_len; i++) {
#ifdef _WIN32
        extern int CloseHandle(void *handle);
        (void)CloseHandle(ae_mutex_registry[i]);
#else
        mtx_destroy((mtx_t *)ae_mutex_registry[i]);
        free(ae_mutex_registry[i]);
#endif
    }
    free(ae_mutex_registry);
    ae_mutex_registry = NULL;
    ae_mutex_registry_len = 0;
    ae_mutex_registry_cap = 0;
}
static void ae_mutex_register(void *lock) {
    while (atomic_flag_test_and_set_explicit(&ae_mutex_registry_lock, memory_order_acquire)) {}
    if (ae_mutex_registry_len == ae_mutex_registry_cap) {
        const int capacity = ae_mutex_registry_cap == 0 ? 32 : ae_mutex_registry_cap * 2;
        void **grown = (void **)realloc(ae_mutex_registry, (size_t)capacity * sizeof(void *));
        if (!grown) {
            atomic_flag_clear_explicit(&ae_mutex_registry_lock, memory_order_release);
            ae_trap("out of memory");
        }
        ae_mutex_registry = grown;
        ae_mutex_registry_cap = capacity;
    }
    ae_mutex_registry[ae_mutex_registry_len++] = lock;
    if (!ae_mutex_cleanup_installed) {
        ae_mutex_cleanup_installed = 1;
        atexit(ae_mutex_cleanup);
    }
    atomic_flag_clear_explicit(&ae_mutex_registry_lock, memory_order_release);
}
// unit: ae_mutex ae_guard ae_mutex_new ae_mutex_lock ae_mutex_unlock
#ifdef _WIN32
struct _SECURITY_ATTRIBUTES;
extern void *CreateMutexA(struct _SECURITY_ATTRIBUTES *attributes, int initial_owner, const char *name);
extern unsigned long WaitForSingleObject(void *handle, unsigned long milliseconds);
extern int ReleaseMutex(void *handle);
extern int CloseHandle(void *handle);
typedef struct { void *lock; } ae_mutex;
typedef struct { void *lock; } ae_guard;
static inline ae_mutex ae_mutex_new(void) {
    void *handle = CreateMutexA(NULL, 0, NULL);
    if (!handle) ae_trap("mutex_new failed");
    ae_mutex_register(handle);
    ae_mutex value = { handle };
    return value;
}
static inline ae_mutex ae_mutex_copy(ae_mutex m) { return m; }
static inline void ae_mutex_release(ae_mutex m) { (void)m; }
static inline ae_guard ae_mutex_lock(ae_mutex m) {
    WaitForSingleObject(m.lock, 0xFFFFFFFFu);
    ae_guard value = { m.lock };
    return value;
}
static inline void ae_mutex_unlock(ae_guard *g) {
    if (g->lock != NULL) {
        ReleaseMutex(g->lock);
        g->lock = NULL;
    }
}
#else
typedef struct { mtx_t *lock; } ae_mutex;
typedef struct { mtx_t *lock; } ae_guard;
static inline ae_mutex ae_mutex_new(void) {
    mtx_t *lock = (mtx_t *)malloc(sizeof(mtx_t));
    if (!lock || mtx_init(lock, mtx_plain) != thrd_success) ae_trap("mutex_new failed");
    ae_mutex_register(lock);
    ae_mutex value = { lock };
    return value;
}
static inline ae_mutex ae_mutex_copy(ae_mutex m) { return m; }
static inline void ae_mutex_release(ae_mutex m) { (void)m; }
static inline ae_guard ae_mutex_lock(ae_mutex m) {
    mtx_lock(m.lock);
    ae_guard value = { m.lock };
    return value;
}
static inline void ae_mutex_unlock(ae_guard *g) {
    if (g->lock != NULL) {
        mtx_unlock(g->lock);
        g->lock = NULL;
    }
}
#endif
// unit: -
static inline ae_guard ae_guard_take(ae_guard *g) {
    ae_guard value = *g;
    g->lock = NULL;
    return value;
}

// Channels (spec/concurrency.md §10): copy-semantics handle to a
// process-lifetime bounded or rendezvous (cap == 0) i64 channel. Blocking
// send/recv, draining after close, and blocked senders woken with false.
// unit: ae_chan ae_chan_state
#ifdef _WIN32
struct _RTL_SRWLOCK;
struct _RTL_CONDITION_VARIABLE;
extern void InitializeSRWLock(struct _RTL_SRWLOCK *lock);
extern void AcquireSRWLockExclusive(struct _RTL_SRWLOCK *lock);
extern void ReleaseSRWLockExclusive(struct _RTL_SRWLOCK *lock);
extern void InitializeConditionVariable(struct _RTL_CONDITION_VARIABLE *cv);
extern int SleepConditionVariableSRW(struct _RTL_CONDITION_VARIABLE *cv, struct _RTL_SRWLOCK *lock, unsigned long ms, unsigned long flags);
extern void WakeConditionVariable(struct _RTL_CONDITION_VARIABLE *cv);
extern void WakeAllConditionVariable(struct _RTL_CONDITION_VARIABLE *cv);
extern void Sleep(unsigned long ms);
#else
#include <pthread.h>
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
#ifdef _WIN32
static void *ae_select_lock_storage AE_LOCK_UNUSED = NULL;
static void *ae_select_cv_storage AE_LOCK_UNUSED = NULL;
#else
static pthread_mutex_t ae_select_lock AE_LOCK_UNUSED = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t ae_select_cv AE_LOCK_UNUSED = PTHREAD_COND_INITIALIZER;
#endif
static _Atomic unsigned long long ae_select_generation AE_LOCK_UNUSED = 0;
static _Atomic int ae_select_initialized AE_LOCK_UNUSED = 0;
static void ae_select_initialize(void) {
    int expected = 0;
    if (!atomic_compare_exchange_strong_explicit(
            &ae_select_initialized, &expected, 1, memory_order_acq_rel, memory_order_acquire)) {
        while (atomic_load_explicit(&ae_select_initialized, memory_order_acquire) != 2) {}
        return;
    }
#ifdef _WIN32
    InitializeSRWLock((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
    InitializeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&ae_select_cv_storage);
#endif
    atomic_store_explicit(&ae_select_initialized, 2, memory_order_release);
}
static void ae_chan_select_wake_all(void) {
    ae_select_initialize();
#ifdef _WIN32
    AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
    atomic_fetch_add_explicit(&ae_select_generation, 1u, memory_order_release);
    WakeAllConditionVariable((struct _RTL_CONDITION_VARIABLE *)&ae_select_cv_storage);
    ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
#else
    pthread_mutex_lock(&ae_select_lock);
    atomic_fetch_add_explicit(&ae_select_generation, 1u, memory_order_release);
    pthread_cond_broadcast(&ae_select_cv);
    pthread_mutex_unlock(&ae_select_lock);
#endif
}
// unit: -
static inline ae_chan ae_chan_new(int64_t cap) {
    if (cap < 0) ae_trap("chan_new capacity must be non-negative");
    ae_chan_state *s = (ae_chan_state *)calloc(1, sizeof(ae_chan_state));
    if (!s) ae_trap("out of memory");
    s->cap = cap;
    if (cap > 0) {
        s->buf = (int64_t *)calloc((size_t)cap, sizeof(int64_t));
        if (!s->buf) ae_trap("out of memory");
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
    ae_chan value = { s };
    return value;
}
#ifdef _WIN32
#define _AE_CHAN_LOCK(s) AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&(s)->lock_storage)
#define _AE_CHAN_UNLOCK(s) ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&(s)->lock_storage)
#define _AE_CHAN_WAIT(cv, s) SleepConditionVariableSRW((struct _RTL_CONDITION_VARIABLE *)&(s)->cv##_storage, (struct _RTL_SRWLOCK *)&(s)->lock_storage, 0xFFFFFFFFu, 0)
#define _AE_CHAN_WAKE(cv, s) WakeConditionVariable((struct _RTL_CONDITION_VARIABLE *)&(s)->cv##_storage)
#define _AE_CHAN_WAKE_ALL(cv, s) WakeAllConditionVariable((struct _RTL_CONDITION_VARIABLE *)&(s)->cv##_storage)
#else
#define _AE_CHAN_LOCK(s) pthread_mutex_lock(&(s)->lock)
#define _AE_CHAN_UNLOCK(s) pthread_mutex_unlock(&(s)->lock)
#define _AE_CHAN_WAIT(cv, s) pthread_cond_wait(&(s)->cv, &(s)->lock)
#define _AE_CHAN_WAKE(cv, s) pthread_cond_signal(&(s)->cv)
#define _AE_CHAN_WAKE_ALL(cv, s) pthread_cond_broadcast(&(s)->cv)
#endif
static inline bool ae_chan_send(ae_chan ch, int64_t value) {
    ae_chan_state *s = ch.state;
    _AE_CHAN_LOCK(s);
    bool ok = false;
    if (s->cap == 0) {
        while (!s->closed && s->has_slot) _AE_CHAN_WAIT(not_full, s);
        if (!s->closed) {
            s->slot = value;
            s->has_slot = 1;
            _AE_CHAN_WAKE(not_empty, s);
            ae_chan_select_wake_all();
            while (!s->closed && s->has_slot) _AE_CHAN_WAIT(not_full, s);
            if (!s->has_slot) {
                ok = true;
            } else {
                s->has_slot = 0;
                ok = false;
            }
        }
    } else {
        while (!s->closed && s->count == s->cap) _AE_CHAN_WAIT(not_full, s);
        if (!s->closed) {
            const int64_t tail = (s->head + s->count) % s->cap;
            s->buf[tail] = value;
            s->count += 1;
            ok = true;
            _AE_CHAN_WAKE(not_empty, s);
            ae_chan_select_wake_all();
        }
    }
    _AE_CHAN_UNLOCK(s);
    return ok;
}
static inline int64_t ae_chan_recv(ae_chan ch) {
    ae_chan_state *s = ch.state;
    _AE_CHAN_LOCK(s);
    int64_t value = 0;
    if (s->cap == 0) {
        while (!s->closed && !s->has_slot) _AE_CHAN_WAIT(not_empty, s);
        if (s->has_slot) {
            value = s->slot;
            s->has_slot = 0;
            _AE_CHAN_WAKE_ALL(not_full, s);
        }
    } else {
        while (!s->closed && s->count == 0) _AE_CHAN_WAIT(not_empty, s);
        if (s->count > 0) {
            value = s->buf[s->head];
            s->head = (s->head + 1) % s->cap;
            s->count -= 1;
            _AE_CHAN_WAKE(not_full, s);
        }
    }
    _AE_CHAN_UNLOCK(s);
    return value;
}
static inline void ae_chan_close(ae_chan ch) {
    ae_chan_state *s = ch.state;
    _AE_CHAN_LOCK(s);
    s->closed = 1;
    _AE_CHAN_WAKE_ALL(not_full, s);
    _AE_CHAN_WAKE_ALL(not_empty, s);
    ae_chan_select_wake_all();
    _AE_CHAN_UNLOCK(s);
}
static inline bool ae_chan_try_send(ae_chan ch, int64_t value) {
    ae_chan_state *s = ch.state;
    _AE_CHAN_LOCK(s);
    bool ok = false;
    if (!s->closed && s->cap > 0 && s->count < s->cap) {
        const int64_t tail = (s->head + s->count) % s->cap;
        s->buf[tail] = value;
        s->count += 1;
        ok = true;
        _AE_CHAN_WAKE(not_empty, s);
        ae_chan_select_wake_all();
    }
    _AE_CHAN_UNLOCK(s);
    return ok;
}
static inline bool ae_chan_is_ready(ae_chan ch) {
    ae_chan_state *s = ch.state;
    _AE_CHAN_LOCK(s);
    const bool ready = s->closed || (s->cap == 0 ? s->has_slot != 0 : s->count > 0);
    _AE_CHAN_UNLOCK(s);
    return ready;
}
static inline bool ae_chan_is_closed(ae_chan ch) {
    ae_chan_state *s = ch.state;
    _AE_CHAN_LOCK(s);
    const bool closed = s->closed != 0;
    _AE_CHAN_UNLOCK(s);
    return closed;
}
static inline int64_t ae_chan_select(ae_chan ch1, ae_chan ch2) {
    ae_select_initialize();
    for (;;) {
#ifdef _WIN32
        AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
        unsigned long long generation = atomic_load_explicit(&ae_select_generation, memory_order_acquire);
        ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
#else
        pthread_mutex_lock(&ae_select_lock);
        unsigned long long generation = atomic_load_explicit(&ae_select_generation, memory_order_acquire);
        pthread_mutex_unlock(&ae_select_lock);
#endif
        if (ae_chan_is_closed(ch1)) return 0;
        if (ae_chan_is_closed(ch2)) return 1;
        if (ae_chan_is_ready(ch1)) return 0;
        if (ae_chan_is_ready(ch2)) return 1;
#ifdef _WIN32
        AcquireSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
        while (atomic_load_explicit(&ae_select_generation, memory_order_acquire) == generation) {
            (void)SleepConditionVariableSRW(
                (struct _RTL_CONDITION_VARIABLE *)&ae_select_cv_storage,
                (struct _RTL_SRWLOCK *)&ae_select_lock_storage,
                0xFFFFFFFFu, 0);
        }
        ReleaseSRWLockExclusive((struct _RTL_SRWLOCK *)&ae_select_lock_storage);
#else
        pthread_mutex_lock(&ae_select_lock);
        while (atomic_load_explicit(&ae_select_generation, memory_order_acquire) == generation) {
            pthread_cond_wait(&ae_select_cv, &ae_select_lock);
        }
        pthread_mutex_unlock(&ae_select_lock);
#endif
    }
}

// Task scopes: an executor whose release drains every spawned child, so an
// early return still joins the work it started.
typedef struct { void *state; } ae_task_scope;
static inline ae_task_scope ae_scope_new(void) {
    ae_exec ex = ae_exec_new();
    ae_task_scope scope = { ex.state };
    return scope;
}
static inline void ae_scope_spawn(ae_task_scope sc, ae_task_entry_fn entry, void *ctx) {
    ae_exec ex = { sc.state };
    ae_task_spawn(ex, entry, ctx);
}
static inline void ae_scope_release(ae_task_scope *sc) {
    if (sc->state) {
        ae_exec ex = { sc->state };
        (void)ae_exec_run(ex);
        sc->state = NULL;
    }
}
static inline ae_task_scope ae_task_scope_take(ae_task_scope *sc) {
    ae_task_scope value = *sc;
    sc->state = NULL;
    return value;
}

// Multi-worker work-stealing pool: spawn enqueues a task, join starts the
// workers (up to 16), lets them drain and steal, then returns the completed
// count. The pool handle itself is process-lifetime.
// unit: ae_pool ae_pool_new ae_pool_spawn ae_pool_join
typedef struct ae_pool_task {
    ae_task_entry_fn entry;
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
// unit: -
static inline void ae_pool_lock(atomic_flag *flag) {
    while (atomic_flag_test_and_set_explicit(flag, memory_order_acquire)) {}
}
static inline void ae_pool_unlock(atomic_flag *flag) {
    atomic_flag_clear_explicit(flag, memory_order_release);
}
static inline ae_pool_task *ae_pool_pop_one(ae_pool_queue *q) {
    ae_pool_lock(&q->lock);
    ae_pool_task *task = q->head;
    if (task) {
        q->head = task->next;
        if (!q->head) q->tail = NULL;
        task->next = NULL;
    }
    ae_pool_unlock(&q->lock);
    return task;
}
static void ae_pool_worker_run(void *param) {
    ae_pool_worker_arg *arg = (ae_pool_worker_arg *)param;
    ae_pool_state *p = arg->pool;
    const int64_t me = arg->id;
    for (;;) {
        ae_pool_task *task = ae_pool_pop_one(&p->queues[me]);
        if (!task) {
            for (int64_t off = 1; off < p->workers; off++) {
                const int64_t victim = (me + off) % p->workers;
                task = ae_pool_pop_one(&p->queues[victim]);
                if (task) break;
            }
        }
        if (!task) break;
        task->entry(task->ctx);
        free(task->ctx);
        free(task);
        atomic_fetch_add(&p->completed, 1);
    }
}
static inline ae_pool ae_pool_new(int64_t workers) {
    if (workers < 1) workers = 1;
    if (workers > 16) workers = 16;
    ae_pool_state *p = (ae_pool_state *)calloc(1, sizeof(ae_pool_state));
    if (!p) ae_trap("out of memory");
    p->workers = workers;
    atomic_init(&p->completed, 0);
    ae_pool value = { p };
    return value;
}
static inline void ae_pool_spawn(ae_pool pool, ae_task_entry_fn entry, void *ctx) {
    ae_pool_state *p = pool.state;
    ae_pool_task *task = (ae_pool_task *)calloc(1, sizeof(ae_pool_task));
    if (!task) ae_trap("out of memory");
    task->entry = entry;
    task->ctx = ctx;
    const int64_t qid = p->next_q % p->workers;
    p->next_q += 1;
    ae_pool_queue *q = &p->queues[qid];
    ae_pool_lock(&q->lock);
    if (q->tail) {
        q->tail->next = task;
        q->tail = task;
    } else {
        q->head = q->tail = task;
    }
    ae_pool_unlock(&q->lock);
}
static inline int64_t ae_pool_join(ae_pool pool) {
    ae_pool_state *p = pool.state;
    atomic_store(&p->completed, 0);
    ae_thread_slot *handles[16];
    ae_pool_worker_arg args[16];
    for (int64_t i = 0; i < p->workers; i++) {
        args[i].pool = p;
        args[i].id = i;
        handles[i] = ae_thread_spawn_ctx(ae_pool_worker_run, &args[i]);
        if (!handles[i]) ae_trap("out of memory");
    }
    for (int64_t i = 0; i < p->workers; i++) {
        if (!ae_thread_join(handles[i]->native)) ae_trap("pool worker join failed");
        free(handles[i]);
    }
    return atomic_load(&p->completed);
}
