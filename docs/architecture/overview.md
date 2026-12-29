# Architecture overview

Status: the 1.0 architecture and the standing structure rules for 1.x. The
compatibility promise is in [spec/stability.md](../../spec/stability.md); the
standing architectural laws and budgets are codified in
[constitution.md](constitution.md) and enforced mechanically by
`python scripts/arch_lint.py --check`. This document is about how the
implementation is shaped, not what it promises.

## The shape

AE is a pipeline of small, explicit transformations. Each stage owns one
question and hands a typed value to the next stage:

```text
source text
  -> ae-syntax        grammar, tokens, declarations, AST
  -> ae-hir           names, imports, package editions, owned function bodies
  -> ae-ty            type identities, interning, shared THIR data
  -> ae-typeck        type checking and THIR construction for owned HIR
  -> ae-compiler      driver and remaining typed-tree lowering
  -> ae-mir           THIR lowering, borrow checking, validation, optimization, evaluation
  -> ae-codegen-c     C11 emission and the runtime
  -> ae-codegen-wasm  WebAssembly 1.0 binary / WAT emission and validation
  -> src              CLI, package manager, cache, release tooling
```

`ae-query` is the incremental query layer; `ae-layout` owns target layout facts;
`ae-span` owns source ranges; `ae-lsp` is the editor protocol layer — the CLI
injects the front end's diagnostics through its provider hook. A lower layer never
imports a higher one. The dependency direction is part of the architecture, not
a suggestion.

### Owned HIR and static dispatch

`ae emit-thir <source-or-project>` and
`ae_compiler::compile_owned_path_with_imports` share package loading and
type checking. The latter passes the checked program to `ae_mir::lower_thir`.
The regular build and run commands still use the typed-tree frontend.

The loader visits each canonical module once and links its public declarations
by definition ID. Private helpers with identical names retain distinct IDs.
A generic body uses its defining module for names and source locations.
`ae-typeck` checks each trait implementation against the declared signatures
and requires it to live with the trait or the type. It selects methods for
concrete type arguments and emits ordinary direct calls. This path supports
by-value, shared and mutable struct receivers, including reborrows through
nested fields. Struct references lower to MIR places and use linear-memory
addresses in Wasm. Dynamic trait objects still need lowering in this pipeline.

Enum constructors use the declaration order for variant tags. The type checker
resolves payload types in the defining module and stores a separate layout for
each concrete type argument list. MIR uses those layouts for construction and
drop. The type checker specializes a matrix of nested patterns to detect
unreachable arms and missing cases. MIR evaluates the subject once and
checks each enclosing tag before accessing its payload. String and struct
bindings borrow the payload. The subject remains available after the match.

Run `cargo test --test owned_mir match_` to exercise nested patterns,
borrow errors, and execution through the MIR interpreter and C backend.
The scalar result test also runs generated Wasm when Node.js is installed.

The owned frontend lowers `&string` parameters and `slice_view` results to
MIR string views. Borrow checking tracks the source through the last use
of the view. A temporary string passed by reference stays alive through
the call. `len` counts UTF-8 bytes. Concatenation and `to_string` produce
owned strings that can outlive the source.

Run `cargo test --test owned_mir trait` to check static dispatch and
coherence. The standard-library fixture test compares MIR interpreter output
and compiled C output with the same checked-in snapshots. The scalar dispatch
tests also execute generated Wasm when Node.js is available.

### Pure-MIR optimization and equivalence (`ae-mir`)

Pure-MIR bodies produced by `crates/ae-compiler/src/frontend/mir_pure` run
through `ae_mir::opt::optimize_body` (a fixed-point loop over `const_fold`,
`cse` with algebraic simplifications, `copy_prop` + dead-temp elimination,
`dce` dead-store elimination, and `cfg_simplify` including `SwitchInt`
simplification, jump-chain threading, and unreachable-block pruning), followed
by module-level leaf inlining (`inline_small_leaf_functions` in `opt::inline`)
and a post-inline `optimize_body` pass when calls are inlined. A final
`prune_unreachable_functions` pass keeps only the bodies reachable from `main`
and exposed functions, following direct calls, function-value constants and
drop glue. Every pass preserves `ae_mir::validate`. The reference evaluator
(`eval_module` and `eval_module_with_limit` in `ae_mir::eval`) executes
multi-body Pure-MIR modules for optimization-equivalence testing.

### Layer 4 WebAssembly backend (`ae-codegen-wasm`)

`crates/ae-codegen-wasm` lowers validated `ae_mir::Body` graphs for
`TargetSpec::Wasm32Unknown` into WebAssembly 1.0 binary modules (`encode`) and
deterministic WAT text (`wat`) with zero external dependencies (`#![forbid(unsafe_code)]`).
It supports linear memory addressing (`mem`), structs/arrays/enums (`aggregate`),
static data segments and stack-pointer placement (`data`), optional WASI
`_start` entry-point wrappers (`wasi`, `--target=wasm32-wasi`, `emit-wat --wasi`),
and zero-dependency structural binary validation (`validate_wasm_binary`).

### Language server (`ae-lsp`)

`crates/ae-lsp` provides the `ae-query`-backed incremental LSP engine
(`LspSession`, `documentSymbol`, `hover`, `definition`, `references`,
`completion`, `prepareRename`, `rename`, `workspace/symbol`, UTF-16 `LineIndex`
position mapping, an RFC 8259 JSON parser/serializer, and the
`Content-Length`-framed JSON-RPC stdio transport). The `ae lsp` command runs it
through `serve_stdio_with_provider`, injecting `check_source_diagnostic` so
published diagnostics carry compiler codes and full spans. The former
`crates/ae-compiler/src/lsp` wrapper was retired under §4.4; its fuzz and
robustness coverage moved to `crates/ae-lsp/tests/transport_fuzz.rs`.

## Module rules

1. **One concept, one module.** A file answers one question. When a second
   unrelated responsibility appears, create a directory module and move it.
2. **Small files.** A hand-written Rust file stays under the 750-line ceiling
   in `scripts/arch_lint.py`. Generated tables and C runtime text are the
   exceptions, and they live in data files, not in a Rust string literal.
3. **Directory modules over monoliths.** `foo/mod.rs` composes `foo/*.rs`;
   `mod.rs` contains wiring and the public surface, not algorithms.
4. **Explicit data flow.** State is passed as a value or owned by an explicit
   context (`CompileContext`, `PackageEntry`, `PathGraph`). No new
   `thread_local!` registry, no hidden global mutable state.
5. **No hidden work.** Lowering and codegen do not invent branches, releases or
   allocations that are not visible in the typed tree or MIR. An allocating std
   API names its allocator (or uses `SystemAllocator` explicitly).
6. **Errors are values.** Recoverable failures are `Result` with context. A trap
   is a broken language contract and is documented as such. `unwrap` on user
   input is a bug.
7. **One canonical spelling.** Editions carry migrations. Diagnostics, dumps
   and the formatter print the canonical form only.
8. **No dead surface.** A module is `stable`, `unstable` or `internal` and the
   status is in `docs/stabilization/std-api-review.md`. A stub that is not on a
   named 1.x path is deleted, not left as a trap.

## The 1.0/1.x boundary

The 1.0 promise is the stable surface; `1.0.0` is released. Architecture work
that keeps every accepted program and every stable signature byte-identical is
allowed after the tag. Backend replacement, self-hosting, benchmarks and
production deployments are 1.x; they do not change the 1.0 promise.

## Current monoliths and the refactor order

The following splits are the standing 1.x cleanup. They are behavior-preserving
and each one keeps its narrowest test green:

| Current | Target | Why | Status |
|---|---|---|---|
| `src/package.rs` | `src/package/{mod,manifest,lock,registry,graph,project}.rs` | manifest/lock/registry/graph are four concepts | done: `mod`/`manifest`/`lock`/`registry`/`graph` (project scaffolding stays in `mod`) |
| `src/main.rs` | `src/cli/{mod,dispatch,check,build,run,test,doc,release}.rs` | the command match is the CLI's whole surface | done: `src/main.rs` thinned to 45 lines; `src/cli/run.rs` uses typed `RunRequest` + pure-MIR package-import parity (`emit-pure-c`, `format_pure_mir_path_with_imports`) |
| `crates/ae-compiler/src/lsp.rs` | `crates/ae-lsp` (whole crate) | the editor protocol layer lives in its own crate | done: legacy `ae-compiler/src/lsp` retired under §4.4; CLI serves via `ae_lsp::serve_stdio_with_provider` + `check_source_diagnostic` provider |
| `crates/ae-compiler/src/frontend/interp.rs` | `interp/{mod,expr,stmt,place,builtins}.rs` | the interpreter is an evaluator, not one file | done: `mod`/`eval_expr`/`eval_stmt`/`place`/`path`/`json`/`builtins` |
| `crates/ae-codegen-c/src/emit.rs` | `emit/{mod,expr,stmt,body}.rs` | expression/statement/body emission are separate | done: `mod`/`expr`/`stmt`/`body` + nine `intrinsic` families |
| `crates/ae-codegen-c/src/runtime.rs` | `runtime/*.c` composed with `include_str!` | the C runtime is C, not a Rust string | done: `runtime/{base,core}.c`, LF-pinned |
| `crates/ae-compiler/src/frontend/mod.rs` | `frontend/{context,typed_tree,parser,prelude}.rs` | context, typed tree, parser and prelude are separate | done: `context`/`prelude`/`typed_tree`; `mod.rs` 1,280 lines (parser + entry points) |

All remaining >1,000-line monolith splits and Wave 3–6 structural cleanups are
complete (zero files >750 lines, zero `mod.rs` files >250 lines, `src/main.rs`
at 45 lines <= 100; `LINE_BUDGET_RATCHET` and `MOD_RS_RATCHET` are empty;
`--pure` participates in the backend-partitioned frontend cache and lockfile
verification):

- `frontend/mod.rs` -> `frontend/{mod,driver,tests,explain_tests,parser_state}.rs` (**done**; `Parser<'a>` decomposed into 6 domain state structs)
- `lsp/mod.rs` -> `lsp/{mod,features,helpers,transport,...}.rs` (**done**; `lsp/mod.rs` at 21 lines)
- `ae-syntax/src/expression.rs` -> `expression/{mod,ast,parser,tests}.rs` (**done**)
- `frontend/lower_expr.rs` -> `lower_expr/{mod,scalar,calls,methods,args,literals,generics}.rs` (**done**)
- `frontend/lower_stmt.rs` -> `lower_stmt/{mod,binding,assign,control,partial_moves}.rs` (**done**)
- `frontend/types.rs` -> `types/{mod,named,defs,params,generics}.rs` (**done**)
- `frontend/c_output.rs` -> `c_output/{mod,c_types,layouts,program,prune}.rs` (**done**)
- `frontend/interp/eval_expr.rs` -> `eval_expr/{mod,collections,strings,io_os,json_ops,concurrency,scalars}.rs` (**done**)
- `frontend/interp/eval_stmt.rs` -> `eval_stmt/{mod,containers,control,calls,tasks}.rs` (**done**)
- `frontend/codegen.rs` -> `codegen/{mod,expr,expr_ops,expr_containers,expr_builtins,expr_io,release,stmt}.rs` (**done**)
- `mir_pure.rs` -> `mir_pure/{mod,builder,stmt,expr,place,builtins,types}.rs` (**done**)
- `frontend/declarations.rs` -> `declarations/{mod,collect,traits,impls,items}.rs` (**done**)
- `mir.rs` -> `mir/{mod,lower,types,opt,validate,print}.rs` (**done**)
- `resolve.rs` -> `resolve/{mod,items,scope,infer,checks,stmt,expr}.rs` (**done**)
- `borrowck.rs` -> `borrowck/{mod,init,loans,liveness,check}.rs` (**done**)
- `ae-query/src/lib.rs` -> `ae-query/src/{lib,fingerprint,types,interface,db,cache,queries}.rs` (**done**)
- `ae-syntax/src/declaration.rs` -> `declaration/{mod,attributes,types,recovery,parser,tests}.rs` (**done**)
- `ae-codegen-c/src/types.rs` -> `types/{mod,names,collect,infer,emit}.rs` (**done**)

These are behavior-preserving moves, one concept per module; the same review
checklist below applies. A pure move is not enough for the longest functions
(`lower_value_arguments_with`, `lower_scalar_method_call`, and the codegen/MIR
emitters): they are one algorithm with many arms. The next step there is named
helper extraction, guarded by the conformance corpus and the backend parity
gates; a mechanical file split would only move the monolith.

Do not start a new monolith while a split is pending. If a change would grow a
file past the limit, put the new logic in the module that owns the concept and
make the old file delegate.

## The review checklist

Before a structural change lands:

- The concept has a name, and the name is in the module path.
- The new module has one reason to change.
- The old duplicated path is gone; no compatibility shim was added without a
  named 1.x removal.
- `python scripts/arch_lint.py --check` is green (no forbidden crate edges, no files over the 750-line ceiling, no monolith ratchet regressions, no `thread_local!`/`static mut`).
- `cargo check --workspace --locked` is clean.
- The narrowest fixture or integration test that covers the behavior is green.
- The change does not add a public item to the stable surface.
