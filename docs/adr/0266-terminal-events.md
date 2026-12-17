# ADR-0266: Structured terminal events

- Status: Implemented (`std/std/term_event.ae`)
- Date: 2026-12-15
- Associated Milestone: S1.B #8 (terminal surface)

## Context

The terminal layer could enter raw mode and return one string per read, but
every TUI had to decode escape sequences again: arrow keys and modifiers,
mouse reports, bracketed paste, resize changes and clipboard responses. Those
decoders are easy to get subtly wrong, especially when a paste or escape
sequence spans multiple reads.

## Decision

`std/std/term_event.ae` defines one normalized `KeyEvent` shape with `key`,
`text`, `kind`, `ctrl`, `alt`, `shift`, `super_key`, `hyper`, `meta`,
`capslock`, `numlock`, `button`, `x` and `y` fields. The public layers are:

- `term_key_event(raw)` parses one raw read. It recognizes CSI and SS3 cursor
  keys, Home/End, Tab/BackTab, Insert/Delete/PageUp/PageDown, F1–F24, xterm
  modifier parameters, SGR and X10 mouse reports, Alt-prefixed bytes, control
  bytes, Enter, Tab, Backspace and ordinary UTF-8 text. Kitty `CSI ... u`
  reports decode Unicode and functional key codes, press/repeat/release
  event types, alternate text, and the full modifier bitmask.
- `KeyStream` is an incremental parser for CSI, SS3, UTF-8 and bracketed-paste
  sequences split across reads. `paste-start` opens the buffer, `paste-end`
  emits one `paste` event, and an embedded marker splits the buffered text
  from following bytes. At most 1 MiB is retained; overflow remains explicit
  and cannot prevent recognition of a split end marker.
  `term_key_stream_flush` resolves a trailing incomplete sequence after a read
  timeout.
- `TermResizeWatch` observes POSIX `SIGWINCH` or Windows console resize events
  and refreshes `term_cols`/`term_rows`; polling consumes each transition once.
  `term_resize_dispatch` invokes a non-capturing callback for one transition.
- `term_kitty_query`, `term_kitty_push`, `term_kitty_pop` and
  `term_kitty_parse_response` expose the kitty keyboard protocol handshake.
- `term_clipboard_query` returns an OSC 52 read request. `term_clipboard_parse`
  accepts BEL- or ST-terminated OSC 52 responses, ignores unrelated terminal
  noise, skips unrelated responses and base64-decodes the text payload. The
  standard library has no raw stdout writer, so emitting the query is a host
  responsibility; `print` appends a newline and must not be used for it.

`std/std/term_input.ae` reuses the same parser for key names and streaming
paste input. The Unicode layout layer treats emoji skin-tone modifiers as
zero-width members of the preceding cluster, limits ZWJ joining to emoji
clusters, covers `U+1F000..U+1FAFF`, and keeps a grapheme atomic when wrapping.

## Evidence

- `tests/run/term_event.ae` (+ `.stdout`) covers modified arrows, Shift-Tab,
  modified Delete, Alt text, Ctrl-C, kitty key reports and split kitty input,
  mouse input, a multi-read paste, an embedded paste terminator, resize
  polling and an OSC 52 response.
- `tests/run/term_input.ae` and `tests/run/unicode_width.ae` cover streaming
  paste and emoji/ZWJ/skin-tone display width.
- `tests/run/unicode_uax29.ae` covers regional flags, keycaps, variation
  selectors, Indic conjuncts, Prepend characters and Hangul L/V/T clusters.
- `tests/run/event_loop_terminal.ae` exercises `TerminalReady` and queued
  terminal input through the unified event loop.

## Consequences

- TUI code consumes named events instead of matching escape bytes at every
  call site.
- Escape and paste state are owned by one value, so split reads do not have to
  be reassembled by the caller.
- Resize notifications are recorded by the runtime and observed through the
  polling API, so no user signal handler is required.

## Boundaries

- This module parses events; it does not enable mouse or focus modes. Raw mode
  is owned by `RawGuard` in `std/std/term_input.ae`; the runtime restores the
  original terminal state on normal exit, `atexit` and termination signals.
- Raw-mode entry/read and resize-event hooks are provided by the pure C
  runtime. The legacy runtime does not export those hooks, so legacy builds
  can use the pure parsing and Unicode functions but not `RawGuard` or the
  event-backed resize watch.
- The parser targets common xterm/VT and kitty keyboard sequences. It does not
  implement arbitrary terminal-specific key tables. Grapheme segmentation in
  `std/core/unicode_width.ae` is generated from Unicode 18.0.0 and covers the
  full UAX #29 `GraphemeBreakTest.txt` corpus; the terminal parser itself does
  not re-segment pasted text.
- The parser covers the documented key/mouse family above. Unrecognized CSI or
  SS3 sequences are returned conservatively rather than guessed.
- `TermResizeWatch` reports transitions when polled. `term_resize_dispatch`
  wraps one poll with a non-capturing callback; a true event-driven resize
  source remains outside this standard-library layer.
- OSC 52 support depends on the terminal, and clipboard reads may be disabled
  for security. Malformed or unsupported responses decode to the empty string.
- Mouse coordinates are terminal cell coordinates, not pixel coordinates.
