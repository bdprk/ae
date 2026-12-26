/*
 * ADR-0214 harness: the concurrency and allocator primitives under heavy
 * multi-threaded use.
 *
 * Spawn N OS threads through the concurrency runtime; each thread runs a
 * deterministic churn of concurrent alloc/free rounds through the runtime's
 * only accounting surface (ae_alloc_try). After all joins, verify:
 *   - every spawned thread completed its rounds, and
 *   - the runtime's cumulative allocation counter (ae_alloc_total_g, enabled
 *     by AE_ALLOC_LIMIT) equals the exact sum of every requested size.
 * A lost atomic update, a torn counter, or a stalled thread fails the test.
 *
 * The modular runtime has no counter-tracked resize: string/vector growth
 * reallocs raw by design, so the churn exercises concurrent alloc/free and
 * the accounting counter's cross-thread atomicity, which is the contract the
 * generated code relies on (spawns happen on worker threads; the counter
 * feeds the OOM budget check inside ae_alloc_try itself).
 *
 * The runtime fragments define no `main`, so the harness provides the only
 * entry point.
 *
 * Output contract (asserted by scripts/test_thread_harness.py): stdout must
 * start with "OK threads=8 cycles=4000" followed by the exact accounted total.
 */

#define _GNU_SOURCE
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

// ---- runtime preamble (mirrors crates/ae-codegen-c/src/runtime.rs) ----
#include <inttypes.h>
#include <limits.h>
#include <math.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdatomic.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <fcntl.h>
#ifndef _WIN32
#include <signal.h>
#include <sys/wait.h>
#include <threads.h>
#include <unistd.h>
#endif
#include <time.h>

typedef struct { uint8_t _unused; } ae_unit_t;

static _Noreturn void ae_fail_at(const char *msg, size_t line, size_t column);
_Noreturn static inline void ae_trap(const char *msg) {
    ae_fail_at(msg, 0, 0);
}

// ---- runtime fragments (the same ones the C backend emits) ----
// The harness is the only consumer of the modular runtime outside the C
// backend, so it includes the real C fragments instead of re-typing the
// primitives: base (printers/exit/allocator bridge), rt_core (strings/alloc),
// rt_io (OS I/O), rt_net (networking/TLS), rt_proc (process/terminal/
// containers), rt_sync (concurrency primitives + backtrace).
#include "../crates/ae-codegen-c/src/runtime/base.c"
#include "../crates/ae-codegen-c/src/runtime/rt_core.c"
#include "../crates/ae-codegen-c/src/runtime/rt_io.c"
#include "../crates/ae-codegen-c/src/runtime/rt_net.c"
#include "../crates/ae-codegen-c/src/runtime/rt_proc.c"
#include "../crates/ae-codegen-c/src/runtime/rt_sync.c"

// ---- harness ----------------------------------------------------------

#define HARNESS_THREADS 8
#define HARNESS_CYCLES 4000
// A 1 TiB budget turns the cumulative accounting on (the counter only
// tracks while a budget is set) without making any harness allocation fail.
#define HARNESS_BUDGET "1099511627776"

static _Atomic uint64_t harness_finished_g = 0;
static _Atomic int harness_failed_g = 0;

// The exact byte total one worker must request: two 16-byte seed blocks plus
// the deterministic cycle sizes 32, 39, 46, ... (32 + 7 * cycle).
static size_t harness_worker_bytes(void) {
    size_t total = 2u * 16u;
    for (size_t cycle = 0; cycle < HARNESS_CYCLES; cycle++) {
        total += 32u + 7u * cycle;
    }
    return total;
}

static void harness_worker(void *ctx) {
    (void)ctx;
    char *seed_a = (char *)ae_alloc_try(16);
    char *seed_b = (char *)ae_alloc_try(16);
    if (!seed_a || !seed_b) {
        atomic_store(&harness_failed_g, 1);
        return;
    }
    for (size_t cycle = 0; cycle < HARNESS_CYCLES; cycle++) {
        size_t size = 32u + 7u * cycle;
        char *block = (char *)ae_alloc_try(size);
        if (!block) {
            atomic_store(&harness_failed_g, 1);
            break;
        }
        // Touch the block so no optimizer can elide the allocation, then
        // free it: the churn interleaves live sets across the threads.
        block[0] = (char)cycle;
        free(block);
    }
    free(seed_a);
    free(seed_b);
    atomic_fetch_add(&harness_finished_g, 1);
}

int main(void) {
#ifdef _WIN32
    _putenv_s("AE_ALLOC_LIMIT", HARNESS_BUDGET);
#else
    setenv("AE_ALLOC_LIMIT", HARNESS_BUDGET, 1);
#endif
    ae_thread_slot *slots[HARNESS_THREADS] = { 0 };
    for (size_t i = 0; i < HARNESS_THREADS; i++) {
        slots[i] = ae_thread_spawn_ctx(harness_worker, NULL);
        if (!slots[i]) {
            fprintf(stderr, "harness: spawn failed\n");
            return 1;
        }
    }
    for (size_t i = 0; i < HARNESS_THREADS; i++) {
        ae_thread_slot *slot = ae_thread_take(&slots[i]);
        if (!slot || !ae_thread_join(slot->native)) {
            fprintf(stderr, "harness: join failed\n");
            return 1;
        }
        ae_thread_release(&slot);
    }
    if (atomic_load(&harness_failed_g) != 0) {
        fprintf(stderr, "harness: worker reported an allocation failure\n");
        return 1;
    }
    if (atomic_load(&harness_finished_g) != HARNESS_THREADS) {
        fprintf(stderr, "harness: %llu of %d threads finished\n",
                (unsigned long long)atomic_load(&harness_finished_g), HARNESS_THREADS);
        return 1;
    }
    uint64_t expected = (uint64_t)HARNESS_THREADS * harness_worker_bytes();
    uint64_t total = atomic_load(&ae_alloc_total_g);
    if (total != expected) {
        fprintf(stderr, "harness: accounting mismatch: counter=%llu expected=%llu\n",
                (unsigned long long)total, (unsigned long long)expected);
        return 1;
    }
    printf("OK threads=%d cycles=%d total=%llu\n",
           HARNESS_THREADS, HARNESS_CYCLES, (unsigned long long)total);
    return 0;
}