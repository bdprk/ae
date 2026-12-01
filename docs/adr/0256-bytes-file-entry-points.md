# ADR-0256: `Bytes` gets its file entry points; the module moves to `std/alloc`

- Status: Implemented (Dual platform)
- Date: 2026-12-01
- Associated Milestone: M3.1.05 (P4.3), roadmap D2 — closing slice

## Context

ADR-0249 promised "a validating text entry point" and a `try_read_bytes` that
returns `Bytes`. ADR-0253 landed the type and the byte bridge but left the file
side untouched: `try_read_file` still returns the `ReadResult` family whose
`Ok` payload is a `string` that was never validated, which is exactly the shape
`Bytes` exists to name.

Two smaller inconsistencies were worth fixing in the same move:

- the module sat at `std/bytes.ae`, alone at the root of a tree whose layers
  are `core`, `alloc` and `std`. An owned byte buffer is `alloc` work.
- `std/std/fs.ae` already documents the naming rule: builtins keep the
  reserved names, the module exposes the short verb. `Bytes` follows the same
  rule with `bytes_*`/`try_*` names.

## Options

| Option | Pros | Cons | Resource Cost |
|---|---|---|---|
| A. AE wrappers over `try_read_file` + `is_utf8`, nominal result enums | No compiler or runtime change; validation reuses `std/core/utf8.ae`; the result type carries `Bytes` (possible after ADR-0255) | A copy of the file contents happens at the wrapper (the string is handed to `bytes_from_string` and released) | one extra buffer per read |
| B. A new `try_read_bytes` builtin in every backend | No copy | A new reserved name, three value reps, two C runtimes, and a fourth result family for the same bytes | high, and all for a copy it cannot avoid either |
| C. Leave the read side on `try_read_file` | Nothing | ADR-0249's promise stays half-kept; callers keep hand-validating | zero now, permanent gap |

## Decision

**Option A**, with the module moved to `std/alloc/bytes.ae`.

- `try_read_bytes(path: &string) -> BytesRead` — `BytesRead::Ok(Bytes)` or
  `BytesRead::Err(string)` with the OS reason `try_read_file` reported.
- `try_read_text(path: &string) -> TextRead` — validates with `is_utf8`; a
  non-UTF-8 file is `TextRead::Err("file is not valid UTF-8")`, not a string.
- `try_write_bytes(path: &string, data: &Bytes) -> WriteResult` — the bytes are
  rebuilt with `bytes_to_string` and handed to `try_write_file`; byte-exact on
  the compiled path.
- `BytesRead`/`TextRead` are nominal enums, because a generic argument cannot
  name a struct (ADR-0255 records the same constraint from the other side).
- The `path` parameters are borrowed: a by-value `string` parameter would move
  the caller's path on the first call.

## Consequences

- The read side of D2 is closed for new code; `try_read_file` keeps its
  signature and is documented as the unchecked entry point.
- The copy is the wrapper's cost, not a new runtime cost: `try_read_file`
  already allocated the buffer the `string` owns.
- A compiled program's `Bytes` round trip is byte-exact. The interpreter's
  `string` is a Rust `String`, so a file with invalid UTF-8 reaches
  `bytes_from_string` lossy there — the known divergence ADR-0253 records.
- `std/bytes.ae` no longer exists; imports spell `std/alloc/bytes.ae`.
- The `try_read_file` deprecation is implemented as warning W0101, emitted at the
  lowering site for call sites outside `std/` (the library wraps the unchecked
  builtin on purpose). It is a stderr note like W0702: compilation still succeeds,
  `check --json` is unchanged, and the signature keeps working through 1.x.
