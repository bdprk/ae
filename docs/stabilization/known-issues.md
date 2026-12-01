# Known issues (S4.5)

> Status audit as of 2026-12-02. P0/P1 entries that describe user-visible
> behavior stay open 1.0 gates; entries whose remaining work is
> implementation- or evidence-only are marked `1.x` with the ADR-0248
> rationale and stay tracked in `docs/stabilization/breaking-changes.md`.
> The std-surface findings are in `docs/stabilization/std-api-review.md`.

| Id | Priority | Finding | Status |
|---|---|---|---|
| F1 | P0 | Hard Rule 1 violation: hardcoded containers (`Vec`/`StrVec`/`VecF`/`Map`/`MapF`) and 9 monomorphic result enums; only `i64`/`f64`/`bool` scalars at the time | **Open (partially improved; user-visible).** Generic `vec[T]`/`map[K,V]`/`Option[T]`/`Result[T,E]` and user `Drop`/`Copy` have landed, and `MapKind` now covers string keys and i64/f64/string values; the `Vec[T]`/`Map[K,V]` 1.0 spellings are pinned by B1. Remaining: the prelude result-enum families and the residual `MapKind` monomorphization are compiler-internal and therefore 1.x; their public family names must stay as aliases (std-api-review SA-2/SA-7). |
| F2 | P0 | 8 uncleaned `thread_local!` global registries | **Fixed.** Zero non-test `thread_local!` occurrences in `crates/` and `src/`; compilation state lives in `CompileContext` (P0.2). |
| F3 | P0 | Dual-route frontend: `parser.rs` ≈4.7k LOC hosting the legacy token parser and the resolved route | **1.x (reclassified at S4.3, implementation-only).** The resolved route is the only accepted route (`AE_DENY_LEGACY_ROUTE=1` ratchet); deleting the legacy parser cannot change an accepted program, diagnostic text or exit code. Tracked as P1.4 per ADR-0248 D1. |
| F4 | P0 | MIR shadowed by AST `Statement` in codegen; borrowck is a post-hoc CFG overlay | **1.x (reclassified at S4.3, implementation-only).** Pure-MIR has its own `Body`/borrowck authority (ADR-0243) and is the differential peer; the legacy route's AST-statement emission is backend architecture. The 1.0 ownership rules are frozen by B3/B4 and conformance; soundness fixes are explicitly non-breaking under ADR-0248 §5. |
| F5 | P0 | Concurrency runtime leaks/polls: `ae_shared` never frees, `ae_mutex` leaks Win32 handles, `chan_select` polls, POSIX 1:1 threads | **1.x (reclassified at S4.3, implementation-only).** Documented process-lifetime semantics; ADR-0248 moves M4.2 task-executor internals and M4.4.03 Windows IOCP to 1.x, and the 24-hour stress is performance evidence. The public `Arc`/`Mutex`/`Chan` surface is frozen by B7. |
| F6 | P1 | Empty `std/alloc` stubs and disconnected std records | **Open (partially improved; user-visible).** The 1.0 surface is `bytes.ae`/`allocator.ae`; `box.ae`/`rc.ae` are real but unstable pending owned read-back and the Rc drop fix, and `vec.ae`/`string.ae` are only length records marked `delete/deprecate` in the std-api-review (SA-3). The self-hosting compiler records moved to `selfhost/compiler` (S4.1). Set/Deque/Map module completion is additive 1.x. |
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
