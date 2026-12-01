# ADR-0253: `string_from_bytes` closes the byte bridge; `Bytes` lands

- Status: Implemented (Dual platform)
- Date: 2026-12-01
- Associated Milestone: M3.1.05 (P4.3), roadmap D2

## Context

ADR-0249 decided the type split — `Bytes` for binary data, `string` frozen as
the byte container that text operations validate — and named the entry points
`bytes_new`/`bytes_from_string`/`bytes_len`/`bytes_get`/`bytes_slice`/
`bytes_to_string`. The type itself was blocked twice over: the language could
not hold a vector in a struct field (fixed in ADR-0252), and the byte bridge
ran one way only.

`bytes(s)` turned a string into a `vec[i64]` of byte values, and that was the
sole direction. There was no way to turn bytes back into a string: string
indexing is forbidden (`cannot index a value of type string`), `to_string`
formats a number, and no intrinsic accepted a byte buffer. A `Bytes` type
without the return path would be a container a program could fill and never
read as text — which is exactly what a binary buffer is for.

## Options

| Option | Pros | Cons | Resource Cost |
|---|---|---|---|
| A. Ship `Bytes` read-only; conversions in 1.x | Smallest change | `Bytes` cannot be printed, compared as text, or handed to `write_file`; the 1.0 promise in ADR-0249 is unmet | none |
| B. Accept any vector and rebuild the string in the runtime | One intrinsic, symmetric with `bytes`; both element widths handled (`vec[u8]` and `vec[i64]`) | A new name in the reserved set and a new node in every backend | one runtime loop per call; no allocation beyond the result buffer |
| C. Decode in AE with a per-byte helper | No runtime change | Needs the per-byte → character bridge that does not exist either; slower and duplicated per program | worse than B on every axis |

## Decision

**Option B.** `string_from_bytes(v)` is the inverse of `bytes`:

- **Surface.** A reserved name, arity 1, result `string`. The argument must be
  a vector whose element is `u8` or `i64`; anything else reports
  `string_from_bytes expects a vec of byte values (u8 or i64 elements)`.
- **Runtime.** `ae_string_from_bytes` reads the element width from the vector
  header: one byte per element for `vec[u8]`, an i64 per element for the
  `bytes()`/`read_file_bytes` shape. An i64 element outside 0..=255 traps
  (`string_from_bytes: byte value out of range`) rather than truncating, and a
  width that is neither reports its own trap. The result owns a fresh buffer
  and releases like any other string.
- **Routes.** The tree backend emits `ae_string_from_bytes` (`runtime.c`); the
  MIR→C backend emits `ae_str_from_bytes` (`ae-codegen-c`'s runtime). The
  interpreter builds the string from the `VecI` values and uses
  `String::from_utf8_lossy`, matching its existing lossy stance on file bytes
  (its string value is a Rust `String`, so invalid UTF-8 cannot be carried
  there; the compiled routes carry the bytes exactly).
- **`std/bytes.ae`.** The nominal `Bytes { data: vec[u8] }` with the ADR-0249
  surface, expressed as free functions (`bytes_new`, `bytes_from_string`,
  `bytes_from_vec`, `bytes_len`, `bytes_is_empty`, `bytes_get`, `bytes_append`,
  `bytes_extend`, `bytes_slice`, `bytes_to_string`, `bytes_equals`) because
  `len`/`push` are reserved names a method may not take.

## Evidence

- `tests/run/bytes_type.ae` (+ `.stdout`), registered in the capability list:
  empty buffer, append, `bytes_to_string`, string → bytes, extend, slice (head
  and tail), equality (true and false), a byte read, and `vec[65, 66, 67]` →
  `"ABC"`. Output `0 true 2 hi 5 hello 7 hihello hih ello true false 104 ABC`,
  byte-identical on mir/tree/default/release/interp.
- The `Bytes` round trip is byte-exact on both compiled routes; the
  interpreter's lossy conversion is the one documented divergence (it already
  applies to `read_file`).
- `cargo test --test execution` and `--test snapshots` green.

## Consequences

- `Bytes` is usable: build it from text, from a `vec[i64]` byte source, or
  empty; grow it; slice it; compare it; print it by converting to a string.
- `write_file(path, bytes_to_string(b))` is the binary write path until
  `try_write_bytes` lands; the string it builds carries the bytes unchanged.
- Remaining ADR-0249 work: `try_read_bytes`/`try_read_text` as named entry
  points, and deprecating `try_read_file`. `try_read_file_bytes` already
  returns a `vec[i64]` and `bytes_from_vec` converts it, so the file half is
  reachable today.
- Revisit criteria: if `string` is ever retagged as guaranteed UTF-8 (a future
  edition), `string_from_bytes` gains a validating sibling and this intrinsic
  becomes the unchecked one; the byte bridge itself does not change.
