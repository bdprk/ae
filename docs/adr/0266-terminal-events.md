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
`text`, `kind`, `ctrl`, `alt`, `shift`, `button`, `x` and `y` fields. The
public layers are:

- `term_key_event(raw)` parses one raw read. It recognizes CSI and SS3 cursor
  keys, Home/End, Tab/BackTab, Insert/Delete/PageUp/PageDown, F1–F24, xterm
  modifier parameters, SGR and X10 mouse reports, Alt-prefixed bytes, control
  bytes, Enter, Tab, Backspace and ordinary UTF-8 text.
- `KeyStream` is an incremental parser for CSI, SS3, UTF-8 and bracketed-paste
  sequences split across reads. `paste-start` opens the buffer, `paste-end`
  emits one `paste` event, and an embedded marker splits the buffered text
  from following bytes. At most 1 MiB is retained; overflow remains explicit
  and cannot prevent recognition of a split end marker.
  `term_key_stream_flush` resolves a trailing incomplete sequence after a read
  timeout.
- `TermResizeWatch` observes POSIX `SIGWINCH` or Windows console resize events
  and refreshes `term_cols`/`term_rows`; polling consumes each transition once.
- `term_clipboard_query` emits an OSC 52 read request. `term_clipboard_parse`
  accepts BEL- or ST-terminated OSC 52 responses, ignores unrelated terminal
  noise, skips unrelated responses and base64-decodes the text payload.

`std/std/term_input.ae` reuses the same parser for key names and streaming
paste input. The Unicode layout layer treats emoji skin-tone modifiers as
zero-width members of the preceding cluster, limits ZWJ joining to emoji
clusters, covers `U+1F000..U+1FAFF`, and keeps a grapheme atomic when wrapping.

## Evidence

- `tests/run/term_event.ae` (+ `.stdout`) covers modified arrows, Shift-Tab,
  modified Delete, Alt text, Ctrl-C, mouse input, a multi-read paste, an
  embedded paste terminator, resize polling and an OSC 52 response.
- `tests/run/term_input.ae` and `tests/run/unicode_width.ae` cover streaming
  paste and emoji/ZWJ/skin-tone display width.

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
- The parser targets common xterm/VT sequences. It does not implement the
  kitty keyboard protocol, arbitrary terminal-specific key tables or full
  UAX #29 grapheme segmentation.
- The parser covers the documented key/mouse family above. Unrecognized CSI or
  SS3 sequences are returned conservatively rather than guessed.
- `TermResizeWatch` reports transitions when polled. It is not a callback API;
  callers combine polling with their input and cancellation loop.
- OSC 52 support depends on the terminal, and clipboard reads may be disabled
  for security. Malformed or unsupported responses decode to the empty string.
- Mouse coordinates are terminal cell coordinates, not pixel coordinates.
