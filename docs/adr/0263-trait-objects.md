# ADR-0263: Trait objects (`dyn Trait`)

- Status: Implemented (legacy and pure MIR/C backends)
- Date: 2026-12-15
- Associated Milestone: M3.1 trait surface, S1.B #8 groundwork

## Context

Trait dispatch was static: a bounded generic function received one concrete
implementation per instantiation, and a concrete receiver called its impl
directly. The plugin-facing surfaces of a coding agent need the opposite
shape: one list holds implementations of a trait chosen at run time
(`Vec[dyn Tool]`, hook lists, provider registries), and calls through an
element reach whichever implementation the element carries.

## Options

| Option | Pros | Cons | Resource Cost |
|---|---|---|---|
| A. A closed enum of concrete types at every extension point | No new compiler machinery | Every new implementation edits the central enum; third-party extensions cannot exist | none |
| B. Hand-written function-pointer structs | Works on the current backend | Every extension repeats the layout and adapter code; the compiler cannot check impl completeness or receiver kinds | none |
| C. Compiler-generated trait objects with a vtable per (trait, concrete type) | Open impl set, checked casts, ownership integrated with the existing move/drop rules | One pointer pair per object; per-program vtable tables; dynamic-call lowering in both backends | compile only; one indirection per call |

## Decision

**Option C**, in five parts.

1. **Spelling and casts.** `dyn Trait` is a type spelling in parameter,
   return and local-annotation positions, including `Vec[dyn Trait]`
   elements. `value as dyn Trait` requires an `impl Trait for T` for the
   operand's concrete type; it moves an owned operand into a fresh trait
   object. The cast is the only way to build one.
2. **Representation.** A trait object is an owned `AeDynObj` value:
   a vtable pointer, a payload pointer, and a drop thunk. Move checking and
   release follow the ordinary owned-type rules; the drop thunk destroys the
   boxed concrete value with its own destructor. A trait object can be passed
   by value, returned, stored in a struct field, or placed in a vector.
3. **Vtables.** The compiler generates one vtable type and one table per
   (trait, concrete type) pair used by the program. Each slot adapts the
   stored payload pointer to the impl method's declared receiver — `self`,
   `&self` or `&mut self` — and calls the mangled impl function. Method
   pruning keeps vtable-referenced impl functions reachable.
4. **Object safety.** A method may mention the trait's type parameter `T`
   only in its receiver. A method that takes or returns `T` elsewhere is
   rejected with E0301 when it is called dynamically, because the caller
   cannot know the concrete type.
5. **Backends.** The legacy tree/MIR pipeline lowers `dyn_cast` and
   `dyn_call` directly. The pure MIR pipeline records the vtables each body
   constructs in `Body::dyn_vtables`; the C code generator merges those
   records at module scope, emits the `AeDynObj` prelude before struct
   typedefs, and emits `dyn_cast`/`dyn_call` intrinsics for construction and
   dispatch. Both backends share the same ownership and release semantics.

## Evidence

- `tests/run/dyn_trait.ae` (+ `.stdout`): two implementations of a `Tool`
  trait, `&self` and `&mut self` dispatch, a trait-object parameter, a
  `Vec[dyn Tool]` with heterogeneous elements, and repeated mutable calls.
- `tests/run/dyn_trait_strings.ae` (+ `.stdout`): an owned string payload and
  dynamic dispatch through a function parameter and a vector element.
- Both fixtures run on the legacy and pure backends; the pure C output
  compiles with `gcc -std=c11 -Wall -Wextra -Werror` and passes ASan/UBSan.
- `cargo test --test execution` covers the full `tests/run` corpus for the
  tree, CFG, MIR and move-walk pipelines.

## Consequences

- Heterogeneous registries and hook lists become expressible without a
  closed enum; new implementations only add an `impl` block.
- Dynamic dispatch costs one vtable load and one indirect call; the object
  itself carries one payload allocation.
- The vtable and object layout are per-program compiler output, not a stable
  external ABI; native dynamic-library plugins still need an explicit ABI
  contract.
- Trait objects own their payload. Shared or borrowed trait objects
  (`&dyn Trait`, `Box[dyn Trait]` as a distinct pointer type) are not part of
  this decision.
