# ADR-0264: Error conversion during `?`

- Status: Implemented (legacy and pure C backends, interpreter)
- Date: 2026-12-15
- Associated Milestone: error chaining and agent-facing std integration

## Context

`?` required the propagated enum and the enclosing return type to use the same
error type. That made every leaf with a local error representation require an
explicit `match`, rebuilt error value and return at each module boundary. A
higher layer returning `Result[T, ErrorContext]` could not propagate a
`Result[T, string]`, and applications with their own I/O and protocol errors
repeated the same adapter in every caller.

## Decision

`?` keeps the same-type path and accepts a conversion when the enclosing
function has the same `Ok` payload shape and a compatible error conversion:

- A target error type can provide `TargetError::from(source_error) -> TargetError`
  as an inherent associated function or through a `From` trait implementation.
  The compiler checks that the single parameter is the source error type and
  the result is the target error type.
- `Result[T, string]` also converts to `Result[T, ErrorContext]` when
  `ErrorContext` is the standard three-field type. It stores code 0, the source
  message and the current function name; an inherent method uses `Type::method`,
  a trait impl uses `Trait::method`, and a missing name falls back to
  `propagation`.

The source enum is forfeited after its error payload moves into the conversion,
so the error path releases every value exactly once. `Ok` values use the
existing propagation path unchanged. Error types without a matching conversion
are rejected with E0210.

## Evidence

- `tests/run/result_error_chain.ae` returns
  `Result[i64, ErrorContext]` from `load`, propagates
  `parse_value(raw)?` from `Result[i64, string]`, and formats the failure as
  `[0] load: bad input`.
- `tests/run/propagate_from.ae` converts `IoErr` into `AppErr` through
  `AppErr::from`, propagates the converted error and verifies both code and
  contextual message.
- The compiler, CFG/MIR lowerers, interpreter and C emitter share the
  `PropagationTarget`, so explicit conversions and the built-in string-to-
  `ErrorContext` edge carry the same ownership behavior on every route.

## Consequences

- Modules can define an explicit adapter at their boundary and propagate leaf
  errors without repeating the same `match` at every call.
- The numeric code is intentionally the neutral value 0. A leaf that carries a
  real code must construct `ErrorContext` itself before propagating.
- The context is the function name, not a runtime call stack. There is no
  allocation growth per frame and no hidden stack capture.

## Boundaries

- This is a conversion selected by `?`, not implicit conversion in ordinary
  expressions, assignments or function calls.
- `Option` and mismatched `Ok` payloads keep their existing propagation rules.
- `?` remains statement-tail only and remains illegal in `main`.
- A conversion must return the target error type and accept the complete source
  error value; it cannot borrow, capture context from the caller or produce a
  different `Ok` payload.
