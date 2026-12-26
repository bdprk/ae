# AE Architecture Constitution

Status: Standing architectural law for the `ae` 1.x compiler, runtime, and
tooling workspace.

This document defines the structural invariants that keep `ae` maintainable,
predictable, and free of architectural rot as the language grows. The
user-visible 1.0 compatibility contract lives in
[spec/stability.md](../../spec/stability.md); coding conventions live in
[docs/code-style.md](../code-style.md); the mechanical gate that enforces these
laws on every change is [scripts/arch_lint.py](../../scripts/arch_lint.py).

The normative constants — 600-line `.rs` ceiling, 150-line `mod.rs`,
100-line `src/main.rs`, allowed crate edges and forbidden global-state
patterns — are the values in `scripts/arch_lint.py`. This document explains
the laws and their intent. When prose and the script disagree, the script wins;
update the script and the prose in the same commit.

---

## 1. The Layer DAG Law

The workspace is a strict directed acyclic graph (DAG) of crates. A lower layer
**never** imports a higher or sibling layer unless explicitly permitted in the
table below. Cycles and upward edges are architectural violations.

```text
Layer 6 (Binary)       ae (src/)
                         |
Layer 5 (Driver)       ae-compiler
                         |
Layer 4.5 (Typed IR)   ae-typeck
                         |
Layer 4 (Backends/IR)  ae-hir        ae-codegen-c   ae-codegen-wasm   ae-lsp
                         |               |               |              |
Layer 3 (Semantics)    ae-resolve    ae-layout   ae-mir <---------------+
                         \               |       /       |
Layer 2 (Core Model)     ae-ty           +------+    ae-query
                           \                            /
Layer 1 (Syntax)             +------- ae-syntax -------+
                                         |
Layer 0 (Primitives)                  ae-span
```

### Allowed Crate Dependencies

| Layer | Crate | Allowed `ae-*` Dependencies | Owns |
|---|---|---|---|
| 0 | `ae-span` | *(none)* | Source file IDs, byte ranges, span diagnostics |
| 1 | `ae-syntax` | `ae-span` | Lexer, tokens, grammar, AST, canonical syntax |
| 2 | `ae-ty` | `ae-span`, `ae-syntax` | Type identities, interning, unification, ownership predicates |
| 2 | `ae-query` | `ae-span`, `ae-syntax` | Incremental query engine, fingerprint cache, dependency graph |
| 3 | `ae-resolve` | `ae-span`, `ae-syntax`, `ae-ty` | Name resolution, imports, module visibility, package editions |
| 3 | `ae-layout` | `ae-span`, `ae-ty` | Target ABI sizes, alignments, struct/enum layout facts |
| 3 | `ae-mir` | `ae-span`, `ae-ty` | Pure MIR representation, validator, NLL borrow checker |
| 4 | `ae-hir` | `ae-span`, `ae-syntax`, `ae-resolve` | Edition-normalized, name-resolved HIR |
| 4.5 | `ae-typeck` | `ae-span`, `ae-ty`, `ae-hir` | THIR production: type checking over resolved HIR |
| 4 | `ae-codegen-c` | `ae-span`, `ae-ty`, `ae-layout`, `ae-mir` | C11 emission and embedded C runtime (`runtime/*.c`) |
| 4 | `ae-codegen-wasm` | `ae-span`, `ae-ty`, `ae-layout`, `ae-mir` | Pure-MIR WebAssembly 1.0 binary & WAT emission |
| 4 | `ae-lsp` | `ae-span`, `ae-syntax`, `ae-query` | Language Server Protocol transport, JSON-RPC, editor adapters |
| 5 | `ae-compiler` | `ae-span`, `ae-syntax`, `ae-ty`, `ae-query`, `ae-resolve`, `ae-layout`, `ae-mir`, `ae-codegen-c`, `ae-hir` | Frontend lowering, interpreter, compiler driver |
| 6 | `ae` (`src/`) | `ae-span`, `ae-syntax`, `ae-ty`, `ae-query`, `ae-resolve`, `ae-hir`, `ae-compiler`, `ae-codegen-wasm` | CLI verbs, package manager, lockfile, release tooling |

Rules:
- Adding a new workspace crate requires assigning it a layer and registering
  its allowed edges in `scripts/arch_lint.py` before merge.
- No crate in `crates/*` may depend on the root `ae` package.
- Standard library layering follows the same discipline: `std/core` (no OS or
  allocation) -> `std/alloc` (explicit allocators) -> `std/std` (hosted OS
  services) -> `std/net` (blocking sockets).

---

## 2. Structural Budgets

Code size is a primary defense against accidental coupling.

1. **File ceiling (600 lines):** Every hand-written `.rs` file in `crates/`
   and `src/` must stay at or below **600 lines** (tightened from 1,000 ->
   820 -> 750 -> 600 after the module-splitting wave brought the largest file,
   `frontend/declarations/impls.rs`, under the new ceiling), with a target
   sweet spot of **200–500 lines**.
2. **Zero-ratchet enforcement:** Both `LINE_BUDGET_RATCHET` and
   `MOD_RS_RATCHET` in `scripts/arch_lint.py` are empty (`{}`). No new or
   existing file may exceed the file ceiling (`600`), the `mod.rs` ceiling
   (`150`), or the `src/main.rs` ceiling (`100`).
3. **Thin `mod.rs` and `src/main.rs`:** A directory module's `mod.rs` exists
   only for submodule declarations, `pub use` re-exports, and top-level
   wiring (<= 150 lines). `src/main.rs` is a pure CLI entry point (<= 100
   lines). Non-trivial algorithms belong in named child modules (`foo/bar.rs`).
4. **Function budgets:** Non-dispatch functions should stay within **~40–60
   lines** and **<= ~6 parameters**. Group related parameters into a named
   context/options struct. Large `match` dispatchers (e.g., expression lowering
   or codegen) must delegate each non-trivial arm to a named helper.
5. **External data over string literals:** C runtime sources, large tables, and
   templates live in dedicated data files (e.g., `runtime/*.c` via
   `include_str!`), never in multi-hundred-line Rust string literals.

---

## 3. Explicit State Law

All compiler, package, and query state flows through explicit values.

1. **No hidden global mutable state:** `thread_local!`, `static mut`, and
   process-wide mutable registries are forbidden in `crates/` and `src/`.
   `scripts/arch_lint.py` enforces a zero-growth allowlist (currently empty).
2. **No stack-size escalation:** thread stacks above 1 MB must be ratcheted
   at their current size. The deep-recursion fallbacks in `src/main.rs`
   (256 MB) and `frontend/driver.rs` (16 MB) are frozen and slated for
   removal in Phase 3, when an explicit HIR depth limit replaces them.
   `scripts/arch_lint.py` rejects any new or grown `stack_size(...)`
   allocation and flags stale ratchet entries.
3. **Explicit contexts:** Pass state via owned or borrowed context structs
   (`CompileContext`, `PackageEntry`, `PathGraph`).
4. **God-struct decomposition (`Parser` state structs):**
   `Parser<'a>` in `crates/ae-compiler/src/frontend/mod.rs` is decomposed
   along ownership boundaries into 6 focused domain state structs defined in
   `crates/ae-compiler/src/frontend/parser_state.rs`:
   - `TokenCursor<'a>`: `file`, `source`, `tokens`, `shared_source`, `pos`
     (lexical stream and source spans).
   - `BindingScope`: `names`, `binding_ranges`, `capture_origins`,
     `resolved_expressions`, `next_var`, `scopes`, `owned_params`, `shadow_ok`
     (lexical bindings and variable IDs).
   - `ControlFlowGuards`: `expression_depth`, `expression_nodes`,
     `block_depth`, `loop_depth`, `loop_scopes`, `loop_labels`, `next_label`,
     `unsafe_depth` (recursion, loop, and `unsafe` nesting state).
   - `LoweringTables<'a>`: `functions`, `structs`, `struct_names`, `enums`,
     `enum_names`, `generics`, `ctx`, `id_order`, `pending` (program item
     tables and diagnostics context).
   - `FnSignatureContext`: `in_main`, `return_type`, `subst`, `trait_bounds`,
     `receiver`, `impl_self`, `inherent_impl`, `impl_fn_id`,
     `fn_once_type_params`, `fn_once_slots` (active function/impl signature
     state).
   - `LegacyBorrowState`: `moved`, `partial_moves`, `field_move_probe`,
     `borrows`, `deferred_write_conflicts`, `deferred_borrow_spawns`,
     `call_borrows`, `mut_borrows` (isolated for removal under §4).

---

## 4. Single Source of Truth & Pure-MIR Convergence Law

Duplicated semantic logic is a source of silent divergence.

1. **One canonical spelling:** Diagnostics, `ae fmt`, and IR dumps emit only
   canonical 2026 spellings (`Vec[T]`, `Map[K, V]`). Deprecated `0.x` spellings
   are accepted only under `0.x` package editions with a warning and rewritten
   by `ae fix --migrate`.
2. **One semantic authority (ADR-0243):** `ae_mir::borrowck` operating on
   `ae_mir::Body` (lowered via `mir_pure`) is the single target authority for
   move, partial-move, drop-flag, and borrow checking.
3. **1.x Legacy MIR Sunset Roadmap (preserving 1.0 parity):**
   - *Stage 1 — Calibration & Parity Gates:* Every accepted corpus and example
     program lowers, validates, and borrow-checks in pure MIR with zero skips;
     negative diagnostics match error codes and spans.
   - *Stage 2 — Route Switch:* `check`/`build`/`run`/`test` gate acceptance on
     the pure MIR pipeline (`compile_path_pure_mir_bodies` -> optimize ->
     validate -> borrowck), and `Backend::Pure` is the default backend for
     `build`, `run`, and `test` (with `--legacy` / `AE_BACKEND=legacy` as the
     rollback path). Legacy frontend move/borrow passes become debug-only
     parity assertions.
   - *Stage 3 — Consumer Convergence:* `ae-codegen-c` and the interpreter
     consume `ae_mir::Body` directly, eliminating the need for `frontend/mir.rs`
     and legacy `frontend/codegen.rs` IR paths.
   - *Stage 4 — Retirement:* Delete `LegacyBorrowState` and `frontend/mir.rs`
     once full corpus, example, and backend parity gates pass with identical
     1.0 observable behavior.

---

## 5. Feature Growth Protocol ("Adding Language Thickness Without Rot")

Any change that adds syntax, types, standard library APIs, or backends must
satisfy this pre-merge checklist:

- **Syntax / Grammar:**
  - Breaking syntax changes require a new edition and an idempotent
    `ae fix --migrate` rule ([spec/stability.md](../../spec/stability.md)).
  - AST nodes live in `ae-syntax`; canonical printing (`ae fmt`) and
    diagnostics are updated together.
- **Types / Semantics:**
  - Ownership, `Copy`, move, and drop behavior are specified in
    [docs/resource-model.md](../resource-model.md) and represented in `ae-ty`
    and `ae-mir` with no hidden allocations or implicit control flow.
- **Standard Library:**
  - Placed in the correct layer (`std/core`, `std/alloc`, `std/std`, `std/net`).
  - Registered in `spec/std-module-registry.json`: every `std/**/*.ae` module
    carries its layer, stability status (`frozen`/`stable`/`deprecated`), and a
    frozen line baseline. Unregistered micro-files, stale entries, and growth
    of `frozen` modules fail `scripts/std_layering.py`; sync with
    `--write-registry` (statuses and baselines survive re-syncs; `--tighten`
    re-baselines after a deliberate shrink).
  - Allocating APIs take an explicit allocator (or `SystemAllocator` by name).
  - Stability status (`stable`, `unstable`, or `internal`) is recorded in
    `docs/stabilization/std-api-review.md`.
- **Backends / Targets:**
  - New backends consume `ae_mir::Body` and `ae-layout` only; they must never
    reach back into `ae-compiler::frontend` AST or legacy IR.
  - Must pass `interp_parity.py` and the conformance corpus.
- **Mechanical Verification:**
  - `python scripts/arch_lint.py --check` exits 0.
  - `cargo check --workspace --locked` is clean.
  - The narrowest relevant integration or fixture test is green.

## Language design and evolution

Use this section when proposing a language rule or public API. The meaning of
programs stays in [the specification](../../spec/README.md). The scope and
exceptions of the [stability contract](../../spec/stability.md) still apply.

### Design from the call site

Start the existing ADR or change description with the smallest real program
that needs the change. Show its ordinary path, failure path and cleanup.
Explain what the reader must know to predict the result without opening the
implementation. Apply these questions in order.

1. Can existing AE constructs express it clearly? Put application policy in
   the application, reusable operations in std, and only semantics requiring
   compiler knowledge in the language. A provider protocol never needs its
   own keyword.
2. Which existing rule composes with it? Reuse evaluation order, ownership
   and error propagation. For example, a fallible container operation used
   with `?` must preserve left-to-right argument evaluation (C013) and
   exactly-once cleanup (C014). Test their interaction with a moved field
   (C016) before introducing a special cleanup rule.
3. What is the single spelling taught for this edition? Keep older accepted
   forms at the edition boundary. Normalize equivalent forms before semantic
   analysis and retain original spans for diagnostics. A backend should
   never have to know how the user spelled a container.
4. What becomes harder to change later? Specify units, ownership, failure
   behavior and observable ordering at the public boundary. Keep storage,
   scheduling and provider details private unless callers need a guarantee.

### Preserve old programs by construction

Plan for indefinite use of stable source. An upgrade alone should never
select a new edition. Keep the historical interpretation of an omitted
edition for existing package formats. Make migration explicit and repeatable.
This is a design target across releases, not an extension of the published
ABI or platform support contract.

For each proposal record the affected editions, the rule's owner, the old
and new observable outcomes, the fixture IDs and the opt-in path. Check
apparently additive changes against old code too. A new name can shadow an
import, a new variant can break exhaustive matches, and a new inference
candidate can silently change a result. If behavior conflicts, preserve the
old path and use the edition process in the stability contract. Document
soundness corrections separately with a reproducer and repair guidance.

### Implementation sequence

- **Capture behavior first.** Retain historical case IDs and test bindings.
  The PR check compares them with the base commit. Review changes to test
  bodies and shared helpers separately because names cannot prove behavior.
- **Consolidate one rule at a time.** Start with container spellings (C015).
  Run old and current package fixtures through the same compiler. Check
  diagnostics and formatting before moving normalization or deleting any
  internal duplicate. Then repeat for ownership and error propagation.
- **Verify releases against real clients.** Retain unmodified package sources,
  manifests, lockfiles and expected observations per supported edition.
  Build them with the candidate compiler on Windows and Linux. Compare
  outputs, exit status and stable diagnostics. Test migration on a copy and
  require a second migration to produce no diff. Record gaps explicitly
  before widening any public compatibility promise.
