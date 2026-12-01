# Known issues (S4.5)

> Status audit against the §7.4 register (`ae-master-checklist.md`, HEAD
> `66014bb` audit) as of 2026-12-01. P0/P1 must be zero before 1.0; a fixed
> entry keeps its id and records the closing evidence.

| Id | Priority | Finding | Status |
|---|---|---|---|
| F1 | P0 | Hard Rule 1 violation: hardcoded containers (`Vec`/`StrVec`/`VecF`/`Map`/`MapF`) and 9 monomorphic result enums; only `i64`/`f64`/`bool` scalars at the time | **Open (partially improved).** Generic `vec[T]`/`map[K,V]`/`Option[T]`/`Result[T,E]` and user `Drop`/`Copy` have landed, and `MapKind` now covers string keys and i64/f64/string values; the prelude result-enum families and the remaining `MapKind` monomorphization are still in the compiler (the P2.4/B7 item). |
| F2 | P0 | 8 uncleaned `thread_local!` global registries | **Fixed.** Zero non-test `thread_local!` occurrences in `crates/` and `src/`; compilation state lives in `CompileContext` (P0.2). |
| F3 | P0 | Dual-route frontend: `parser.rs` ≈4.7k LOC hosting the legacy token parser and the resolved route | **Open.** The resolved route is the only accepted route (`AE_DENY_LEGACY_ROUTE=1` ratchet); the legacy parser deletion is P1.4. |
| F4 | P0 | MIR shadowed by AST `Statement` in codegen; borrowck is a post-hoc CFG overlay | **Open.** Pure-MIR has its own `Body`/borrowck authority (ADR-0243) and is the differential peer, but the legacy route still emits from AST statements (P3). |
| F5 | P0 | Concurrency runtime leaks/polls: `ae_shared` never frees, `ae_mutex` leaks Win32 handles, `chan_select` polls, POSIX 1:1 threads | **Open.** Documented process-lifetime semantics; the fix rides P5.1's generic `Arc[T]`/`Mutex[T]`/`Chan[T]` (B7). |
| F6 | P1 | Empty `std/alloc` stubs and disconnected std records | **Partially fixed.** `map.ae`/`vec.ae`/`string.ae`/`box.ae`/`rc.ae` are real modules with fixtures; the self-hosting compiler records moved out of the public tree to `selfhost/compiler` (S4.1, 2026-12-01). |
| F7 | P1 | Ledger status inflation via "designed-out" clauses | **Tracked.** All prototype-done items with narrowed semantics carry `[1.0-gap: …]` markers; the breaking-change inventory (`docs/stabilization/breaking-changes.md`) classifies them. |
| F8 | P1 | CI/evidence hygiene: missing layering/commit-id/clippy steps, stale benchmark binaries | **Partially fixed.** CI runs `std_layering.py`, `check_commit_ids.py` (PRs), `check_conformance.py`, clippy `-D warnings`, interpreter and parser parity; benchmark binaries are gitignored. A `benchmarks_real/` report is 1.x. |
| F9 | P2 | Monolithic `lsp.rs`/`interp.rs`; text-heuristic LSP fallbacks | **Partially fixed.** LSP hover/definition/rename/completion are def-table based (33 LSP tests); syntax-error completion fallback remains (P6.5). |

## Policy

- A P0/P1 entry may only be marked fixed with named evidence (test/commit);
  the table is re-audited at every checklist refresh.
- 1.0 exit gate: no open P0/P1; any remaining P2 has a named 1.x owner.
