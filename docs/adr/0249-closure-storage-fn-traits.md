# ADR-0249: Closure storage and `Fn` traits in 1.0

- Status: Implemented (Dual platform)
- Date: 2026-12-01
- Associated Milestone: S1 (language stabilization), P2.3 / M1.4.04

## Context

The P2.3 audit needed a 1.0 decision on closure storage: either freeze the
zero-storage rule or make capturing closures storable/returnable. The compiler
already implements the second model: a capturing closure passed to a generic
`F: Fn*` bound or returned as `-> impl Fn*` materializes as an anonymous
closure-environment struct (`__ae_closure_env_<id>`) that owns its captured
values. The open part was to treat that implementation as the frozen 1.0 rule
rather than leaving it as an unclassified prototype feature.

## Options

| Option | Pros | Cons | Resource Cost (Compile/Runtime/Memory/Disk) |
|---|---|---|---|
| Freeze the implemented environment-struct model | Matches the shipped compiler and both backends; no new ABI; user-visible rules already specified | Returning a closure that borrows a local frame is rejected (must own captures) | None beyond existing code |
| Remove storage, keep only direct calls | Smallest rule surface | Deletes a shipped, tested feature; rejects accepted programs | Negative (a breaking removal) |
| Boxed `dyn Fn` trait objects | More familiar to Rust users | New heap/lifetime/ABI surface; not implemented | High |

## Decision

The 1.0 closure model is the implemented closure-environment model:

1. A local closure called directly stays zero-cost (a function call with the
   captures spliced in as leading parameters).
2. A capturing closure passed to a generic `F: Fn(...) -> R` / `FnMut` /
   `FnOnce` bound, stored in a generic struct (`Runner[F]`), or returned as
   `-> impl Fn*` materializes an anonymous environment struct that owns its
   captured values. `FnMut` may mutate owned captures; `FnOnce` consumes them.
3. Returning a closure that borrows a local from the returning frame is
   rejected (`cannot return closure that borrows from the enclosing scope`);
   owned captures are the supported escape form.
4. `fn(..)` remains the `Copy` non-capturing callback type; capturing
   closures cannot coerce to it.
5. There is no `dyn Fn` trait-object type in 1.0 (generic `F`/`impl Fn*` is
   the storage form).

## Evidence

- `tests/run/first_class_closures.ae` exercises generic `Fn`/`FnMut`/`FnOnce`
  bounds, `Runner[F]` storage, and all three `-> impl Fn*` return forms; it
  passes byte-identically on the legacy and `--pure` backends (re-run at this
  decision).
- `tests/ui/closure_return_borrow_rejected.ae` pins the escaping-borrow
  rejection; `tests/run/closures.ae` and the `closure_*` UI snapshots pin the
  direct-call and capture rules.
- `cargo test --workspace --locked` green at the decision commit.

## Consequences

- `spec/closures.md` already describes this model; it is now the frozen 1.0
  rule, not a prototype description.
- `docs/stabilization/breaking-changes.md` B3 closes with M1.4.04 implemented;
  no migration is needed (the model only accepts programs, and the
  escaping-borrow rejection stays).
- Revisit criteria: a boxed/dyn closure type or a relaxed escaping rule needs
  a new ADR and an edition if the type surface changes.
