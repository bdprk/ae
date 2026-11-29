# Handoff — expand track, 2026-11-29

Branch: `agent/expand` · worktree: `worktrees/expand` (sibling of the primary checkout)
Base: `716b1c51` (`main`, the closing tip of the previous window)

## What this branch adds

Four commits, all pure-stdlib or fixture work over existing builtins — no compiler
intrinsic, no runtime unit, no change to the checking rules:

1. `feat(std): parse_float and number-formatting helpers` — `std/core/parse.ae`
   (`parse_float`, `parse_float_or`) and `std/core/fmt.ae` (alignment, zero
   padding, radix, fixed decimals, thousands, percent).
2. `feat(std): HTTP/1.1 client and server over native TCP` — `std/net/http.ae`:
   request/response parsing with a lower-cased header map, Content-Length,
   chunked and close framing, `get`/`post`/`request`, server-side
   `read_request`/`respond`/`accept_request`.
3. `feat(std): JSON, CSV and UTC time helpers` — `std/core/json.ae` (validate,
   escape, quote, field, object, array, number), `std/core/csv.ae` (RFC 4180
   split/format/join/records), `std/core/timefmt.ae` (date, clock, datetime,
   ISO, duration).
4. `test(net): deterministic fragmenting peer; mark M4.4.04/M4.4.06` — plus
   `TcpStream::recv_exact`.

## Evidence

- Pure corpus gate: **237/237** fixtures byte-identical between the legacy and
  pure backends after commits 1–3 and again after the fragmentation fixture.
- Every new fixture was also run by hand on `--pure` and compared byte for byte.
- Dates in `timefmt_helpers.ae` were checked against `date -u` (epoch, leap day
  2000-02-29, negative epoch -1 s, 2025-12-01).
- HTTP fixtures run over loopback on an ephemeral port, three repetitions each,
  stable output.

## Checklist movement

- M4.4.04 partial I/O — done (fragmenting peer + `recv_exact`).
- M4.4.05 deadlines — done (independent completion source, one outcome, socket
  reusable).
- M4.4.06 blocking pool — done (recorded evidence from slice 141).
- M4.4.07 backpressure — partial: recovery pinned by a 256 KiB slow-peer
  transfer; the queued-byte bound has no language surface.

## Compiler/runtime defects found while writing the std layer (for the fixer)

1. `to_string(owned_string)` lowers to `s + ""`, which **moves** the operand but
   is not diagnosed on the legacy route; a later read then reads freed memory
   (observed as a one-off corrupted header value, and as a pure-route borrowck
   error `use of moved place`). Workaround used in std: `slice(s, 0, len(s))`.
2. A `&mut` parameter forwarded as `f(r)` instead of `f(&mut r)` generates
   invalid C (`incompatible type for argument`) rather than a diagnostic.
3. Moving a struct field into an enum payload (`IntResult::Err(head.error)`) is
   accepted and produces a dangling payload plus a double free; copying with
   `slice` avoids it.
4. `s += f(x)` where `f` takes a borrowed parameter is rejected on the resolved
   route with the opaque "this function's body is not on the resolved route yet"
   message; binding the call to a temp works.

## Next candidates (ordered by usability impact)

1. TLS or at least an HTTP client that speaks to real hosts (today: plaintext
   only), then keep-alive.
2. A send-queue/backpressure surface (`SO_SNDBUF`, bytes queued) to close
   M4.4.07's bounded half.
3. The epoll/IOCP adapter (M4.4.01–03) — the largest remaining network block.
4. Registry integrity (M3.3.07) and the LLVM/Cranelift backends (M5), which are
   untouched by this branch.
