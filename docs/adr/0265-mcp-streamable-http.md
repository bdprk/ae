# ADR-0265: Incremental MCP Streamable HTTP transport

- Status: Implemented (`std/std/mcp_http.ae`)
- Date: 2026-12-15
- Associated Milestone: S1.B #8 (agent integrations)

## Context

MCP servers can expose the Streamable HTTP transport: each JSON-RPC message is
an HTTP POST, the response may be either a JSON body or a `text/event-stream`
body, and the server may assign an `Mcp-Session-Id` that later requests must
send back. The std library already had an HTTP/HTTPS streaming body reader, an
SSE parser and JSON-RPC helpers, but no client that combined them into one
stateful MCP connection.

## Decision

`std/std/mcp_http.ae` provides one `McpHttpClient` value:

- `mcp_http_new(host, port, tls, target, authorization)` opens a client for one
  endpoint. The authorization string is inserted verbatim as the header value.
- Every request is one POST with
  `Accept: application/json, text/event-stream`.
- `mcp_http_open_request` and `mcp_http_open_listen` expose a streaming
  `McpHttpStream`; `mcp_http_stream_next` returns one complete SSE event or
  transport/status text without waiting for the complete response body.
- The buffered `mcp_http_send`, `mcp_http_send_cancel` and
  `mcp_http_send_cancel_timeout` APIs remain convenience layers over the same
  stream. They select the JSON-RPC message whose numeric or string `id` matches
  the request and keep the raw response for inspection.
- `Mcp-Session-Id` is captured from a response header and sent on every later
  request and notification. `Mcp-Protocol-Version` is configurable.
- `Last-Event-ID` is captured from SSE events and can be set explicitly for a
  reconnect or persistent listener.
- The long-lived listener sends an empty GET with
  `Accept: text/event-stream`. It can receive unsolicited server requests and
  notifications, not only responses to locally issued POSTs.
- `mcp_http_initialize` sends protocol version `2025-06-18` by default,
  follows a successful reply with `notifications/initialized`, and exposes
  `mcp_http_set_protocol_version` for a different negotiated version.
- `mcp_http_list_tools` and `mcp_http_call_tool` cover the initial tool
  workflow. Accessors expose status, content type, selected JSON text, raw
  body, transport error and parsed JSON result/error nodes.

Plain TCP and pure-backend TLS both use the existing streaming request layer.
The legacy runtime has no TLS transport, so TLS MCP requests use the pure
backend.

## Evidence

- `tests/run/mcp_http.ae` starts a local TCP server, answers one POST with
  `text/event-stream`, assigns `Mcp-Session-Id: sess-1`, and returns a
  JSON-RPC `tools/list` result. The client prints status 200, the session id,
  a successful reply, two tools and the first tool name.
- `tests/run/mcp_http_cancel.ae` triggers a cancellation token before opening
  the request stream and verifies the transport returns `cancelled` without
  issuing a blocking read.

## Consequences

- A caller can drive a stateful MCP endpoint with one value and ordinary
  request/response calls.
- Session identity is explicit in the client value, so two endpoints do not
  share hidden global state.
- The response remains inspectable after SSE extraction; malformed or
  transport-failed replies do not silently become empty JSON.

## Boundaries

- Reconnect and retry policy remain caller-owned. The client preserves
  `Last-Event-ID`, but it does not automatically reissue a broken GET stream.
- The incremental API returns one event per call. It has no background reader
  callback; a UI or agent loop polls it together with cancellation and other
  readiness sources.
- A JSON-RPC `error` object is application data. `mcp_http_reply_ok` reports
  HTTP/transport success, not whether the RPC result is semantically
  successful.
- OAuth discovery, token refresh and retry policy are caller responsibilities.
