# Intrinsic disposition decisions (S1.A.3)

> Audits `docs/architecture/intrinsic-allowlist.txt` against the 1.0 rule: a
> runtime-object intrinsic is language surface; it either becomes part of the
> frozen 1.0 API or leaves before 1.0. Decisions dated 2026-12-01.

| Intrinsic | Family | Current | Decision | Rationale / target |
|---|---|---|---|---|
| `shared_new`, `shared_get` | sync | migrate | **Migrate before 1.0** (with P5.1/B7) | `Arc[T]` in `std::sync` replaces them; the current handle never frees (F5), which 1.0 cannot promise. |
| `mutex_new`, `mutex_lock` | sync | keep | **Freeze in 1.0** | OS mutex handle + guard is the minimal primitive; `std::sync::Mutex[T]` wraps it. |
| `chan_new`, `chan_send`, `chan_try_send`, `chan_recv`, `chan_select` | chan | keep | **Freeze in 1.0, genericize to `Chan[T]`** (B7) | The primitives stay; the `i64` payload restriction is the type-level change that must land before 1.0. |
| `exec_new`, `exec_run` | task | migrate | **Freeze in 1.0 as scheduler primitives** | No std replacement exists; the scheduler is part of the concurrency model users code against. `std::task` wraps them (1.x may hide them behind the wrapper, but the builtins stay). |
| `scope_new` | task | keep | **Freeze in 1.0** | Structured-scope primitive; `task::scope` wraps it. |
| `pool_new`, `pool_join` | task | migrate | **Freeze in 1.0 as scheduler primitives** | Same as `exec_*`: worker-pool creation has no smaller primitive; the API is documented in `spec/concurrency.md`. |

## Consequences

- The allowlist stays at 14 names; `shared_*` is the only 1.0-blocking
  migration, and it is already tracked as B7 (generic concurrency types).
- Any new runtime-object intrinsic requires a new ADR and a row in this table
  before it lands (ADR-0224 rule).
- When `shared_*` migrates, its rows are deleted from the allowlist and
  `shared_new`/`shared_get` become deprecated builtins for one edition
  (M8.1.03 machinery), then disappear.
