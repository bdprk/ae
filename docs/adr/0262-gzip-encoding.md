# ADR-0262: gzip encoding in the standard library

- Status: Implemented (fixed-Huffman literals; no LZ77 matcher)
- Date: 2026-12-14
- Associated Milestone: S1.B #8 (network bodies)

## Context

The standard library could decode gzip/zlib/deflate (ADR-0255) but not
produce them, so a client could not send a compressed request body and a tool
could not write a `.gz` file. The container is small once a DEFLATE encoder
exists, and a valid member only needs a correct bit stream and trailer.

## Decision

`std/std/gzip.ae` builds a gzip member (RFC 1952) over one fixed-Huffman
DEFLATE block (RFC 1951):

1. A `BitWriter` appends bits LSB-first within each byte; integers use that
   order and Huffman codes are written most-significant bit first, as the RFC
   requires.
2. Every input byte is emitted as a literal under the fixed tables
   (`0..143` → 8 bits `0x30+sym`, `144..255` → 9 bits `0x190+sym-144`), then
   the end-of-block symbol (7 zero bits).
3. The member header is the 10-byte constant (`1f 8b 08`, no flags, mtime 0,
   XFL 0, OS 255); the trailer carries the CRC-32 and ISIZE little-endian.
4. `gzip_encode(text)` and `gzip_encode_bytes(bytes)` return
   `GzipOut { data, ok, error }`.

No LZ77 matching: repeated text is emitted literally, so the size is roughly
the input plus the wrapper. The ratio improves once a hash-chain matcher
lands; the format is already final.

The trailer's CRC-32 loop is a local copy of the decoder's bitwise CRC because
the decoder's helper works on the decoded byte vector, not on the input bytes.

## Evidence

- `tests/run/gzip_encode.ae` (+ `.stdout`): encodes two texts, verifies the
  `1f 8b 08` header, and round-trips each through `inflate_gzip` — four `true`
  lines.
- Cross-implementation check: the encoded bytes for
  `interop check interop check\n` (48 bytes) decompress under Python's `gzip`
  module to exactly that text.

## Consequences

- HTTP clients can send `Content-Encoding: gzip` bodies; the decoder in the
  same standard library verifies them.
- The output is valid for any gzip consumer but not size-optimal; a compressor
  quality level does not exist yet.
- Revisit criteria: an LZ77 matcher plus dynamic Huffman tables would close
  the size gap; streaming (chunked) encoding would let large bodies avoid
  buffering.