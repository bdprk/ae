# Stability attributes and feature gates (S1.D.1/D.2)

> Status 2026-12-02: `#[deprecated]`, `#[stable]` and `#[unstable]` are
> implemented and pinned. `#![feature(...)]` is deliberately not exposed in
> 1.0: no gated feature ships, so there is nothing a feature gate could turn
> on. Adding one later is additive: new syntax plus a channel check cannot
> change an accepted 1.0 program.

## `#[deprecated]`

- Spelling: the bare attribute before a function declaration:
  `#[deprecated] fn old_api(...) -> ... { ... }`.
- Effect: every *call* of that function prints one warning per name per
  compilation to stderr — `ae: warning: '<name>' is deprecated` — and the
  program still compiles and runs. A declaration that is never called is
  silent.
- Applies to function declarations only; an `extern "C"` declaration has no
  body and takes no stability attribute.
- Removing the attribute or the warning is a breaking change and needs an
  edition.

## `#[stable]` / `#[unstable]`

- `#[stable]` marks a function declaration as part of the 1.0 compatibility
  promise. It is declarative today: it changes no code generation and is the
  author's assertion that the signature and observable behavior are frozen.
- `#[unstable]` marks a function that may change. Every call site prints one
  warning per name: `ae: warning: '<name>' is unstable and outside the 1.0
  compatibility promise`. stdout and exit codes are unchanged.
- Both apply to function declarations. The attributes are append-only: adding
  `#[stable]` later is a promise; removing one is a breaking change.

## Feature gates (not part of 1.0)

- There is no `#![feature(...)]` syntax in the 1.0 grammar. The standard
  library ships two tiers only: stable functions and warned-unstable functions.
- If a gated feature is introduced in a 1.x release, it must be a new edition
  feature: `#![feature(name)]` at the top of a source file/crate, unknown
  features rejected with the known list, and stable-channel builds rejecting
  the attribute with `feature 'name' requires the nightly channel`. That
  syntax does not exist today and must not be inferred from this note.

## Why this shape

Stability needs an enforceable boundary, not a convention. `#[deprecated]`
lets an API keep working while its replacement wins; `#[stable]` and
`#[unstable]` make the compatibility promise visible at the declaration and
at every use. Feature gates are the escape hatch for work that is not ready
to promise; 1.0 does not need that escape hatch because every shipped public
surface is either stable or explicitly warned.
