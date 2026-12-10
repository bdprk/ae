# Check diagnostics

`ae check` type-checks a program without invoking a C compiler. Text mode
reports the first diagnostic with a file:line:column position; `--json`
reports a JSON array with stable fields for tooling.

## Sub-features

- `check-accept` returns success for an accepted program.
- `check-reject-text` reports the first rejection with position and message.
- `check-reject-json` returns a JSON array with `file`, `line`, `column`,
  `message`, `code`, and byte offsets.
- `check-code` carries a stable `E0xxx` code where assigned.

## How to get to it (user POV)

- Run `ae check <source.ae>` for a human-readable single diagnostic.
- Run `ae check --json <source.ae>` (or `<source.ae> --json`) for machine output.

## Driving it with verify_ae.py

Preconditions:

- `Doctor` passed for the current binary.
- `$WORK/hello.ae` is the accepted program from `run-programs`.
- `$WORK/bad.ae` contains `fn main() { print(1 + true); }`.

- **Accepted, JSON.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/check/accepted" -- check --json "$WORK/hello.ae"`.
  Exit code `0`; stdout is `[]`.
- **Rejected, JSON.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/check/rejected-json" -- check --json "$WORK/bad.ae"`.
  Exit code `1`; stdout parses as an array of at least one object whose
  `message` contains `arithmetic requires integer operands` and whose `code`
  is a non-null string (for this input `E0203`).
- **Rejected, text.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/check/rejected-text" -- check "$WORK/bad.ae"`.
  Exit code `1`; stderr contains `bad.ae:1:27:` and the same message; stdout
  is empty.

## Gotchas

- Text mode keeps the first-error behavior; use `--json` to see every diagnostic.
- Paths echo exactly as passed (`$WORK/bad.ae` is absolute in these recipes).
- `code` is `null` for diagnostics without an assigned stable code; assert the
  code only for the known E0203 case above.
- Columns count Unicode scalar values, not bytes; byte offsets in JSON are
  zero-based and half-open.
