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
  keys, Home/End, Tab/BackTab, Insert/Delete/PageUp/PageDown, supported
  `CSI ... ~` function keys, xterm modifier parameters, SGR mouse press and
  release, Alt-prefixed bytes, control bytes, Enter, Tab, Backspace and ordinary
  UTF-8 text.
- `KeyStream` tracks bracketed-paste state across reads. `paste-start` opens
  the buffer, `paste-end` emits one `paste` event, and an embedded end marker
  splits the buffered text from the following bytes. At most 1 MiB is retained;
  overflow is reported by `term_key_stream_overflowed`.
- `TermResizeWatch` samples `term_cols`/`term_rows`, reports whether the size
  changed since the previous poll, and counts observed transitions.
- `term_clipboard_query` emits an OSC 52 read request. `term_clipboard_parse`
  accepts the terminal's OSC 52 response, strips BEL or ST termination, and
  base64-decodes the text payload.

## Evidence

- `tests/run/term_event.ae` (+ `.stdout`) covers modified arrows, Shift-Tab,
  modified Delete, Alt text, Ctrl-C, an SGR mouse event, a multi-read paste,
  resize polling and an OSC 52 response.

## Consequences

- TUI code consumes named events instead of matching escape bytes at every
  call site.
- Bracketed-paste state is owned by one value, so a paste that spans reads does
  not have to be reassembled by the caller.
- Resize detection remains polling-based and composes with the existing
  `term_cols`/`term_rows` builtins.

## Boundaries

- This module parses events; it does not put the terminal in raw mode or enable
  mouse, bracketed-paste or focus modes. The caller emits the mode-control
  sequences and restores them on exit.
- The parser covers the documented key/mouse family above. Unrecognized CSI or
  SS3 sequences are returned conservatively rather than guessed.
- Resize is not signal-driven; `TermResizeWatch` reports a change only when
  polled after the dimensions changed.
- OSC 52 support depends on the terminal, and clipboard reads may be disabled
  for security. Malformed or unsupported responses decode to the empty string.
- Mouse coordinates are terminal cell coordinates, not pixel coordinates.
