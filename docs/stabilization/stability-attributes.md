# Stability attributes and feature gates (S1.D.1/D.2)

> Status 2026-12-01: `#[deprecated]` implemented; `#[stable]` / `#[unstable]`
> and `#![feature(...)]` are designed, not implemented.

## `#[deprecated]` (implemented)

- Spelling: the bare attribute before a function declaration:
  `#[deprecated] fn old_api(...) -> ... { ... }`.
- Effect: every *call* of that function prints one warning per name per
  compilation to stderr — `ae: warning: '<name>' is deprecated` — and the
  program still compiles and runs. A declaration that is never called is
  silent. The warning does not change exit codes or stdout, so snapshots and
  scripts are unaffected.
- Applies to: function declarations only (a diagnostic otherwise). The
  attribute does not apply to `extern "C"` declarations, which have no body.
- Pinned by `deprecated_functions_warn_once_at_the_call_site` on legacy and
  `--pure`.
- Removal policy: `#[deprecated]` is permanent surface; removing it from a
  declaration or removing the warning is a breaking change and needs an
  edition.

## `#[stable]` / `#[unstable]` (planned, S1.D.1)

- `#[stable(since = "2026")]` marks a declaration as part of the 1.0 surface.
- `#[unstable(feature = "xxx")]` marks a declaration that may change; a use
  requires `#![feature(xxx)]` in the crate root.
- The compiler tracks two channels: **nightly** (from `main`) accepts
  `#![feature(...)]`; **stable** (release tags) rejects it with a diagnostic
  naming the feature and the channel rule.

## Feature gates (planned, S1.D.2)

- Inner attribute `#![feature(name)]` at the top of a source file/crate.
- Unknown feature → error listing the known feature names.
- Stable channel → error: `feature 'name' requires the nightly channel`.
- Gates list is maintained in `docs/stabilization/feature-gates.md` once the
  first gated feature lands.

## Why this shape

The Roadmap (S1.D) needs a mechanism where "not yet stable" is enforceable
rather than a convention. `#[deprecated]` is the first half (warn without
breaking); the stable/unstable tags plus the channel check are the second
(deny without freezing). Both are append-only: adding a `#[stable]` tag later
is a promise, removing one is a breaking change with an edition.


## Implemented (2026-12-01, S1.D.2 first rung)

- `#[stable]` is accepted on function declarations and declares the item
  inside the 1.0 compatibility promise. It is currently declarative (no
  codegen change).
- `#[unstable]` is accepted and every call site prints one warning per name:
  `ae: warning: '<name>' is unstable and outside the 1.0 compatibility promise`.
  The warning does not change stdout or exit codes.
- `stable_and_unstable_attributes_are_accepted` in `tests/execution.rs` pins
  both attributes and the once-per-name warning through `ae check`.
