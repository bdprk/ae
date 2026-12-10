# Format source

`ae fmt` rewrites whitespace only: indentation, token spacing, and line
endings are normalized while tokens, comments, and string bytes stay
unchanged. `--check` answers whether a rewrite would happen without writing.

## Sub-features

- `fmt-check-dirty` exits 1 with `would reformat <path>` for an unformatted file.
- `fmt-write` rewrites the file to the canonical spacing.
- `fmt-idempotent` exits 0 on a second `--check`.
- `fmt-preserves-semantics` leaves tokens and string bytes intact.

## How to get to it (user POV)

- Run `ae fmt <file.ae>` to format in place.
- Run `ae fmt --check <file.ae>` to test without writing.

## Driving it with verify_ae.py

Preconditions:

- `Doctor` passed for the current binary.
- `$WORK/ugly.ae` contains exactly the bytes `fn main(){print("hi");}` plus a newline.

- **Check dirty.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/fmt/check-dirty" -- fmt --check "$WORK/ugly.ae"`.
  Exit code `1`; stderr contains `would reformat`; the file bytes are unchanged.
- **Format.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/fmt/write" -- fmt "$WORK/ugly.ae"`.
  Exit code `0`; the file content becomes `fn main() { print("hi"); }` plus
  the input's newline style.
- **Idempotent check.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/fmt/check-clean" -- fmt --check "$WORK/ugly.ae"`.
  Exit code `0`; stderr is empty.
- **Semantic preservation.** Run `ae run "$WORK/ugly.ae"` on the formatted
  file; stdout is `hi`, exit code `0`.

## Gotchas

- `fmt` only checks that tokens lex; a semantically invalid file is still
  formatted. Do not use it as a correctness gate.
- Line endings follow the input (CRLF stays CRLF); do not compare raw bytes
  against an LF fixture on Windows without normalizing.
- `--check` on a directory reports every file that would change and exits 1.
- Formatting changes embedded source columns in generated C; that is expected.
