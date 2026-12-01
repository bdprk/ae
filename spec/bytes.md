# Bytes and strings (D2 / B5)

Status: 1.0 surface as implemented 2026-12-02.

- The language `string` is a byte container; character operations validate
  UTF-8 at their boundaries (C005). [R:bytes.string-text]
- `String` is the 1.0 spelling for the compiler's text type. `string` remains
  its runtime representation: a byte buffer whose character operations check
  UTF-8 at the boundary.
- `Bytes` is a compiler-recognized type name for the byte buffer. It denotes
  `Vec[u8]` — the native byte-buffer shape — and is a distinct compile-time
  type from `String`, so a `Bytes` value cannot be passed where text is
  expected (and vice versa) without an explicit conversion. This is a type
  alias, not a nominal newtype: `Bytes` and `Vec[u8]` are the same type, and
  every vector operation applies unchanged. [R:bytes.bytes-alias]
- `std/alloc/bytes.ae` provides the shared surface over that buffer:
  `bytes_new`, `bytes_from_text`, `bytes_from_i64_vec`, `bytes_length`,
  `bytes_is_empty`, `bytes_byte_at`, `bytes_slice`, `bytes_as_text`,
  `bytes_is_utf8` and `bytes_to_string`.
  `bytes_to_string` returns `ReadResult::Ok` only after whole-buffer UTF-8
  validation; invalid buffers return `ReadResult::Err("invalid UTF-8")`. [R:bytes.std-surface]
- `std/std/fs.ae` exposes `read_bytes`, UTF-8-validating `read_to_string`, and
  `read_bytes_value` (and the whole-file `read`) returning
  `ByteReadResult::Ok(Bytes)` / `Err(string)`. Owned struct enum payloads are
  supported for this shape (ADR-0250's type lane), so the byte result needs no
  payload-specific enum. [R:bytes.fs-surface]
- A nominal `Bytes` newtype and a validated `String` newtype — separate
  layouts and identities, with no implicit `Vec[u8]`/`string` interchange —
  remain 1.x work. [R:bytes.no-nominal]
