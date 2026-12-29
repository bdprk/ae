# Code style: elegance rules

This is the standing style for the AE repository. "Elegant" here is concrete:
small names for small ideas, one owner per concept, no duplicated algorithms,
and data structures that make invalid states hard to represent.

Mechanical rules are enforced, not restated here: file budgets, the crate DAG,
forbidden global state, documentation links, commit subjects and CLI behavior
run in `scripts/arch_lint.py`, `scripts/docs_lint.py`,
`scripts/check_commits.py` and `scripts/verify_cli_features.py`. This guide
covers the judgment calls those scripts cannot make. When prose and a script
disagree, the script wins.

## Modules and files

- One module owns one concept. The remaining monoliths and their target splits are tracked in [architecture/overview.md](architecture/overview.md); do not add a new responsibility to one when a small module owns it cleanly. Split a file before it crosses the 750-line mechanical ceiling in `scripts/arch_lint.py`, or when two unrelated responsibilities share it.
- Prefer a directory module (`foo/mod.rs` + `foo/*.rs`) over a monolith.
- The compiler pipeline is layered: `ae-syntax` (grammar) -> `ae-hir`
  (names and modules) -> `ae-typeck` (type checking) -> `ae-mir` (lowering
  and analysis) -> backends. These layers share type identities from `ae-ty`. A lower layer never imports a higher one.
- `std/core` has no OS/allocation dependency; `std/alloc` adds allocation;
  `std/std` adds hosted services. Keep the layering explicit.

## Types and data

- A multi-field concept gets a named struct. Avoid tuple enum variants with
  more than two fields; use `Variant { name: Type, ... }`.
- Prefer a typed enum over boolean parameters describing modes.
- Keep type state local: `MoveState`, `FieldMove`, `PackageEntry` are examples
  of structs that should own their fields and transitions together.
- A wrapper over a tuple is only allowed for a true zero-cost newtype; do not
  scatter raw tuples through public signatures.
- Public API types have doc comments; internal types are named for the domain,
  not for their representation.

## Functions

- One function does one thing. Use early returns for guards; keep the happy
  path unindented.
- Do not duplicate an algorithm for each concrete type. Write the generic
  function once and make concrete wrappers delegate.
- Errors are `Result` values with context; `panic!`/`unwrap` only where the
  invariant is structurally impossible and documented.
- Prefer pure helper functions at module scope; methods should express an
  operation on the receiver, not hide unrelated logic.
- A function with more than ~6 parameters or ~40 lines is a split signal unless
  it is generated/deserialization code.

## Naming

- Names say what the value means, not how it is stored: `source_type` over
  `t`, `field_move` over `df`, `read_all` over `reader_read_all_impl`.
- `try_` returns a recoverable result; a trap/fatal path is named `panic` or
  documented as a trap.
- Avoid abbreviations except established language terms (`ast`, `mir`, `cabi`).

## Documentation

- Only significant docs live in the repository: `README.md`, `AGENTS.md`, the
  `spec/` book, `docs/current-language.md`, `docs/resource-model.md`,
  `docs/conformance.md`, `docs/stabilization/breaking-changes.md`, the active
  ADR set, and this style guide.
- Process records, handovers, failure logs, old plans and superseded ADRs live
  in the external archive, never in the repository.
- Comments explain why a non-obvious choice is correct; do not narrate code.

## Tests

- Tests pin observable behavior; they are not a place to accumulate ceremony.
- Prefer one focused acceptance fixture over many near-duplicates.
- A refactor must keep the narrowest relevant test green; full release gates
  belong to the release train, not every edit.

## Refactor checklist

1. Name the concept that is currently implicit.
2. Introduce the struct/enum that makes the state explicit.
3. Move the logic next to its owner.
4. Delete the old duplicated path.
5. Compile and run the narrowest test.

## Design lineage: Zig and Go

AE should learn from two languages that get simplicity right:

- **Zig**: explicit allocators on every allocating API, no hidden control flow,
  no hidden allocations, errors as values, explicit casts, small core language,
  and a build system that is itself ordinary code.
- **Go**: one canonical formatting, a small orthogonal feature set, composition
  over inheritance, small interfaces, fast whole-program builds, boring and
  readable code over clever abstractions.

Concrete AE rules derived from them:

1. Allocating std APIs take an explicit allocator (or use `SystemAllocator` by
   name); no API allocates behind the caller's back.
2. Lowering and codegen never invent hidden control flow or hidden releases;
   every drop and branch is visible in the statement/MIR graph.
3. One concept has one canonical spelling. Editions carry migrations; the
   canonical printer is the only spelling diagnostics and dumps show.
4. Prefer a small trait/interface surface with static dispatch over trait
   objects and inheritance hierarchies.
5. `ae fmt` is canonical; hand-formatted variations are not a style choice.
6. Recoverable failures are `Result` values. A trap is a broken language
   contract, not a normal error path.
7. Boring code wins. A reader should understand a function from its name,
   parameters and body without cross-referencing three abstraction layers.
8. No global mutable registries. State is owned by an explicit context/value.
