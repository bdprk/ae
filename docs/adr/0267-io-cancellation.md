# ADR-0267: Unified cancellable I/O waits

- Status: Implemented for process, TCP and TLS adapters (`std/std/io_cancel.ae`)
- Date: 2026-12-15
- Associated Milestone: S1.B #8 (interruptible agent I/O)

## Context

Long-lived readers grew separate cancellation loops: HTTPS, TLS, TCP and child
processes each polled a token and returned their own result shape. A TUI or
agent event loop needs one vocabulary for four outcomes: data is ready, the
deadline expired, cancellation won, or the source closed. Closing the handle is
not an acceptable cancellation mechanism because the caller may need to resume
the same process or connection.

## Decision

`CancelWait` in `std/std/sync/cancel.ae` is the shared result enum:

- `Ready`: the source can be read without blocking.
- `TimedOut`: the budget expired before readiness.
- `Cancelled`: the caller's token is set.
- `Closed`: the source handle is no longer usable.

`CancelWait` is Copy. Cancellation tokens remain the existing copy-semantics
atomic value from `cancel_new`/`cancel_trigger`/`cancel_is_set`.

`std/std/io_cancel.ae` exposes:

- `io_wait_proc(handle, which, token, timeout_ms)`, where `which` is 1 for
  stdout and 2 for stderr.
- `io_wait_tcp(handle, token, timeout_ms)`.
- `io_wait_tls(handle, token, timeout_ms)`.

The adapters poll readiness in slices of at most 50 ms, check cancellation
between slices, and honor a negative timeout as an indefinite wait. A zero
timeout polls once and then reports `TimedOut` if not ready. Budgets use the
monotonic clock behind `std/std/time.ae`'s `monotonic_millis`, so wall-clock
adjustments do not change a deadline. The process layer also exposes
`proc_wait_read`, `Child.wait_stdout`/`wait_stderr` and their `*_cancel`
variants; TLS and HTTP streaming expose lower-level cancel-aware read
functions. `std/std/event_loop.ae` registers TCP, TLS, child-process streams
and monotonic timers, removes entries by caller id, reuses slots and returns a
`LoopEvent` or the cancellation outcome from one cooperative polling API.

## Evidence

- `tests/run/proc_cancel.ae` (+ `.stdout`) triggers a token, observes
  `cancelled`, polls `io_wait_proc` to `timed out`, and terminates the child.
- `tests/run/http_stream_cancel.ae` (+ `.stdout`) reads one SSE event, triggers
  its token, and observes an empty next chunk with error `cancelled`.
- `tests/run/proc_event.ae` and `tests/run/proc_cancel.ae` cover process
  readiness, timeout, cancellation and process-group termination.

## Consequences

- A UI loop can distinguish timeout, cancellation and closure without closing
  the underlying process or socket.
- The vocabulary is additive: existing blocking reads and boolean waits keep
  their current signatures.
- Cancellation latency is bounded by the poll slice, not by the original
  source API.

## Boundaries

- Cancellation is cooperative. It does not interrupt a syscall already blocked
  in progress; the wait adapter observes it between short readiness probes.
- The token is caller-owned. The wait functions do not mutate or complete it.
- The facade provides readiness outcomes; HTTP cancellation is reached through
  `http_stream_next_cancel` and the MCP streaming layer.
- The event loop is cooperative single-threaded scheduling over readiness
  adapters. It is not an OS reactor, callback runtime or work-stealing
  scheduler, and it does not register terminal input or an `HttpBody` directly.
- Process readiness and cancellation are implemented by the pure C runtime.
  POSIX is exercised in the test corpus. Windows pipes and ConPTY compile into
  the pure runtime but require execution on a Windows host for runtime
  verification; the legacy runtime does not provide these entry points.
