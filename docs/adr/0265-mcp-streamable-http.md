# ADR-0265: MCP Streamable HTTP client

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
- Every `mcp_http_send` is one POST with
  `Accept: application/json, text/event-stream`.
- A JSON response is returned as-is. For an SSE response, the client parses
  events and selects the JSON-RPC message whose `id` matches the request; if
  none matches, it returns the first non-empty event data.
- `Mcp-Session-Id` is captured from a response header and sent on every later
  request and notification.
- `mcp_http_initialize` sends protocol version `2025-06-18` by default,
  follows a successful reply with `notifications/initialized`, and exposes
  `mcp_http_set_protocol_version` for a different negotiated version.
- `mcp_http_list_tools` and `mcp_http_call_tool` cover the initial tool
  workflow. Accessors expose status, content type, selected JSON text, raw
  body, transport error and parsed JSON result/error nodes.

Plain TCP and pure-backend TLS both use the existing streaming request layer;
the client buffers the complete response before returning it. The legacy
runtime has no TLS transport, so TLS MCP requests use the pure backend.

## Evidence

- `tests/run/mcp_http.ae` starts a local TCP server, answers one POST with
  `text/event-stream`, assigns `Mcp-Session-Id: sess-1`, and returns a
  JSON-RPC `tools/list` result. The client prints status 200, the session id,
  a successful reply, two tools and the first tool name.

## Consequences

- A caller can drive a stateful MCP endpoint with one value and ordinary
  request/response calls.
- Session identity is explicit in the client value, so two endpoints do not
  share hidden global state.
- The response remains inspectable after SSE extraction; malformed or
  transport-failed replies do not silently become empty JSON.

## Boundaries

- This is a request/response Streamable HTTP client, not a persistent event
  stream. It does not keep a GET SSE channel open, resume with
  `Last-Event-ID`, or receive unsolicited server messages.
- SSE bodies are buffered until the response ends; there is no incremental
  callback API.
- A JSON-RPC `error` object is application data. `mcp_http_reply_ok` reports
  HTTP/transport success, not whether the RPC result is semantically
  successful.
- OAuth discovery, token refresh, retry policy and reconnect logic are caller
  responsibilities.
