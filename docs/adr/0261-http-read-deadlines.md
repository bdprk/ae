# ADR-0261: HTTP body read deadlines

- Status: Implemented (plain TCP; TLS reads stay blocking)
- Date: 2026-12-14
- Associated Milestone: S1.B #8 (network reliability)

## Context

`http_stream` read the response head and body with blocking `recv`. A server
that accepts a request and then stalls — a hung upstream, a dropped CDN edge —
blocked the client indefinitely with no way to report what happened. The
network block's requirement is reliable streaming, which includes bounded
waiting.

## Decision

`HttpBody` carries a per-read deadline, `timeout_ms`, default 30000:

- The head read uses `tcp_recv_timeout(…, 30000)`; a timeout marks the body
  with `error = "timed out"` and `done`.
- Body reads go through `recv_chunk(limit, timeout_ms)`, which calls
  `tcp_recv_timeout` when a deadline is set and `tcp_recv` otherwise.
  `http_stream_set_timeout(body, ms)` adjusts it; 0 restores blocking.
- A timeout or an end of stream inside a chunk marks the body done and records
  `"timed out"` or the framing-specific close text.
- TLS reads call `tls_recv`, which has no deadline primitive; a TLS body is
  still bounded by the server or the connection.

The deadline is per read, not per request: a slow-but-alive server that keeps
sending at least one chunk per deadline never triggers it.

## Evidence

- A local server sends a complete head and 7 body bytes of a declared
  100-byte body, then sleeps for 3 seconds. A probe sets a 500 ms deadline,
  loops `http_stream_next`, and prints `7` (the received bytes) and
  `timed out` (the error), finishing in about half a second.
- The existing HTTP/HTTPS probes and the snapshot corpus still pass; the
  default 30-second deadline does not fire on them.

## Consequences

- A stalled or slow server turns into an observable error instead of a hang.
- Callers that need a total-request budget compute deadlines themselves; the
  stream does not accumulate elapsed time.
- TLS body reads remain blocking until `tls_recv` gains a deadline
  (OpenSSL/SChannel non-blocking reads), which is a separate slice.
- Revisit criteria: a request-level deadline and cancellation token would
  compose with this per-read deadline.