# Known issues (S4.5)

> Status audit as of 2026-12-04 (reclassified after the 1.0-plan audit). P0/P1
> entries that affect the documented 1.0 surface stay open 1.0 gates; only
> evidence-only work is 1.x. The 1.0 gates are the 1.0 plan's Phase 0–7 exit
> conditions, not a checkbox count. The std-surface findings are in
> `docs/stabilization/std-api-review.md`.

| Id | Priority | Finding | Status |
|---|---|---|---|
| F1 | P0 | Hard Rule 1 violation: hardcoded containers (`Vec`/`StrVec`/`VecF`/`Map`/`MapF`) and 9 monomorphic result enums; only `i64`/`f64`/`bool` scalars at the time | **1.0 gate (reopened 2026-12-04).** The documented `Vec[T]`/`Map[K,V]`/`Result[T,E]` surface still rests on the per-family `Type::Vec/StrVec/VecF/Map/MapF` and preset result enums internally; `std/alloc/map.ae` is a `Counter` wrapper, not `Map[K,V]`. Removing the hardcoding is the plan's Phase 2 / 1.0 blocker (L2/S1). |
| F2 | P0 | 8 uncleaned `thread_local!` global registries | **Fixed.** Zero non-test `thread_local!` occurrences in `crates/` and `src/`; compilation state lives in `CompileContext` (P0.2). |
| F3 | P0 | Dual-route frontend: `parser.rs` ≈4.7k LOC hosting the legacy token parser and the resolved route | **Resolved for the accepted corpus (2026-12-04; rerun 2026-12-07).** `route_report.py --details`: 420 programs checked, **0 route fallbacks**, 0 typed fallbacks; `parser.rs` is 462 lines and the legacy token body parser is gone (`AE_DENY_LEGACY_ROUTE=1` ratchet green). Further helper deletion is cleanup, not a 1.0 blocker. |
| F4 | P0 | MIR shadowed by AST `Statement` in codegen; borrowck is a post-hoc CFG overlay | **1.0 gate (reopened 2026-12-04).** ADR-0243 is still Proposed and two move/borrow implementations coexist; the plan's Phase 3 requires `ae-mir::borrowck` as the only authority and a pure-MIR body with no AST `Statement` shadow. This is the ownership guarantee users code against, not backend architecture. |
| F5 | P0 | Concurrency runtime leaks/polls: `ae_shared` never frees, `ae_mutex` leaks Win32 handles, `chan_select` polls, POSIX 1:1 threads | **Partially fixed (2026-12-09).** `ae_shared` is process-lifetime with an atexit registry cleanup (bounded memory at exit, no use-after-free); `ae_mutex` is refcounted — the last `ae_mutex_release` closes the Win32 kernel handle (no handle leak on a long-lived server), and the guard's scope-exit release drops its reference. Spawn-captured mutex handles take a reference at the ctx store and release it via the slot's `release` fn pointer at `wait`. Call-argument mutex copies are paired (`ae_mutex_copy` + `ae_mutex_release`). `chan_select` no longer polls: it blocks on each arm's condition variable and a per-send/close wake registry wakes all select waiters (100 select rounds ~27x faster than the old 1ms poll loop). Remaining: POSIX tasks are 1:1 OS threads. |
| F6 | P1 | Empty `std/alloc` stubs and disconnected std records | **1.0 gate (reopened 2026-12-04).** `std/alloc` has no `Vec[T]`/`String` implementation (`vec.ae`/`string.ae` are records; `map.ae` is a `Counter`); `Box`/`Rc` are unstable with no implicit `Drop`/owned read-back. A real `std/alloc` is the plan's Phase 4 / 1.0 requirement (S1/S4), not cleanup. |
| F7 | P1 | Ledger status inflation via "designed-out" clauses | **1.x (process/documentation).** The authoritative 1.0 list is `docs/stabilization/breaking-changes.md`, reconciled by this audit; prototype-done items with narrowed semantics keep `[1.0-gap: …]` markers. No user program changes. |
| F8 | P1 | CI/evidence hygiene: missing layering/commit-id/clippy steps, stale benchmark binaries | **1.x (evidence-only).** CI runs `std_layering.py`, `check_conformance.py`, clippy `-D warnings`, interpreter and parser parity; benchmark binaries are gitignored. The remaining `benchmarks_real/` report is evidence work, which ADR-0248 places in 1.x. |
| F9 | P2 | Monolithic `lsp.rs`/`interp.rs`; text-heuristic LSP fallbacks | **Partially fixed.** LSP hover/definition/rename/completion are def-table based (33 LSP tests); syntax-error completion fallback remains (P6.5). |

## Policy

- A P0/P1 entry may only be marked fixed with named evidence (test/commit);
  the table is re-audited at every checklist refresh.
- P0/P1 entries that change the user-visible surface remain 1.0 exit gates.
  Entries labeled `1.x` have only implementation, evidence or documentation
  work left; the rationale names the ADR-0248 rule.
- 1.0 exit gate: no open user-visible P0/P1; any remaining P2 has a named
  1.x owner.
