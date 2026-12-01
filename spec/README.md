# ae Language Specification

Status: S2 first draft, 2026-12-02. This is the book index for the `spec/`
directory. The chapters describe the language that is implemented in the
repository today, plus clearly labelled target sections where a chapter was
written before its implementation. The normative fallback for any conflict is
the source and the frozen-rule documents: `spec/stability.md`,
`docs/resource-model.md`, `spec/semantics.md`, and the ADRs under `docs/adr/`.
`docs/current-language.md` is historical 0.x context, not a 1.0 authority.

The book is meant to be readable on its own, in this order. A chapter marked
**draft** may still have wording gaps, but its coverage is deliberate.

## Reading order

### Part I: Core language

| # | Chapter | Covers | Status |
|---|---|---|---|
| 1 | [Grammar](grammar.md) | lexical tokens, EBNF for items/statements/expressions/patterns/types, Pratt precedence table, limits | first draft (S2) |
| 2 | [Types](types.md) | primitive and composite types, structs/enums, methods, traits and generics overview | M1.1; implemented subset is narrowed by `semantics.md` and `grammar.md` |
| 3 | [Expressions](expressions.md) | literal, operator, call, index, field, struct/enum/vector literal, borrow-argument and `?` semantics; evaluation order | first draft (S2) |
| 4 | [Patterns](patterns.md) | enum matching, wildcards, nested patterns, exhaustiveness | implemented |
| 5 | [Generics](generics.md) | monomorphized generic functions/structs/enums, `&T`, constraints | implemented |
| 6 | [Closures](closures.md) | closure literals, capture modes, `fn(T) -> R`, `Fn`/`FnMut`/`FnOnce` storage | implemented |
| 7 | [Methods and Traits](methods_and_traits.md) | inherent impls, receivers, traits and coherence | M1 target; implemented subset is in `docs/current-language.md` |
| 8 | [Modules](modules.md) | `use`, visibility, interface summaries | implemented |
| 9 | [Errors](errors.md) | result enums, fallible builtins, `?` values | implemented |
| 10 | [Frozen Semantics](semantics.md) | versioned index of numeric, evaluation, drop, panic, UTF-8, C-ABI and conformance rules | frozen rules index |

### Part II: Memory, safety, and undefined behavior

| # | Chapter | Covers | Status |
|---|---|---|---|
| 11 | [Memory Model](memory-model.md) | value classes, stack/heap, ownership and moves, drop order, atomics, channels, data-race definition | first draft (S2) |
| 12 | [Destructors](destructors.md) | `drop(&mut self)`, drop glue, `ptr_drop_in_place`, drop flags | draft for the implemented `Drop` surface |
| 13 | [Unsafe and FFI](unsafe.md) | raw pointers, `unsafe` blocks/functions, `extern "C"`, `#[repr(C)]` | implemented (M2.12) |
| 14 | [Undefined Behavior](undefined-behavior.md) | complete UB list, safe guarantees vs unsafe obligations, traps vs UB, FFI constraints | first draft (S2) |

### Part III: Concurrency

| # | Chapter | Covers | Status |
|---|---|---|---|
| 15 | [Concurrency](concurrency.md) | threads, atomic cells, shared boxes, mutexes, channels, tasks, clocks, network adapters | implemented; earlier non-goals are superseded by later sections in the same chapter |

### Part IV: Standard library

| # | Chapter | Covers | Status |
|---|---|---|---|
| 16 | [Standard Library](stdlib.md) | layering, migration inventory, implemented 1.0 surfaces | target plus implemented-section appendix |
| 17 | [Iterators](iterators.md) | `Iterator` trait, `Range`, vector adapters, `for` desugaring boundary | implemented subset; generic iterator objects are 1.x |
| 18 | [Bytes](bytes.md) | `Bytes` value type, UTF-8 conversion, `String`/`Bytes` boundary | implemented; nominal `Bytes` struct landed, validated `String` newtype is 1.x |

### Part V: Diagnostics

| # | Chapter | Covers | Status |
|---|---|---|---|
| 19 | [Diagnostics](diagnostics.md) | JSON diagnostic shape, byte ranges, recovery, code stability | implemented |
| 20 | [Diagnostics Index](diagnostics-index.md) | Appendix A: every `E0xxx` code with its `ae explain` text and a test/example | generated 2026-12-01 |

### Part VI: Tooling and packaging

| # | Chapter | Covers | Status |
|---|---|---|---|
| 21 | [CLI](cli.md) | stable commands, `emit-*` surface, exit codes, stdout/stderr contract | 1.0 candidate |
| 22 | [Manifest](manifest.md) | `ae.toml` v1 fields and rules | 1.0 candidate |
| 23 | [Lockfile](lockfile.md) | `ae.lock` v1 format and update rules | 1.0 candidate |
| 24 | [Packages](packages.md) | dependency resolution, registries, vendor and publish | implemented v1 local surface |
| 25 | [Stability](stability.md) | the 1.0 compatibility promise, frozen language rules, change control | 1.0 candidate |

## What is explicitly not implemented

Do not infer these features from a chapter that describes a future target:

- **Generic iterators / iterator objects.** `std/core/iter.ae` defines the
  `Iterator` trait (`next(&mut self) -> Option[i64]`), a `Range` implementation,
  the inherent `next_value`/`remaining`/`collect_remaining` surface, and vector
  adapters (`iter_map`, `iter_filter`, `iter_take`, string variants). A concrete
  user struct implementing `Iterator` is a valid `for` source, including a
  `&mut T` parameter in a bounded generic body; there is no `dyn Iterator`, no
  trait-object iterator, and no `.iter()`/`.collect()` chain. `for` also
  desugars over vectors, arrays, slices, and token cursors.
- **A nominal compiler-level `String` type.** `string` is the language's byte
  container and `String` is its text spelling. `Bytes` is a nominal struct in
  `std/alloc/bytes.ae` over `Vec[u8]`; it is distinct from `String` and from
  `Vec[u8]`, but it is a standard-library type, not a compiler built-in. A
  validated `String` newtype with its own layout remains future work (B5).
- **Tuples, slices as general values, `const` items, module blocks, `where`
  clauses, associated types, trait objects, default trait bodies.**
- **`if`/`match`/`unsafe` as expressions, `?` in expression position, map
  literals, map index reads, or implicit numeric conversions.**
- **`i128`/`u128`.** `spec/types.md` lists them as long-term width names; the
  current parser and code generator implement the scalar set in `grammar.md`
  §3 (`i8`...`u64`, `isize`/`usize`, `f32`/`f64`, `bool`, `char`, `()`).

## Rule ids and traceability

Every normative statement (a rule, `must`, `shall`, or a defined rejection)
carries a unique tag of the form `[R:<chapter>.<slug>]`. The tag names the
chapter file and a short behavioral slug, for example
`[R:patterns.<slug>]` or `[R:memory.<slug>]`. Duplicate ids are a
build error. Descriptive text, examples, evidence tables, and historical notes
are not tagged.

A fixture pins the rules it exercises in its leading comment block:

```ae
// covers: R:patterns.exhaustive, R:patterns.bindings-borrow
```

`scripts/spec_coverage.py --check` enforces both directions: a tagged rule
with no fixture fails, and a `covers:` tag that names no rule fails. Fixtures
are collected from `tests/run`, `tests/ui`, `tests/types`, `tests/resolve`,
`tests/hir`, `tests/ui-json`, and the recursive `tests/legacy` package
corpus. The script also keeps the older `Cnnn` cross-reference honest: every
baseline conformance case must still be named by a spec chapter, and no
chapter may name a case outside the baseline.

Current status (2026-12-02): 118 rules across the 24 normative chapters,
pinned by 92 fixtures, with zero unpaired rules and zero dangling cases. The
`diagnostics-index.md` appendix carries one rule (code stability); its table
entries are generated evidence, not separate rules.

## Conventions used by the chapters

- `must`/`must not` mean the compiler enforces the rule (or is required to).
  "undefined behavior" is defined in `undefined-behavior.md`.
- Commands named as evidence (`ae emit-tokens`, `ae emit-ast`, `ae explain`)
  are inspection tooling; `emit-*` is unstable, as recorded in `spec/cli.md`.
- English is the documentation language; code identifiers and source spellings
  keep their exact case.
