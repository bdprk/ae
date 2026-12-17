# ADR-0272: Provider protocol normalization

- Status: Implemented in the standard library
- Date: 2026-12-17
- Associated Milestone: Pi-compatible provider adapter

## Context

A Pi-class coding agent must drive several model providers whose request bodies
and streaming events differ substantially. OpenAI Chat Completions and
Responses both use SSE but expose different delta and tool-call event names;
Anthropic uses named Messages events with separate text and JSON deltas; Gemini
uses SSE-delivered `generateContent` objects with candidate parts and
`usageMetadata`. Agent code should not branch on those wire formats.

## Decision

`std/std/provider.ae` defines one protocol vocabulary and one event vocabulary:

- `ProviderProtocol` selects OpenAI Chat, OpenAI Responses, Anthropic Messages
  or Gemini `generateContent`.
- `ProviderEventKind` identifies `text_delta`, `tool_start`, `tool_delta`,
  `tool_end`, `usage`, `done` and `error`.
- `ProviderEvent` carries the protocol name, text, tool index/id/name,
  accumulated arguments, token counts, stop reason and error text.
- `ProviderStream` owns the incremental SSE parser and tool-call state.

The module provides request builders for all four protocols, default hosts and
request targets, an accessor surface for normalized events, and
`provider_stream_feed`/`provider_stream_finish` for arbitrary transport chunks.
Tool state is stored as JSON-encoded strings and updated by rebuilding the
state vector; this keeps the adapter compatible with the language's current
indexed-place restrictions and makes ownership of each tool record explicit.

## Evidence

- `tests/run/provider_openai_chat.ae` covers request JSON, split SSE chunks,
  text deltas, tool-call start/delta/end, usage, completion and error.
- `tests/run/provider_openai_responses.ae` covers the Responses event names,
  function-call item lifecycle and nested `response.failed` errors.
- `tests/run/provider_anthropic.ae` covers message start usage, text deltas,
  tool-use JSON deltas, message deltas and message stop.
- `tests/run/provider_gemini.ae` covers content parts, function calls,
  `usageMetadata`, finish reasons and the EOF-driven completion path.
- All four fixtures match their `.stdout` in default and legacy modes and
  through `emit-pure-c` compiled with
  `gcc -std=c11 -Wall -Wextra -Werror`.

## Consequences

- Agent code consumes one stable event model while provider-specific request
  shapes remain isolated in small builders.
- The parser accepts arbitrary transport chunk splits, so an HTTP/TLS body
  reader can feed it directly without line-buffering the whole response.
- Tool arguments are accumulated in one place and re-emitted as a complete
  value on `tool_end`, while `tool_delta` preserves the wire-level fragments.
- Provider-specific non-text content, retries, authentication, OAuth discovery,
  provider-side cancellation and real network requests are outside this
  adapter. Callers compose those concerns around the builders and stream.
- The current interpreter cannot execute the embedded SSE parser's mutable
  nested field borrow; compiled legacy and pure C backends are the verified
  execution paths for this module.
