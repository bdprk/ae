# ADR-0257: HTTP/1.1 keep-alive sessions

- Status: Implemented
- Date: 2026-12-14
- Associated Milestone: S1.B #8 (network)

## Context

Every plain and TLS HTTP call in the standard library opened a connection,
sent one request, read one response and closed. A JSON API polled in a loop
paid a TCP (and TLS) handshake per call, and `Connection: close` was sent on
every request. The streaming reader (`http_stream.ae`) already framed bodies
incrementally, but its `HttpBody` owns one response and has no way to hand the
socket back for the next request.

## Options

| Option | Pros | Cons | Resource Cost |
|---|---|---|---|
| A. Session struct owning the socket handle and a pull buffer | One connection for many requests; exact framing under the session's control | Re-implements the framing loop (about 300 lines) | none |
| B. Reuse `HttpBody` across requests | No duplicate framing | `HttpBody` owns the stream and closes TLS on drop; moving the socket out of it is unsafe across the Drop impl | refactor of http_stream and its callers |
| C. A caller-owned pool keyed by host:port | Automatic reuse without a process-wide map; eviction is explicit | Callers share one pool value; concurrent use needs one pool per thread | none |

## Decision

**Option A**, `std/net/http_keepalive.ae`. `HttpSession` owns a socket handle
(TCP or TLS, selected by a flag), a host string for the `Host` header, the last
response head and a pull buffer. The API is:

- `http_session_open` / `https_session_open` dial and take ownership of the
  handle from the wrapper (`stream.handle = 0` before its `Drop` runs).
- `http_session_request` sends the request line, `Host`, optional
  `Content-Length`, caller headers and body, then reads the head. It picks the
  framing: `Content-Length` → counted reads, `Transfer-Encoding: chunked` →
  a size/data/trailer state machine, otherwise close-delimited. Reuse is
  granted for the first two when `Connection: close` is absent.
- `http_session_read` yields body pieces; `http_session_read_all` buffers and
  then applies the shared `Content-Encoding` decoder.
- `http_session_close` releases the handle; `Drop` does the same.
- `http_session_adopt` restores a detached handle with its key, and
  `http_session_detach` moves the handle out without closing it; both exist
  for the pool.

`std/net/http_pool.ae` adds the caller-owned Option C layer:

- `http_pool_new(max_idle)` bounds the idle set; `http_pool_acquire` matches
  `host`, `port` and TLS, detaching the oldest matching slot, and opens a new
  connection when none matches.
- `http_pool_release` parks a detached reusable handle; a full pool closes and
  reuses slot 0. Non-reusable sessions never enter the pool.
- `http_pool_request` combines acquire, request, body read and release, and
  retries one failed request on a fresh connection so a server-side keep-alive
  timeout does not surface as a caller error.
- Slots are parallel key/handle arrays: clearing a slot writes zero into its
  handle instead of removing an element, so owned strings and sockets never
  move between slots.

Reads use `tcp_recv_timeout` (a 30-second wait turns into a framing error) or
`tls_recv` for TLS. Header lookup reuses `encoding_is` from the content
encoding module for case-insensitive names, so the HTTP layer keeps one
comparison rule.

## Evidence

- A local HTTP/1.1 server counts accepted connections. A probe sends four
  requests on one `HttpSession` — a Content-Length body, a second one, a
  chunked body, and a `/count` endpoint — and prints
  `200 first response body true 200 second response body 200 chunked body! 200 1`.
  The final `1` is the server's own connection counter: every request used the
  same connection.
- The run was on the eva server with `ae run` against the Python server on
  127.0.0.1.
- `tests/run/http_pool.ae` makes two requests through one pool. The local
  server accepts one connection, serves both requests on it, and prints `2`;
  the client prints `200 one true 1 200 two true 1 2 0`.

## Consequences

- Callers that make more than one request to a host use `http_session_*`;
  one-shot helpers keep their current shape.
- Callers that want automatic reuse hold one `HttpPool`; the pool is a value,
  not a global, so its lifetime and thread affinity are explicit.
- A session is single-threaded by construction (the handle and buffer are
  mutable state); concurrent requests need separate sessions.
- A close-delimited response (no length, no chunking, HTTP/1.0) ends the
  session; the next request fails with `session closed` rather than silently
  reconnecting.
- The response head is kept verbatim, so a caller can inspect headers that the
  framing logic ignores.
- Revisit criteria: when an event loop lands, a session can expose its socket
  for readiness multiplexing instead of blocking per read.
