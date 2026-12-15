# ADR-0256: Terminal dimensions as builtins

- Status: Implemented (Dual platform)
- Date: 2026-12-14
- Associated Milestone: S1.B #8 (terminal surface)

## Context

The terminal layer could enter raw mode, read keys, parse pastes and draw a
minimal frame, but the frame had no way to learn the terminal's size: a TUI
either assumed 80x24 or measured text with no reference to the window. Pi's
renderer needs the current width for wrapping and the height for viewport
sizing, and a resize is observed by comparing measurements across frames.

Reading the size needs one OS call per platform: `ioctl(TIOCGWINSZ)` on the
output descriptor, `GetConsoleScreenBufferInfo` on the Windows console handle.
The language's std layer has no file-descriptor type, so the call belongs in
the runtime.

## Decision

Two zero-argument builtins in the terminal family:

- `term_cols() -> i64` — the output terminal's column count, 0 when the
  output is not a terminal or the query fails.
- `term_rows() -> i64` — the row count, same failure shape.

POSIX uses `TIOCGWINSZ` on descriptor 1 (`STDOUT`), Windows reads the console
screen buffer information through the same `AE_TERM_STDOUT` handle the raw
mode functions use. Zero is a value the caller can recognize, so the std
wrapper `term_size.ae` turns it into an explicit fallback:

```
term_width(fallback), term_height(fallback)
```

A resize is polled: the TUI loop reads the size each frame and redraws when it
changed. A signal/event path (SIGWINCH, console resize events) would add a
second delivery mechanism for the same value and is not part of this slice.

## Evidence

- `tests/run/term_size.ae` (+ `.stdout`): the builtins return a non-negative
  value and the wrappers return a positive number with an 80x24 fallback;
  prints `ok` under the snapshot harness (where stdout is not a terminal).
- A probe under `script -qec 'stty rows 40 cols 100; …'` reports `100 40`
  from the ioctl path on the eva server.
- Windows compiles against the declaration-only console structure (22 bytes,
  the documented `CONSOLE_SCREEN_BUFFER_INFO` layout); the shared C block is
  built by the pure corpus gate with `-Wall -Werror` on Linux.

## Consequences

- `term_frame` and future renderers can size output to the actual window and
  detect resizes by polling.
- A non-terminal output reports 0 rather than a guessed size; callers choose
  their fallback (80x24 is the convention in the std helpers).
- Revisit criteria: if a signal-driven resize event lands, it feeds the same
  builtins rather than replacing them.