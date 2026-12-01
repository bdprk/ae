# ADR-0251: `Bytes` is a nominal struct over `Vec[u8]`

- Status: Implemented (narrow rung; the dual-platform release gate stays with the release train)
- Date: 2026-12-02
- Associated Milestone: S1 (language stabilization), P4.3 / B5 (D2)

## Context

B5 froze the `String`/`Bytes` split at the compiler-type-name level: `Bytes`
was a recognized name for the native `Vec[u8]` buffer, so it was distinct from
`String` but identical to `Vec[u8]`. D2 asks for a `Bytes` newtype backed by
`Vec[u8]`. A true nominal type is what lets the API state the difference: a
bare `Vec[u8]` cannot be passed where `Bytes` is expected (or the reverse), and
a later validated `String` can exist without reopening the byte surface.

The compiler already supports a `pub struct` with an owned `Vec[T]` field:
struct literals, `&Struct` borrows, vector-field indexing, owned-struct enum
payloads and drop glue all have fixtures (`fake_io.ae`, owned-struct vector
elements, ADR-0250's type lane). The open question was whether the byte fixture
surface could move from the alias to that shape without a compiler rewrite.

## Options

| Option | Pros | Cons | Resource Cost (Compile/Runtime/Memory/Disk) |
|---|---|---|---|
| Keep the compiler type-name alias | Zero new code; `Bytes` and `Vec[u8]` share every vector operation | `Bytes` is not a newtype; a `Vec[u8]` passes as `Bytes`; no place for a future validated `String` boundary | None |
| Nominal std struct over `Vec[u8]` (chosen) | Real type identity; no new compiler feature; constructors/readers stay ordinary std code; `Vec[u8]` and `Bytes` stay separate | One allocation-shaped wrapper (the `Vec` field); callers must use the byte functions instead of `len`/`push` directly | Low compile; unchanged runtime; one field in the struct layout |
| Nominal compiler built-in `Bytes` | Shortest source spelling without an import | A second special compiler type; duplicates the struct machinery already implemented; harder to let a future std rewrite own it | High compiler surface |

## Decision

1. `std/alloc/bytes.ae` declares `pub struct Bytes { data: Vec[u8] }`. `Bytes`
   is a nominal type: it is distinct from `String` and from a bare `Vec[u8]`,
   and no implicit conversion exists in either direction.
2. The public surface stays the free functions `bytes_new`, `bytes_from_text`,
   `bytes_from_i64_vec`, `bytes_length`, `bytes_is_empty`, `bytes_byte_at`,
   `bytes_slice`, `bytes_as_text`, `bytes_is_utf8` and `bytes_to_string`.
   They own the only supported construction/read paths; the `data` field is an
   implementation detail.
3. `bytes_to_string` is the single checked text boundary: it validates the
   whole buffer and returns `ReadResult::Err("invalid UTF-8")` otherwise.
   `bytes_as_text` keeps its diagnostic fallback (one character per byte).
4. `String` stays the `string` spelling alias; a validated nominal `String`
   newtype remains 1.x work and does not block this rung.
5. The compiler no longer recognizes `Bytes` as a type name; `Bytes` is looked
   up through the normal struct path, so it carries a struct identity in
   locals, parameters, `&Bytes`, return types and enum payloads.

## Evidence

- `tests/run/string_bytes_types.ae`, `bytes_string_split.ae`, `bytes_utf8.ae`
  and `bytes_nominal.ae` pass on legacy, `--pure` and `--interp`; the
  `fs_read_alias.ae` and `fs_read_bytes_value.ae` read faces still return the
  struct payload from `ByteReadResult`.
- `tests/ui/bytes_not_vec.ae` pins `Bytes` rejected where `Vec[u8]` is
  annotated; `tests/ui/bytes_not_string.ae` pins `Bytes` rejected where
  `String` is annotated.
- `cargo check --workspace --locked` green at the decision commit.

## Consequences

- `spec/bytes.md`, `spec/stdlib.md`, `spec/expressions.md`, `spec/semantics.md`
  and `docs/stabilization/breaking-changes.md` describe the nominal struct.
- The existing `bytes_*` / `fs_read_*` fixtures keep their recorded stdout;
  only the std implementation changed.
- Rollback: restore the compiler alias and the vector-typed std functions; no
  source-level migration would be needed because the public function names are
  unchanged.
