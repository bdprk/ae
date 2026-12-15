# ADR-0264: String errors convert to `ErrorContext` during `?`

- Status: Implemented (legacy and pure C backends, interpreter)
- Date: 2026-12-15
- Associated Milestone: error chaining and agent-facing std integration

## Context

`?` required the propagated enum and the enclosing return type to be the same
enum. That made a `Result[T, string]` leaf composable only with functions that
also returned a string error. A higher layer that returned
`Result[T, ErrorContext]` had to unpack every leaf result with `match`, rebuild
the structured error, and return it. The standard library already defines
`ErrorContext { code, message, context }` and formats it as
`[code] context: message`, so the common two-level case had an obvious target.

## Decision

`?` keeps the same-type path and adds one conversion edge:

- Source: `Result[T, string]` (including the preset `*Result` aliases).
- Target: `Result[T, ErrorContext]` from `std/core/error.ae`.
- The `Ok` payload shape must still match.
- The target error is `ErrorContext { code: 0, message: <source text>,
  context: <current function name> }`.
- An inherent method uses `Type::method`; a trait impl uses `Trait::method`.
  A missing function name falls back to `propagation`.

The source enum is forfeited after its string payload moves into the new
`ErrorContext`, so the error path releases every value exactly once.
`Ok` values use the existing propagation path unchanged. Any other error-type
pair, including conversions between two unrelated structured errors, is
rejected with E0210; callers write an explicit `match` and conversion.

## Evidence

- `tests/run/result_error_chain.ae` returns
  `Result[i64, ErrorContext]` from `load`, propagates
  `parse_value(raw)?` from `Result[i64, string]`, and formats the failure as
  `[0] load: bad input`.
- The compiler, CFG/MIR lowerers, interpreter and C emitter share the
  `ErrorContextFromString` propagation target, so all routes carry the same
  context and ownership behavior.

## Consequences

- A structured layer can use string-based leaf APIs without repeating the same
  `match` at every call.
- The numeric code is intentionally the neutral value 0. A leaf that carries a
  real code must construct `ErrorContext` itself before propagating.
- The context is the function name, not a runtime call stack. There is no
  allocation growth per frame and no hidden stack capture.

## Boundaries

- This is not a general `From`/`Into` mechanism.
- `Option`, non-string error payloads, and mismatched `Ok` payloads keep their
  existing propagation rules.
- `?` remains statement-tail only and remains illegal in `main`.
- Changing the context label therefore changes only the message text, not the
  error code or control flow.
