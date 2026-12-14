# ADR-0260: Pseudo-terminal child sessions

- Status: Implemented (POSIX; Windows reports "not implemented yet")
- Date: 2026-12-14
- Associated Milestone: S1.B #8 (subprocess surface)

## Context

`proc_spawn` gives a child three pipes. Programs that check `isatty`, emit
colour, read line-edited input, or query the window size see `nope` under
pipes — a REPL, a pager and most interactive CLIs are unusable that way. Pi's
tool surface includes running such programs, so the subprocess layer needs a
terminal-backed child.

## Decision

Two builtins extend the process session:

- `proc_spawn_pty(command) -> i64` — opens a pty pair, starts the shell on the
  slave as its controlling terminal, and returns the usual process handle
  (slot + 1).
- `proc_pty_resize(handle, rows, cols) -> i64` — sets `TIOCSWINSZ` on the
  master; the child sees the new size.

The slot table gains a `pty` flag. A pty slot uses **one** master descriptor
for both directions:

- `proc_read(handle, 1, limit)` reads the master through the same reader
  thread the pipe sessions use; `proc_read(handle, 2, …)` reports end of
  stream (there is no separate stderr — the terminal merges streams, which is
  what a real terminal does).
- `proc_write` selects the master fd for pty slots instead of the stdin pipe.
- `proc_wait`, `proc_kill`, `proc_close` and the `Drop` path are unchanged:
  the child is still in its own process group, and the reader thread closes
  the master at end of stream.

The spawn sets an initial 24x80 window so `stty size` in the child is
deterministic before any resize call.

`std/std/pty.ae` wraps the handle as `Pty` with `read`/`write`/`resize`/
`finish`/`terminate`/`close` and release on drop.

Windows has ConPTY (`CreatePseudoConsole` + attribute-list startup), which is
a separate slice; `proc_spawn_pty` and `proc_pty_resize` fail with an explicit
`not implemented on Windows yet` diagnostic instead of pretending to work.

## Evidence

- A standalone C harness of the same sequence prints `tty-check=tty` (the child
  sees a terminal on stdout) and `size=40 100` after a resize to 40x100
  (POSIX, gcc `-Wall -Werror`).
- `tests/run/pty.ae` (+ `.stdout`) prints `true false true true`:
  `[ -t 1 ]` succeeds under the pty and the literal `nope` branch does not
  appear, `stty size` reports the default `24 80`, and a child that sleeps
  before `stty size` sees `40 100` after `resize(40, 100)`.

## Consequences

- Interactive children can be driven through the same process handle as pipe
  children; the terminal's echo and line editing are the child's/slave's
  settings, so a caller that wants raw input should send `stty raw -echo`
  through the pipe first.
- stderr and stdout share the master, so a pty session cannot separate them;
  the pipe session remains the choice for machine parsing.
- Revisit criteria: ConPTY on Windows; resize notifications (SIGWINCH) once a
  signal path exists.