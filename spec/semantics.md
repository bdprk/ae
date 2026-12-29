# Frozen semantics index (S1.C)

> Status: the rules below are the **1.0 semantics**, each pinned by a
> conformance case (`tests/conformance.rs`). Where a rule lives in a detailed
> spec chapter, this file links it; where it is only in an ADR, the rule is
> restated here. A change to any rule needs an edition and a new case id
> (M8.1.01 policy).

## 1. Integers

- Integer widths: `i8`, `i16`, `i32`, `i64`, `isize`, `u8`, `u16`, `u32`,
  `u64`, `usize` (the implemented set; `i128`/`u128` in `spec/types.md` are
  aspirational and not part of the 1.0 surface).
- Unsuffixed integer literals are `i64`; no literal suffixes; other widths use
  `as`.
- `+`, `-`, `*`, unary `-`, `/`, `%` trap on overflow; `/` and `%` trap on
  zero and `MIN / -1`; **shifts trap when the count is negative or `>= width`**
  (C011). Traps are identical in debug and release (Hard Rule 7) and carry the
  source position.
- `as` between integer widths truncates two's complement (C012); a constant
  operand outside the destination range is a compile-time diagnostic (C012).
  `as` int→float rounds; float→int traps on out-of-range or non-finite values.
- `wrapping_*`, `checked_*` (`Option[T]`) and `saturating_*` methods are the
  explicit opt-outs. `char` converts only through `as u32`/`as char` with
  scalar-value validation.
- `spec/types.md` §2.1.1 is the long form of this section. [R:semantics.integers]

## 2. Floating point

- IEEE 754 binary32/binary64. NaN comparisons are IEEE: `==` false, `!=` true,
  `<`/`<=`/`>`/`>=` false.
- `min`/`max` are the runtime's total-order helpers (ADR-64): one NaN operand
  yields the other, two NaNs yield NaN, and `min(-0.0, 0.0) == -0.0`,
  `max(0.0, -0.0) == 0.0` (signed-zero rule). Pinned by the interpreter-parity
  suite (`min`/`max` case) and the float fixtures.
- Printing uses the canonical shortest-round-trip form with a two-digit
  exponent (`1e+308`, `0.000123`), identical on every backend. [R:semantics.floats]

## 3. Evaluation order

- Expressions evaluate left to right: binary operands, call arguments, struct
  literal fields, and index-then-value for stores (C013).
- `a[i] = v` evaluates `a`, then `i`, then `v`; overloaded arithmetic is
  expanded in the same order.
- `?` evaluates its operand, then either propagates or binds; a propagated
  error path releases every live owned local/temporary exactly once (M2.4 drop
  elaboration fixtures). [R:semantics.evaluation]

## 4. Drop order

- Owned values are released in reverse declaration order at scope exit (C010).
- Fields drop in declaration order inside their owner; a moved-out value is
  never released by its old slot; overwrite releases the old value before the
  new one is stored (drop-elaboration fixtures, ADR-0204).
- `break`/`continue`/early `return` release the locals that go out of scope on
  that path exactly once; the guard types (`Drop` impls) run at scope exit. [R:semantics.drop]

### Deferred actions

Each execution of `defer { ... }` registers an action in the current block.
When control leaves a block, its actions run in reverse registration order.
A loop iteration has its own block. A `continue` or `break` runs the actions
of the blocks it exits and leaves enclosing registrations intact. A `return`
evaluates its result first. Error propagation with `?` runs only the actions
already registered on the failing path.

The action observes bindings at exit. A read of a value that has since moved
is a compile-time error. Actions may register their own nested actions.
A deferred block cannot return from its enclosing function, propagate an
error out of the block, or jump to an outer loop. A loop inside the action
may use its own `break` and `continue`. See [regression cases](../tests/defer.rs).

## 5. Panic policy

- `panic`/trap aborts the process with `ae:<line>:<col>: <message>` and exit 1.
- A child-thread failure is recorded and surfaced at `wait(handle)`; already
  joined siblings run to completion first (ADR-0217).
- FFI boundaries never unwind: a foreign frame cannot catch or resume an AE
  failure, and an AE `Drop` in a foreign thread is not run after abort. [R:semantics.panic]

## 6. UTF-8 and strings

- `string` is a byte container. `read_file`/`read_stdin`/`read_file_bytes`
  round-trip arbitrary bytes (ADR-0244).
- Character operations (`slice` with a non-boundary index, `utf8_len`,
  `utf8_prefix`, `split`, `lines`, `trim`) validate UTF-8 and trap on a
  boundary split (`string index splits a UTF-8 character`, C005).
- `std/core/utf8.ae` provides `is_utf8`/`utf8_error_offset` for callers that
  need validation of untrusted bytes. The B5 split makes `Bytes` a nominal
  struct distinct from `String` and from a bare `Vec[u8]`; a validated `String`
  newtype that guarantees UTF-8 at the type level remains 1.x work.

## 7. C ABI surface

- Scalars (`i64`-family, `f32`/`f64`, `bool`, `char`), `#[repr(C)]` structs
  (by value or pointer), `*const T`/`*mut T`, and `fn(..) -> T` callbacks with
  C-ABI-shaped signatures (M7.1.04).
- Extern calls are `unsafe`; `#[no_mangle]` exports link under their own name;
  `extern "C"` declarations without bodies rely on the host's linker.
- Layout queries: `c_size_of`/`c_offset_of` agree with a compiled C probe for
  `#[repr(C)]` mixed-width structs (M7.1.02 test); the natural layout of an
  ordinary struct agrees with the struct the C emitter defines for this
  compilation (`tests/run/box_plain_struct.ae`).

## 8. Conformance case map

| Case | Rule |
|---|---|
| C001 | run output/exit contract |
| C002 | integer overflow trap |
| C003 | division by zero trap |
| C004 | index out of bounds trap |
| C005 | UTF-8 boundary trap |
| C006 | rejected-program diagnostic shape |
| C007 | `check --json` shape |
| C008 | usage errors exit 2 |
| C009 | match exhaustiveness |
| C010 | drop order |
| C011 | shift count trap |
| C012 | integer cast truncation/constant range |
| C013 | left-to-right evaluation |
| C014 | `?` releases live locals exactly once before publishing the error |
| C015 | edition 2026 accepts only the canonical container spellings; 0.x keeps lowercase, while the diagnosis names `Vec[T]` and `ae fix --migrate` |
| C016 | sequential partial field moves keep disjoint Copy fields readable |
