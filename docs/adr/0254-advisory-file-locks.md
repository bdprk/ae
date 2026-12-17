# ADR-0254: Advisory whole-file locks as a builtin pair

- Status: Implemented (Dual platform)
- Date: 2026-12-14
- Associated Milestone: S1.B #8 (engineering infra)

## Context

The standard library had no file locking. A program that rewrites a config or
appends to a log from more than one process could interleave writes: the
atomic-write module covers replace-the-whole-file, but not "hold the file while
reading and writing it". Expressing a lock through `run_command("flock ...")`
was neither portable nor synchronous with the caller's descriptors.

## Options

| Option | Pros | Cons | Resource Cost |
|---|---|---|---|
| A. Path-based builtin pair (`lock_file`, `unlock_file`) | The runtime opens and closes its own descriptor per lock, so two locks conflict even inside one process; identical test surface on both platforms | One descriptor per active lock | 32 slots |
| B. `fcntl(F_SETLK)` on an existing fd | POSIX-idiomatic | The language has no fd-carrying file type; locks inside one process would not conflict (POSIX locks are per process) | none |
| C. Spawn `flock(1)` | No runtime code | Process startup per lock; not on Windows | none |

## Decision

**Option A.** Two builtins:

- `lock_file(path, exclusive: bool, wait: bool) -> i64` — opens the path
  (`O_RDONLY` for shared locks, `O_RDWR|O_CREAT` for exclusive locks on
  POSIX; the corresponding Windows access and share modes), takes
  `flock(LOCK_EX|LOCK_SH)` or `LockFileEx` over the whole file, and returns a
  positive generation handle. `-1` reports open failure, `-2` lock conflict or
  unavailable platform support, and `-3` slot exhaustion.
- `unlock_file(handle: i64) -> i64` — releases and closes; returns 1 on
  success, 0 on a stale or reused-generation handle.

The handles live in a thread-safe 32-slot table in the runtime. Each
acquisition gets a new generation, so a stale handle cannot release a lock that
later reused the same slot. A slot is released by `unlock_file`; an unreleased
handle remains bounded by the table. `std/std/fs_lock.ae` wraps the pair as
`FileLock`, whose `Drop` releases at scope exit and exposes the distinct
open/contention/slot failures.

Windows takes the lock through `LockFileEx` with the 64-bit `OVERLAPPED`
layout the compiler targets; the block declares the four Win32 entry points it
uses instead of including `<windows.h>`, matching the pure runtime's
declaration-only convention.

## Evidence

- A standalone C harness and `tests/run/fs_lock.ae` cover exclusive and shared
  locks, non-blocking contention, stale-handle rejection and generation reuse.
- `cargo test --test snapshots`, `--test pure_e2e_corpus_gate` and
  `cargo test --workspace` on the eva server.

## Consequences

- Locks are advisory: a process that never calls `lock_file` is not blocked.
- The lock range is the whole file; byte-range locks would need a length
  argument and are not part of this slice.
- `wait: true` blocks in the calling thread. A non-blocking request plus a
  retry loop is the caller's way to time out.
- Revisit criteria: when a file-handle type lands, the pair can also accept an
  existing descriptor and byte ranges.
