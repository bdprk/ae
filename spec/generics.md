# Generics Specification (M1 subset, current implementation)

Status: describes the implemented language (2026-11-26). Generic monomorphization is the only form: direct value, `&T`, `&mut T`, `&[T]`, `&mut [T]`, and `vec[T]` arguments can infer call-site type parameters, and declaration-site checks validate built-in operator bounds and trait method calls on type parameters — while every instantiation is still checked as concrete code.

## 1. Design Rules

### Hard Rules:
1. **Explicit or Argument-Inferred Call Arguments**: explicit type arguments are always accepted (`identity[i64](41)`, `Pair[string, i64]`). A bare generic function call infers a type parameter when that parameter is determined by at least one argument matching `T`, `&T`, `&mut T`, `&[T]`, `&mut [T]`, or `vec[T]` (`identity(41)`, `read_x(&pt)`, `slice_len(&vi)`, `set_first(&mut mv, 99)`, `vec_len(vec[10, 20])`); repeated occurrences must agree. Return-only parameters, `map[K, V]`, and generic type constructors do not participate in inference, so calls that still lack a parameter are rejected with the explicit-type-argument remedy. [R:generics.inference]
2. **One Argument List, One Layout**: `Pair[string, i64]` is the same type everywhere — freely assignable, passable, returnable. Different argument lists are different types and never interchangeable.
3. **Check at Declaration and Instantiation**: declaration-site checks validate built-in constraint tightening and trait method calls on `T` (even for unused generics), and every generic body is fully type-checked *after* substitution with the actual arguments; errors point at expressions in the generic body itself.
4. **Recursive Layouts Need Indirection**: a non-generic struct or enum name is registered before its body, so a self-reference through a pointer (`struct Node { next: *mut Node }`), a `Box[T]`, or an enum wrapper whose payload is one of those resolves and has a finite layout. A field, payload, or array element that reaches the declaration itself inline has no finite layout and is rejected (E0303). [R:generics.layout-and-checks]
5. **Annotated Bare Variants**: a bare prelude variant (`Option::None`, `Result::Ok(..)`) used as a value takes its type arguments from the expected enum type — a `let`/`var` binding annotation, a struct field's declared type, a call parameter's declared type, or a function's declared return type — and its payload is checked against the instantiated variant, including nested bare payloads. Without an expected type the program is rejected with E0502 and the annotation remedy. [R:generics.annotated-variant]
6. **Generic Containers**: `Vec[T]` accepts scalar, `string`, Copy enum, owned struct, owned map, and nested-vector elements; `Map[K, V]` accepts `string` or `i64` keys with `i64`, `f64`, or `string` values (`i64` keys pair with `i64`, `f64`, or `string` values). Indexing, iteration, and release follow the concrete element or key/value type. [R:generics.containers]
7. **Copy Prelude Instantiations**: `Option[T]` and `Result[T, E]` are Copy when every instantiated payload is Copy (`Option[i64]`, `Result[i64, i64]`); an owned payload (`string`, vector, map, non-Copy struct or enum) keeps move semantics. [R:generics.prelude-copy]

### Non-Goals (this version):
- No user-defined traits as constraints: the four built-in constraint names are fixed and not extensible.
- No constraints on generic structs or enums (functions only).
- No `&T` as a return type, struct field, or enum payload.

## 2. Type Parameters

- Written after the name: `struct Pair[K, V]`, `enum Either[T, U]`, `fn identity[T](x: T) -> T`.
- Single uppercase letters (`T`, `U`, `K`, `V`), at most 8 per declaration, no duplicates.
- `main` cannot be generic. [R:generics.parameter-rules]

## 3. Generic Structs

`struct Pair[K, V] { left: K, right: V }` — the declaration produces no layout; only an instantiation (`Pair[string, i64] { left: "a", right: 1 }`) is a concrete struct.

- Type arguments may be any nameable type: scalars, `string`, `vec`, `vec[string]`, `map[string, i64]`, `map[i64, string]`, structs, enums, or nested instantiations (`Pair[string, Pair[string, string]]`). Enum payloads accept the same value types (scalars, `string`, vectors, plain and owned structs, nested enums); raw pointers are rejected with E0402.
- Field access, field assignment, move, and drop rules are the concrete ones per instantiation: an owned field of a local struct with no `Drop` impl may be moved out under the ADR-0250 partial-move rule (the moved field is forfeited in place and disjoint fields stay readable); `p.right = value;` releases the old value first and **owns** the written value afterwards (an owned variable on the right side is consumed); scope exit releases the fields that remain initialized, according to the instantiated types. [R:generics.struct-instantiation]
- `pub struct Pair[K, V]` imports like any `pub` item; each program supports at most 256 struct types (regular + all instantiations).

## 4. Generic Enums

`enum Either[T, U] { Left(T), Right(U), Both(T, U), Neither }` — same parameter rules as structs; payloads may be type parameters or fixed value types (scalars, `string`, vectors, plain and owned structs, nested enums). `()` is a valid payload and carries no value, so a variant whose only payload is unit is written without bindings (`Result::Ok =>`); `Result[(), string]` is exactly the `StatusResult` family (ADR-0233). [R:generics.enum-payloads]

- Construction names the instantiation: `Option[string]::Some("x")`, `Either[string, i64]::Both("n", 3)`.
- `match` uses the **declaration name** (`Option::Some(v)`); the binding's actual type comes from the matched value (see `spec/patterns.md`). A struct payload binding is a read-only `&Struct` place, so its fields read normally.
- The predefined `Option[T] { Some(T), None }` and
  `Result[T, E] { Ok(T), Err(E) }` are public to all files. At most 256 enum
  types per program (built-in + fully instantiated), reported at the
  instantiation site.

## 5. Generic Functions

`fn identity[T](x: T) -> T { return x; }` — the declaration produces no function; each call site (`identity[i64](41)` or `identity(41)`) instantiates one: parameter types, return type, and body are re-checked after substitution.

- **Call-site argument inference (P2.5.2):** a bare generic call infers each type parameter `T` from arguments matching `T` (direct value), `&T`, `&mut T`, `&[T]` (from `vec[T]`, fixed array, or slice window), `&mut [T]`, or `vec[T]`. Different parameters infer independently, fixed parameters still check normally, and repeated uses of `T` must accept the same concrete type. The implementation lowers arguments once, instantiates through the same cache as an explicit call, and performs the ordinary post-instantiation argument, borrow/mutability, and body checks (`&mut T` / `&mut [T]` still require mutable bindings and reject aliasing mutable borrows). Return-only type parameters, `map[K, V]`, and generic struct/enum constructors still require explicit type arguments.
- Mismatched argument counts or types error at the call site. Body errors point at the declaration-site expressions (e.g. `'+' requires two strings` inside the generic body).
- The same argument list is instantiated once and cached: `identity[i64]` is the same C function everywhere. [R:generics.instantiation]
- Type parameters flow into other generics: `fn double_wrap[T](x: T) -> Option[T] { let inner = wrap[T](x); return inner; }` resolves under the current substitution table.
- `pub fn` generics instantiate **across files**: instantiation treats the declaration file as the "current file", so the body may call the declaration file's private functions and types.
- Direct or indirect self-instantiation with the same argument list is rejected at the cycle closure (`is already being instantiated with these type arguments`); recursion with differing arguments is permitted.

## 6. Generic Borrowed Parameters `&T`

`fn size_of[T](value: &T) -> i64` learns `T` at each instantiation site; `&T` maps to the existing read-only borrows with no new lifetimes, borrow kinds, or runtime type information:

| Type Argument | `&T` Instantiates To | Call Site Syntax | Inside the Body |
|---|---|---|---|
| `string` | `string` view | `size_of[string](text)` | `len`, `contains`, `==`, `print`, `+` (copy) |
| `vec` | `&vec` | `size_of[vec](&numbers)` | `len`, indexing, `for x in v`, re-borrowing |
| `vec[string]` | `&vec[string]` | `size_of[vec[string]](&words)` | `len`, indexing (view), `for x in v`, re-borrowing |

- Call-site shape follows the concrete type exactly as non-generic calls do: views passed directly, vector borrows written with `&`. Nothing is moved; the original stays readable and writable after the call.
- Instantiating `&T` with a type that has no read-only borrow (`i64`, `bool`, structs, enums, maps, arrays) reports `has no read-only borrow` at the instantiation site; writing `&T` in a non-generic function reports `unsupported borrow type`. [R:generics.borrow-t]
- `&vec` / `&vec[string]` re-borrow into another read-only parameter (`fn outer(v: &vec) { return inner(&v); }`); mismatched forwarding (`&vec[string]` to `&vec`) is rejected.
- **Known shape limitation**: nesting one `&T` template call inside a generic body varies its call syntax with `T` (`string` passes bare, `vec` needs `&`) — reliable only for the `string` shape today; other shapes separate into concrete functions.

## 7. Constraints

`fn add[T: Add](a: T, b: T) -> T { return a + b; }` — multiple constraints join with `+` (`T: Add + Eq`); different parameters are constrained individually (`fn f[T: Copy, U: Ord](...)`). Constraints exist **only on generic functions**.

Four built-in constraints with fixed names:

| Constraint | Allowed Arguments | Capability |
|---|---|---|
| `Add` | `i64`, `string`, `f64` | `+` (addition or concatenation) |
| `Eq` | `i64`, `bool`, `string`, `f64` | `==`, `!=` |
| `Ord` | `i64`, `f64` | `<`, `<=`, `>`, `>=` |
| `Copy` | `i64`, `bool`, `f64` | Repeatable reads, no drops |

Checked at two levels, **both of which only reject, never permit**:

1. **Call site**: the argument type must be in the constraint's allowlist; the error lists the permitted types. Applies across files for `pub fn`.
2. **Declaration site**: for constrained functions, the **intersection** of all constraint allowlists is the valid set; the body is scanned for operations applied to type parameters, and if a valid type does not support such an operation, the declaration is rejected (`the constraint still admits bool, which does not support it`). Conservative by design: only identifiers immediately adjacent to operation tokens are examined; call results, subscripts, fields, and indeterminate locals are skipped — **false negatives are permitted** (the instantiation check still catches them), **false positives are not**. [R:generics.constraints]

Unknown constraints (`T: Printable`), duplicate constraints (`T: Add + Add`), and constraints on structs/enums are rejected at the declaration site.

**Declaration-site trait method checking (P2.5.4):** for user-defined trait bounds (`[T: Area]`, `[T: TraitA + TraitB]`), the compiler also checks method calls on `T`, `&T`, `&mut T`, and local bindings typed via `T` (explicit `let copy: T = shape;` or inferred from a trait method return `let cloned = v.clone_val();`, as well as chained calls `v.clone_val().nope()`) at the **declaration site**, even when the generic function is never called. Both method syntax (`x.method(...)`) and function syntax (`method(x, ...)`) are checked:
- Calling a method on an unbounded type parameter `T` is rejected (`generic function '...' calls method '...' on unbounded type parameter 'T' (add a trait bound that defines '...')`).
- Calling a method not defined by any of `T`'s trait bounds is rejected (`generic function '...' calls missing method '...' on type parameter 'T' with bounds '...' (no bound defines '...')`).
- Arity mismatches and ambiguous method names across multiple trait bounds (`TraitA + TraitB`) are rejected at the declaration site.
Instantiation-site checking still verifies that the concrete argument type has an `impl` for every required trait. See `spec/methods_and_traits.md`.

## 8. Diagnostics Summary

No dedicated E-codes are assigned in this version; move-related rejections reuse E0102 (`spec/diagnostics.md`). Named messages: omitted type arguments, argument count/type mismatch, `has no read-only borrow`, `unsupported borrow type`, the instantiation-cycle message, the constraint allowlist message (`type argument 'X' for 'Y' does not satisfy 'Z'; that constraint allows ...`), and the declaration-site tightening message.

## 9. Test Matrix

| # | Case | Expected |
|---|---|---|
| G1 | `identity[i64]` / `identity[string]` both called | Two instantiations, correct values |
| G2 | Omitted type arguments with no direct-value evidence | Rejected, names the fix |
| G2a | Omitted type arguments with direct-value evidence | Infers each parameter; repeated occurrences must agree |
| G2b | Omitted type arguments with `&T`, `&mut T`, `&[T]`, `&mut [T]`, or `vec[T]` | Infers `T`; rejects conflicts, immutable `&mut`, and aliasing `&mut` |
| G3 | `Pair[string, i64]` assigned, passed, returned as one type | Single layout, runs |
| G4 | `Pair[string, i64]` mixed with `Pair[i64, i64]` | Rejected (type mismatch) |
| G5 | Owned field write `p.right = value;` consumes an owned variable; scope exit releases fields | Leak-clean, use-after-move rejected |
| G6 | Nested instantiation `Pair[string, Pair[string, string]]` | Runs |
| G7 | Generic enum matched via declaration name for two instantiations | Binding type follows the subject |
| G8 | Generic body error points at the declaration-site expression | Correct location |
| G9 | Cross-file instantiation of a `pub fn` generic that calls a private helper | Runs |
| G10 | Self-instantiation cycle | Rejected at the cycle closure |
| G11 | `&T` instantiated with `string` / `vec` / `vec[string]` | Correct call-site shapes, read-only inside |
| G12 | `&T` instantiated with `i64` | Rejected (`has no read-only borrow`) |
| G13 | `&vec` re-borrowed into another read-only parameter | Runs; pointer passed through |
| G14 | `T: Add` called with `string` and `i64` | Both allowed |
| G15 | `T: Copy` body using `+` | Rejected at the declaration site (tightening) |
| G16 | Unknown / duplicate constraint | Rejected at the declaration site |
| G17 | Unused generic calling missing/unbounded/ambiguous/wrong-arity trait method | Rejected at the declaration site |
| G18 | Bare `Option`/`Result` variants annotated by binding, struct field, call parameter, or return type | Runs, including nested bare payloads |
| G19 | Struct payloads in `Option`/`Result`, payload field reads, and owned-struct payload release | Runs; fields read; leak-clean |
| G20 | Nested `Vec[Vec[T]]` index/field reads; `Map[i64, i64]` / `Map[i64, string]` / `Map[i64, f64]` builtins and iteration | Runs on legacy, pure and interp; leak-clean |
| G21 | A map place through a nested struct-field chain (`a.m.counts`) for store/read/has/len, including `&mut self` and `&mut` receivers | Runs on legacy, pure and interp; leak-clean |
| G22 | `Option`/`Result` Copy when all instantiated payloads are Copy; owned payloads keep moves; `Vec[Option[i64]]` | Runs on legacy, pure and interp |
| G23 | Generic declarations store `Vec[T]` / `Map[K, V]` fields and `Vec[T]` enum payloads | Runs on legacy, pure and interp |
| G24 | Bare generic calls infer through the canonical `Vec[T]` / `&Vec[T]` / `&Map[K, V]` spellings; `c_size_of`/`c_align_of` answer them (48/8, 40/8) | Runs on legacy, pure, release and interp |
| G25 | A shared borrow of a field path (`&obj.field`, nested `&obj.inner.items`) infers a generic call's type arguments for `&Vec[T]`, `&Map[K, V]`, `&vec[T]` and `&map[K, V]` | Runs on legacy, pure, release and interp |

See `examples/generic_fn.ae`, `examples/generic_owned.ae`, `examples/generic_borrow.ae`, `examples/generic_impl.ae`, `examples/nested_generics.ae`, `examples/constraints.ae`, `examples/generic_constraints.ae`, `tests/run/generic_impl.ae`, `tests/run/generic_inference_p25.ae`, `tests/run/enum_generic_impls.ae`, `tests/run/nested_generics.ae`, `tests/run/annotated_enum_inference.ae`, `tests/run/enum_struct_payloads.ae`, `tests/run/nested_vector_index.ae`, `tests/run/nested_vector_fields.ae`, `tests/run/int_keyed_map.ae`, `tests/run/int_float_map.ae`, `tests/run/nested_map_fields.ae`, `tests/run/copy_prelude.ae`, `tests/run/vector_of_maps.ae`, `tests/run/vector_map_literal.ae`, `tests/run/generic_vec_field.ae`, `tests/run/generic_map_field.ae`, `tests/run/container_spelling_inference.ae`, `tests/run/field_borrow_inference.ae`, `tests/generic_inference_p25.rs`, `tests/generic_trait_check_p25.rs`, and the corresponding `ui` snapshots.
