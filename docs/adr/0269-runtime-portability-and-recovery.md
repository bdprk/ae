# ADR-0269: Runtime portability, ownership and recovery

- Status: Implemented in the pure C runtime; Windows native execution pending
- Date: 2026-12-17
- Associated Milestone: Pi-class system and runtime foundation

## Context

The language and standard library exposed TLS, terminal raw mode, streaming
child processes, PTYs, file replacement and channel multiplexing before every
runtime contract was portable or failure-safe. Self-signed tests accepted an IP
connection for a certificate that named only `localhost`; raw mode could be
lost on an abnormal exit; POSIX readers could lose descriptors during close;
Windows streaming processes and ConPTY were absent; channel `select` polled;
and successful writes were not forced to stable storage before replacement.
These gaps are hazardous in a coding agent that owns terminals, runs untrusted
commands and persists session state.

## Decision

### TLS identity

The pure POSIX runtime validates the certificate chain and the requested
identity. DNS names use `SSL_set1_host`; numeric IPv4 addresses use
`X509_VERIFY_PARAM_set1_ip_asc`; the handshake result is checked again with
`SSL_get_verify_result`. SNI uses the same NUL-terminated host string. The
Windows SChannel path passes the target name into context initialization and
uses the provider's default validation policy.

### Terminal state

POSIX raw mode clears input/output translation, canonical mode, echo, signals
and flow control, selects 8-bit characters and saves the exact original
`termios`. The runtime restores it through normal exit, `atexit` and
SIGINT/SIGTERM/SIGHUP/SIGQUIT handlers. Windows saves independent input and
output console modes, enables window and virtual-terminal input, and restores
them through `atexit` and `SetConsoleCtrlHandler`.

`ae_term_resize_pending_ffi` consumes a POSIX `SIGWINCH` flag or peeks a
`WINDOW_BUFFER_SIZE_EVENT` from the Windows console input queue without
discarding queued key events.

`ae_term_read_key` first distinguishes console and redirected handles with
`GetConsoleMode`. Console handles keep the raw-mode wait/read path; redirected
pipes poll `PeekNamedPipe` with bounded sleeps and the requested timeout.
Handles that are neither a console nor a peekable pipe return an empty read
instead of blocking indefinitely.

### Child processes and streams

POSIX children receive independent stdin/stdout/stderr pipes, a new session and
process group, and restored default signal dispositions after fork. Each
output reader uses bounded polling so close can stop it, preserves unconsumed
bytes in a bounded queue and applies backpressure instead of growing without
limit. Descriptor ownership belongs to the process slot, avoiding an EOF reader
closing a descriptor that has been reused by a new process.

The pure Windows runtime creates the child suspended with three inherited pipe
ends, assigns it to a Job Object, and resumes it only after the ownership setup
is complete. Three reader threads use non-blocking pipe probes, a condition
variable and the same bounded-buffer/backpressure contract. Termination and
close target the Job Object. ConPTY is described in ADR-0260.

### File durability and links

File write and append paths flush their C stream and call `fsync` (or `_commit`
on Windows) before reporting success. Atomic replacement on Windows uses
`MoveFileExW` with replace-existing and write-through flags instead of deleting
the destination first; POSIX best-effort syncs the parent directory after
rename. Symbolic-link and final-path queries size their buffers from the actual
link or device response, with a bounded retry loop.

### Concurrency and cleanup

Channel `select` uses a generation counter and condition-variable wakeup.
Send, try-send and close advance the generation, so a value that becomes ready
after a waiter begins sleeping cannot leave the waiter asleep. Shared boxes and
mutex handles are registered for process-exit cleanup, while copied handles
retain shared identity and never close a live OS handle twice.

## Evidence

- POSIX TLS tests accept a `DNS:localhost` certificate for `localhost`, reject
  it for `127.0.0.1`, and accept the IP only after adding an IP SAN.
- Compiled pure-C terminal tests restore `termios` after normal exit, a divide
  trap and SIGTERM; raw Ctrl-C is delivered as one input byte.
- `channels`, `chan_select`, `mutex_guard`, `fs_*`, `proc_streams`,
  `proc_event`, `proc_cancel`, `proc_run_cancel` and `pty` pass their pure-C
  checks on POSIX.
- `proc_streams` and the new Windows process/PTY/terminal branches are checked
  with a Zig x86_64-windows-gnu strict C cross-build; `proc_streams` and
  `term_input` also run under Wine. Wine's Unix-backed stdin rejects
  `PeekNamedPipe` with `ERROR_NOT_SUPPORTED`, so native Windows pipe-data reads
  remain covered by the Windows CI runner.

## Consequences

- Failure of certificate identity, storage durability or terminal restoration
  is surfaced by the runtime rather than left to each application.
- Process close has one owner, descendants can be terminated as a group, and
  slow consumers exert bounded backpressure.
- A blocked channel waiter is woken by state transitions rather than a timer.

## Boundaries

- Windows subprocess, ConPTY, raw-mode and resize code has compile-time
  verification in this environment; native Windows execution remains a
  release gate for those branches.
- POSIX reader shutdown latency is bounded by its 100 ms poll slice.
- Backpressure bounds queued bytes but does not impose a timeout on a child
  that ignores termination; callers still set a cancellation or termination
  budget.
- `fsync` is requested for files and the POSIX parent directory. Network file
  systems and devices may still report success without providing the same
  power-loss guarantee.
- The legacy runtime keeps its earlier platform surface and does not receive
  these new Windows process, ConPTY, terminal or channel implementations.
