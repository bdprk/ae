# Bytes and strings (D2 / B5)

Status: 1.0 surface as implemented 2026-12-01.

- The language `string` is a byte container; character operations validate
  UTF-8 at their boundaries (C005).
- `std/alloc/bytes.ae` defines `Bytes` over a native `Vec[u8]`:
  `bytes_new`, `bytes_from_text`, `bytes_from_i64_vec`, `length`, `is_empty`,
  `byte_at`, `slice_bytes`, `as_text`, `bytes_is_utf8` and `bytes_to_string`.
  `bytes_to_string` returns `ReadResult::Ok` only after whole-buffer UTF-8
  validation; invalid buffers return `ReadResult::Err("invalid UTF-8")`.
- `std/std/fs.ae` exposes `read_bytes`, UTF-8-validating `read_to_string`, and
  `read_bytes_value` (and the whole-file `read`) returning `ByteReadResult::Ok(Bytes)` / `Err(string)`.
  Owned struct enum payloads are supported for this shape (ADR-0250's type
  lane), so the byte result needs no payload-specific enum.
- `String` is accepted as the 1.0 spelling for the builtin `string`; `Bytes` is a std value type over `Vec[u8]`. A distinct validated `String` type remains a 1.x addition.
