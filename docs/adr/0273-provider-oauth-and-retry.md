# ADR-0273: Provider OAuth, Failure Classification and Retry Context

- Status: Implemented
- Date: 2026-12-17
- Associated Milestone: agent provider runtime
- Related: `std/std/provider.ae`, `std/std/oauth.ae`

## Context

Provider streaming needs more than one request shape. Endpoints can return
401/403, 408, 429 or a transient 5xx before any SSE event arrives; OAuth
access tokens expire while refresh tokens rotate; a retry must reuse the
original model, prompt, tools and authentication without retaining views
into temporary request strings.

## Decision

`ProviderHttpSession` owns a complete `ProviderHttpRequest` value. Every
string in that value is copied or transferred as owned storage before the
session escapes the opening function. `provider_http_reopen` copies the
stored request into fresh locals before opening a new transport, avoiding
field moves through borrowed session state.

`provider_http_failure_kind` classifies cancelled, authentication,
rate-limit, transient, server, client, timeout, transport and protocol
failures. `provider_http_retryable` selects the recoverable classes.
`provider_http_retry_delay_ms` honors `Retry-After` in seconds and otherwise
uses capped exponential backoff. The caller schedules the delay in its event
loop; the module does not block a thread.

`provider_http_open_bearer` accepts OAuth access tokens as bearer
credentials. `std/std/oauth.ae` provides discovery document parsing, RFC 8628
device authorization and polling, refresh-token grants, expiry/skew checks
and refresh-token rotation merging.

## Verification

- `tests/run/provider_retry.ae` exercises a 503 response with
  `Retry-After: 2`, failure classification, request reopening with bearer
  authentication and a successful SSE retry.
- `tests/run/oauth_device.ae` exercises discovery, device authorization,
  form encoding, HTTP 400 `authorization_pending`, token parsing, expiry
  checks, refresh-token grant requests and rotation merging against a
  loopback HTTP server.
- Both fixtures pass default, legacy and pure C execution, strict
  `-Wall -Wextra -Werror` compilation and ASan/UBSan execution.

## Boundaries

Browser authorization, PKCE challenge generation, credential persistence and
an automatic sleeping retry loop remain caller responsibilities. The legacy
backend does not provide TLS transport; loopback HTTP fixtures cover both
backends.
