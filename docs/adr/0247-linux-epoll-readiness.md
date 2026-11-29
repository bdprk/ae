# ADR-0247: Linux epoll readiness loop for M4.4.02

- Status: Accepted
- Date: 2026-11-29
- Associated Milestone: M4.4.02 (Linux epoll)

## Context

Slice 139 gave the language the AE-visible half of the readiness rung:
`tcp_set_nonblocking`, `tcp_wait_read` (a one-shot `poll` on POSIX,
`select` on Winsock) and `tcp_try_recv` (Ok data / Err "would block").
That is enough surface for a drain loop (wait -> try_recv until
"would block" -> wait again), but M4.4.02 asks for the **kernel event
implementation**: interest arming and `epoll_wait` draining, not a
per-call `poll`. The ledger audit (slice 183) kept M4.4.02 open for
exactly this reason: "has the would-block drain but no
epoll_ctl/epoll_wait".

The runtime keeps one readiness contract behind two spellings: a
blocking one-shot wait that returns a bool, and a nonblocking receive
that returns data or "would block". Both backends (legacy MIR C and
pure-MIR C) must answer identically, the interpreter refuses network
shapes by design, and the Windows side cannot use epoll at all.

## Decision

1. **Linux readiness is a real epoll event loop.** Each `tcp_wait_read`
   creates its own epoll instance (`epoll_create1`), arms interest with
   `EPOLL_CTL_ADD` under the `EPOLLIN` flag, waits with `epoll_wait`,
   and closes the instance on every return path. A process-wide or
   thread-lifetime instance was tried first and rejected: a shared
   instance mixed every thread's sockets into every other thread's wait
   (a client wait returned on a server thread's listener event), and a
   thread-lifetime instance leaks one descriptor per thread that ever
   waits, with no place to hook thread exit. Per-wait instances hold no
   descriptor between waits and keep the drain-loop semantics the
   adapter models.
2. **Level-triggered semantics are preserved, and only the target fd's
   readiness counts.** `EPOLLIN` stays armed while data remains queued,
   so a would-block that ends a drain round does not consume the
   interest: the next `epoll_wait` still reports data that arrived
   meanwhile. `epoll_wait` may also report other sockets of the same
   thread that are ready at the same time; the wait filters the result
   to the requested fd and retries under the caller's remaining budget
   instead of treating a foreign event as this socket's timeout or
   readiness. This is exactly the semantics the adapter models
   (M4.4.01) and what a drain loop needs.
3. **Closed descriptors need no bookkeeping.** The kernel removes a
   closed fd from every epoll set it belongs to, so `tcp_close` does
   not have to deregister; the lazily-created epoll fd is never closed
   because it is process-lifetime by design.
4. **The observable surface is unchanged.** `tcp_wait_read` still
   returns a bool within a 0..3600000 ms budget, `tcp_try_recv` still
   returns Ok/Err("would block"), and `tcp_accept_timeout` still
   returns Ok(handle) or Err("timed out"). Both backends answer
   byte-identically; the interpreter keeps refusing network shapes.
5. **Windows keeps `select` behind the same contract.** IOCP
   submission/completion/buffer retirement is M4.4.03's rung; this ADR
   only changes the Linux path. The `#ifdef _WIN32` branch is untouched.

## Consequences

- M4.4.02's kernel-event half is now implemented where the platform
  offers it: interest arming (`EPOLL_CTL_ADD`, EEXIST-tolerant) and
  `epoll_wait` draining, level-triggered so rearm survives a
  would-block round.
- `sys/epoll.h` joins the POSIX include set of both runtime spellings;
  `poll.h` stays because other kept units may still use `poll`.
- The drain-loop fixture (`tests/run/tcp_epoll_drain.ae`) proves the
  interest survives a would-block round: two messages, two drain
  rounds, byte-identical on legacy, `--release`, `--pure` and (where
  the interpreter can run it) `--interp`.
- Windows binaries are unaffected (the epoll code sits behind
  `#ifndef _WIN32`); CI's Windows leg verifies that.
- No descriptor outlives a wait: the epoll instance is created and
  closed per `tcp_wait_read`. The cost is two extra syscalls per wait,
  which is negligible next to the wait itself and the socket I/O it
  gates. The timeout budget is measured with C11 `timespec_get` (wall
  clock, so a system clock jump can extend or shorten a wait — the
  same exposure as the other deadline surfaces, which use the OS wall
  clock).
