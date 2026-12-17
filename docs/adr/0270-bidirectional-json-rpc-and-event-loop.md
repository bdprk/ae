# ADR-0270: Bidirectional JSON-RPC, MCP sessions and cooperative event loop

- Status: Implemented in the standard library and pure process runtime
- Date: 2026-12-17
- Associated Milestone: Pi-class protocol and concurrency foundation

## Context

JSON-RPC helpers originally treated messages as independent request/response
strings. MCP requires more than that: a peer may send notifications and
requests while responses are still pending; numeric and string identifiers
must not alias; newline-delimited transports split messages across reads; an
oversized line must be rejected without losing framing; Streamable HTTP may
return SSE incrementally or keep a GET event stream open; and a TUI must poll
timers, network readiness and child-process output against one cancellation
token.

## Decision

### JSON-RPC framing and routing

`std/std/json_rpc.ae` validates requests, responses, notifications, errors and
batches, preserving numeric versus string identifier types. It adds:

- `JsonRpcLineDecoder`, which splits CRLF/LF-delimited messages across
  arbitrary chunks, accepts a final unterminated line, enforces a caller
  supplied byte limit and reports overflow before resynchronizing at the next
  line boundary.
- `JsonRpcInbox`, which records expected numeric or string identifiers and
  routes each complete message into matched responses, peer notifications,
  peer requests, or invalid/unsolicited messages.
- response constructors for numeric, string and null identifiers.

### MCP server and HTTP transport

`std/std/mcp_server.ae` layers a stateful MCP line session over that decoder
and inbox. It dispatches batches and notifications, implements `initialize`,
`ping`, `tools/list` and tool-call reply helpers, and lets the server originate
requests while matching later client responses by identifier.

`std/std/mcp_http.ae` opens POST and GET requests as `McpHttpStream` values.
The caller can consume one event at a time, inspect status/headers/session
state, pass a `Cancel` token and enforce a monotonic deadline. The client
retains `Mcp-Session-Id` and `Last-Event-ID`; buffered request helpers remain
available over the same implementation.

### Cooperative event loop

`std/std/event_loop.ae` stores caller ids for TCP, TLS and child-process
stdout/stderr sources plus monotonic timers. Each poll:

1. returns immediately for a triggered cancellation token;
2. consumes one expired timer;
3. probes registered sources non-blockingly and returns the first ready or
   closed source;
4. waits in short bounded slices until the caller deadline or the next timer.

Removal clears a slot without shifting other ids, and later registration reuses
that slot. The loop is single-threaded and cooperative; worker threads remain
the source of concurrent I/O.

## Evidence

- `tests/run/json_rpc_stream.ae` covers validation, batch handling, split and
  oversized lines, typed inbox routing and numeric/string identifier
  separation.
- `tests/run/mcp_server_stream.ae` covers batch dispatch, notifications,
  server-initiated requests, response matching and oversized-line recovery.
- `tests/run/mcp_http.ae` and `tests/run/mcp_http_cancel.ae` cover buffered SSE
  extraction, session ids and cancellation.
- `tests/run/event_loop.ae`, `tests/run/event_loop_tcp.ae` and the Pi agent
  core fixture cover timer, process and TCP readiness through the event loop.

## Consequences

- One decoder and inbox vocabulary serves stdio MCP, HTTP/SSE MCP and
  application-specific JSON-RPC peers.
- A long-lived MCP session can receive peer requests instead of acting only as
  a client.
- UI and agent code can combine cancellation, timers and heterogeneous
  readiness sources without one blocking wait hiding another source.

## Boundaries

- The event loop probes registered sources sequentially and waits on at most
  one source per slice. It is not an epoll/kqueue/IOCP reactor and does not
  provide fairness or throughput guarantees for thousands of sockets.
- Terminal input, `HttpBody` and in-memory channels are not registered source
  kinds. Callers integrate them around `event_loop_poll` or through their
  readiness adapters.
- `JsonRpcLineDecoder` handles one JSON value per line; JSON-RPC messages are
  not framed by Content-Length in this layer.
- The MCP HTTP client does not automatically reconnect, retry, discover OAuth
  metadata or refresh tokens.
