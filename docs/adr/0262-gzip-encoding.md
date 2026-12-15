# ADR-0262: gzip encoding in the standard library

- Status: Implemented (fixed-Huffman blocks with a greedy LZ77 matcher)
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
2. A greedy LZ77 matcher keeps a 32 KiB window in a 16-bit hash table and a
   ring of previous positions. It follows at most 64 candidates per position,
   emits a length/distance pair for a match of at least three bytes, and emits
   a literal otherwise, all under the fixed literal/length and distance tables
   of RFC 1951 3.2.6.
3. The member header is the 10-byte constant (`1f 8b 08`, no flags, mtime 0,
   XFL 0, OS 255); the trailer carries the CRC-32 and ISIZE little-endian.
4. `gzip_encode(text)` and `gzip_encode_bytes(bytes)` return
   `GzipOut { data, ok, error }`.

The block closes with the end-of-block symbol. The matcher is bounded rather
than optimal: it does not build dynamic Huffman tables, does not use lazy
matching, and stops each hash chain after 64 candidates. Repeated input
therefore shrinks, while incompressible input stays close to its original
size.

The trailer's CRC-32 loop is a local copy of the decoder's bitwise CRC because
the decoder's helper works on the decoded byte vector, not on the input bytes.

## Evidence

- `tests/run/gzip_encode.ae` (+ `.stdout`): encodes two short texts and two
  repetitive inputs from 400 bytes to 8 KiB, verifies the `1f 8b 08` header,
  checks that the repetitive members are smaller than their input, and
  round-trips every member through `inflate_gzip` — eight `true` lines.
- Cross-implementation check: the encoded bytes for
  `interop check interop check\n` (48 bytes) and a mixed CJK/emoji string
  decompress under Python's `gzip` module to exactly those inputs.

## Consequences

- HTTP clients can send `Content-Encoding: gzip` bodies; the decoder in the
  same standard library verifies them.
- The output is valid for any gzip consumer and now shrinks repeated input;
  a compressor quality level still does not exist.
- Revisit criteria: an LZ77 matcher plus dynamic Huffman tables would close
  the size gap; streaming (chunked) encoding would let large bodies avoid
  buffering.
