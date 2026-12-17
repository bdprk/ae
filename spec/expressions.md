# Expressions and Evaluation Order (S2, first draft)

Status: first draft, 2026-12-01. This chapter is the normative description of
expression semantics in the implemented language. It merges the rules that were
previously scattered across `docs/current-language.md`, the frozen index in
`spec/semantics.md`, and the relevant ADRs (ADR-0205, ADR-0232, ADR-0236,
ADR-0244, ADR-0250). Where a rule is not implemented, the chapter says so
explicitly instead of describing an aspiration.

Expression syntax lives in `spec/grammar.md` §6. The Pratt binding-power table
is repeated here because evaluation order is defined together with precedence.

## 1. Evaluation model

1. **Left to right.** Operands of a binary expression, call arguments, vector
   literal elements, array literal elements, and enum payloads are evaluated
   from left to right. This order is observable: side effects (calls, `print`,
   mutation) happen in that order. Conformance case C013 pins
   `side(1) + side(2)` printing `1` then `2`.
2. **Place before value.** An assignment evaluates the target place before the
   right-hand side: `a[i] = v` evaluates `a`, then `i`, then `v`. A compound
   assignment `a[i] += v` evaluates the place once, reads the old value, then
   evaluates `v`, applies the operator, and stores the result.
3. **Struct literals are the one source-order exception.** Field initializers
   may be written in any order, but they are evaluated in **declaration order**
   of the struct type. Missing, duplicate, or unknown fields are rejected before
   evaluation.
4. **Short circuit.** `&&` evaluates its right operand only when the left is
   `true`; `||` only when the left is `false`. `&`, `|`, and `^` are bitwise
   integer operators and always evaluate both sides.
5. **Temporaries die at the end of the statement.** An owned value produced by
   a literal or a builtin (`slice`, `trim`, `to_string`, `read_file`, ...) and
   not moved into a binding is released at the end of the statement that
   consumed it. A temporary passed to a borrowed parameter is released after
   the call returns. [R:expressions.evaluation-order]
6. **Propagation is a statement tail.** `let x = e?;` and `call()?;` evaluate
   `e` first; on `Err`/`None` all live owned locals are released and the value
   is returned; on `Ok`/`Some` the payload is bound or discarded. `?` is not an
   expression operator and never appears mid-expression. [R:expressions.propagation]
7. **No implicit conversions.** Every arithmetic and comparison operand pair
   must have the same type; mixing `i64` and `f64`, or two integer widths, is a
   type error. Convert explicitly with `as`, `to_f64`, `to_i64`, or `to_string`.

## 2. Literals

| Literal | Type | Notes |
|---|---|---|
| `123` | `i64` | decimal; no sign, suffix, underscore, or base prefix; range `0..=i64::MAX`; form negatives with unary `-` |
| `1.5`, `0.25`, `1e3`, `2.5e-3` | `f64` | a decimal point or exponent is required; the value must be finite and must not underflow a nonzero literal to zero |
| `true`, `false` | `bool` | |
| `"text"` | `string` | owned UTF-8 byte buffer; escapes `\n \t \r \\ \"` only |
| `'a'`, `'\n'`, `'\u{4E2D}'` | `char` | one Unicode scalar value |
| `()` | `()` | the unit value; no storage |

Float printing is canonical and backend-independent: `nan`, `inf`, and `-inf`
have fixed spellings; finite values use the shortest round-tripping
representation (fixed or scientific, preferring fixed on equal length), with
`.0` appended when neither form supplies a decimal point or exponent. Examples:
`print(1.0)` prints `1.0`, `print(1e16)` prints `1e+16`.

`f32` exists as a width (`1.5 as f32`) but has no literal suffix; an unsuffixed
float literal is `f64`. Narrower integer types (`i8` ... `u64`, `isize`,
`usize`) are reached with `as`, not suffixes.

## 3. Operators

### 3.1 Arithmetic

- `+`, `-`, `*`, `/`, `%` require two operands of the same numeric type.
  Integer arithmetic is checked: overflow, division by zero, and `MIN / -1`
  trap with the operator's source position and exit status 1. The traps are
  identical in debug and release builds.
- `%` is defined for integers only; float remainder is rejected.
- Float `+`, `-`, `*`, `/` follow IEEE 754 binary32/binary64. Float division by
  zero traps like integer division (it does not produce `inf`); float overflow
  produces `inf`, underflow produces subnormals or zero, and NaN follows IEEE.
  Fast-math is not used.
- Unary `-` applies to signed integers and floats; unary `-` on an unsigned
  integer is rejected. Unary `!` applies to `bool`.
- The explicit opt-outs from trapping integer arithmetic are methods:
  `wrapping_*`, `saturating_*`, and `checked_*` (`checked_*` returns
  `Option[T]`). They are ordinary methods, not operators. [R:expressions.arithmetic]

### 3.2 Comparison and logic

- `==`, `!=` compare two same-width integers, two same-width floats, two
  `char`s, two `bool`s, or two strings/views (by byte content). `<`, `<=`, `>`,
  `>=` compare same-width integers, same-width floats, or two `char`s.
- NaN comparisons follow IEEE: `==` and ordering comparisons are false for a
  NaN operand; `!=` is true.
- Comparisons produce `bool` and cannot be chained: `a < b < c` is a type
  error because `a < b` is `bool`.
- `&&` and `||` require `bool` operands and short-circuit. `!` negates a
  `bool`.
- `&`, `|`, `^`, `<<`, `>>` require two integers of the same width. Shifts by
  a negative count or a count at least the operand width trap. [R:expressions.comparison-logic]

### 3.3 String concatenation

`+` with two `string`/view operands concatenates. It consumes owned `string`
operands and copies a view into a new owned string; the view itself stays
readable. Concatenating a view and an owned string is allowed. String equality
`==`/`!=` compares content, not identity. The result of `+` is a fresh owned
string whose bytes are released like any other owned value.

### 3.4 Precedence and associativity

| Tier | Operators | Associativity |
|---|---|---|
| 1 | `\|\|` | left |
| 2 | `&&` | left |
| 3 | `\|` | left |
| 4 | `^` | left |
| 5 | `&` | left |
| 6 | `==` `!=` `<` `<=` `>` `>=` | left (result cannot feed another comparison) |
| 7 | `<<` `>>` | left |
| 8 | `+` `-` | left |
| 9 | `*` `/` `%` | left |
| 10 | unary `-` `!` | prefix/right |
| postfix | `()` `[]` `.` `::` `as` `{...}` | left, tighter than all binary |

Full grammar: `spec/grammar.md` §6.2. Examples: `-a * b` is `(-a) * b`;
`a + b * c` is `a + (b * c)`; `a || b && c` is `a || (b && c)`.

## 4. Casts and conversions

- `x as T` between integer widths truncates two's complement; a constant
  operand outside the destination range is a compile-time diagnostic. Between
  integers and floats, `int -> float` rounds to the nearest representable
  value and `float -> int` traps on a non-finite or out-of-range value.
- `char as u32` and `u32 as char` are the character conversions; the scalar
  value is validated. Arithmetic is not defined on `char`.
- `&x as *const T` / `&mut x as *mut T` is the safe address-of cast; the
  operand must be a bare local variable whose pointee is not owned.
- `p as *const U` / `p as *mut U` retags a raw pointer; `p as usize` and
  `usize as *const T` round-trip an address and are safe casts, but using the
  result to access memory is `unsafe` and must obey `spec/undefined-behavior.md`.
- `to_f64(n)`: `i64 -> f64`; succeeds only when `|n| <= 2^53`. `to_i64(x)`:
  `f64 -> IntResult`, accepting only finite exact integers in the `i64` range.
  `to_string(v)` renders integers, floats, chars, and strings with the canonical
  spellings. These are builtin functions, not implicit coercions. [R:expressions.casts]

## 5. Calls

- A plain call `f(a, b)` evaluates the arguments left to right and passes each
  according to its parameter type: owned parameter types move the argument
  (`string`, `Vec`, `Map`, struct, enum), read-only borrow parameters borrow it
  (`&string`, `&vec`, `&Struct`, `&[T]`), and `&mut` parameters require a
  writable place.
- A generic call spells its type arguments explicitly (`identity[i64](41)`) or
  infers them from arguments matching `T`, `&T`, `&mut T`, `&[T]`, `&mut [T]`,
  `vec[T]`, `&vec[T]`, `&map[K, V]`, or a single-parameter composite. A
  return-only type parameter may be inferred from a typed `let` annotation.
- A method call `value.m(args)` is an ordinary function call whose first
  parameter is the receiver. A by-value receiver moves the value; a `&self`
  receiver auto-borrows it for the call and the caller keeps ownership; a
  `&mut self` receiver requires a `var` binding and exclusive access for the
  call. Ordinary calls have no method table; a call through `dyn Trait`
  dispatches through the trait object's vtable (ADR-0263).
- An associated function `Type::new(args)` has no receiver. `Enum::Variant(...)`
  is a variant construction, not a call.
- A callable value (`fn(T) -> R`, a non-capturing closure, or a safe function
  name) is called with the same argument rules. Calling an `unsafe fn` or an
  `extern "C"` declaration requires an enclosing `unsafe` block (E0701).
- A bare statement whose expression is a call must end with `?` unless it is a
  statement builtin or the call returns unit; otherwise the compiler rejects
  it. There is no other expression-statement form. [R:expressions.calls]

## 6. Indexing

- `v[i]` reads a vector, fixed array, or slice element. `i` must be an integer
  (`i64` or another integer width accepted by the checker); the index is
  bounds-checked against the current length on every read and write, in every
  build mode. An out-of-range index traps with the index expression's position.
- `v[i] = value` evaluates `v`, then `i`, checks the index, then evaluates the
  right-hand side, releases the old element (if owned), and stores the new one.
  A compound form `v[i] += value` evaluates the place once and reads the old
  value before the right-hand side.
- The postfix chain accepts an index after a name, a field, a qualified path,
  or a call result; a second index directly on an index (`v[0][1]`) is not part
  of the chain, so bind the inner vector to a name first. Indexing a map
  (`m[k]`) is a read rejection; `map_get(m, k)` returns `IntResult`/`FloatResult`.
- Array and vector indices are `i64`-compatible integers; a float index is
  E0201. [R:expressions.indexing-field-access]

## 7. Field access and method receivers

- `p.x` reads a struct field. Scalar (`Copy`) fields are copied immediately, so
  later deallocation of the struct does not affect the copy. Owned fields are
  read-only views; they cannot be moved out except through the partial-move
  rule below.
- `p.x = value` requires a mutable root; the old owned value is released before
  the new one is stored, and an owned variable on the right side is consumed.
  Nested stores (`o.m.inner.n = 5`) resolve field by field from the root.
- `p.x.y` reads nested fields. A method call on a field (`plot.origin.distance()`)
  is rejected by the current method receiver rule; bind the field first or read
  its scalar members.
- A field move `let s = p.field;`, `return p.field;`, `dest = source.path;`
  or `dest.path = source.path;` is accepted only for a local struct with no
  `Drop` impl. The named field is forfeited in place, the rest of the struct
  stays usable for disjoint reads, and moving the whole source afterwards is
  rejected. Assignment moves snapshot the leaf before releasing the old
  destination, and their source and destination places must not overlap.
  Other field/element move shapes remain rejected.
- Auto-borrow applies only to method receivers, not to fields: `value.m()`
  borrows `value` for `&self`, but `field.m()` needs the field to be a bare
  receiver shape the checker supports.

## 8. Struct and enum literals

### 8.1 Struct literals

`Point { x: 1, y: 2 }` constructs a struct. Rules:

- Fields may appear in any order; each declared field must appear exactly once.
  Unknown, missing, or duplicate fields are compile-time errors.
- Field values are evaluated in declaration order (not source order); each
  value is moved into its field if owned.
- A generic literal spells its type arguments: `Pair[string, i64] { left: "a",
  right: 1 }`. `Self { ... }` is legal inside an impl block and means the impl's
  type.
- A struct value owns its fields: assignment, passing by value, and `return`
  move the whole struct.

### 8.2 Enum literals

`Shape::Circle(3)`, `Shape::Rect(4, 5)`, `Shape::Empty` construct enum values.
Rules:

- Payloads are positional and the count/type must match; trailing commas in a
  payload list are rejected.
- Generic enums spell their arguments at construction: `Option[string]::Some("x")`,
  `Option[i64]::None`. The same argument list is one type everywhere.
- `Self::Variant(...)` is legal in an enum impl.
- Enum values own their payloads; assignment/passing/return move the whole
  enum. `match` binds payloads read-only; a payload is never moved out of the
  enum.

## 9. Vector literals

`vec[1, 2]` / `Vec[1, 2]` creates an owned growable vector.

- Element type is inferred from the first element. Mixed element types
  (`vec[1, 2.0]`) are rejected; `vec[]` defaults to `Vec[i64]` unless the
  expected type (annotation, parameter, return, struct field, enum payload)
  supplies one.
- Elements may be scalars, `bool`, `char`, function/raw-pointer values,
  `#[derive(Copy)]` structs/enums, owned structs, owned maps, `string`, or
  nested vectors (`vec[vec]`, `vec[vec[f64]]`). Owned enum elements are not
  supported.
- An owned element is moved into the vector; a string literal is an owned
  element; a string view is copied in. `v[i]` of an owned element is a
  read-only view, not a movable place. A chained index reads a nested
  element: `n[0][1]` on a `Vec[Vec[T]]` is the inner element (a copy for Copy
  `T`, a view for owned `T`), and a field read projects through every index
  step (`rows[0][0].x`).
- Literal length is at most 65536; an empty literal is `vec[]` (the `Vec[]`
  spelling is the canonical equivalent in edition 2026). [R:expressions.literals]

## 10. `if`, `while`, and `match` are statements

- `if cond { ... } else { ... }` evaluates `cond` (must be `bool`) and
  executes one branch. It produces **no value**; there is no `if` expression and
  no ternary operator in the language. `else if` is a chain of statements.
- `while cond { ... }` re-evaluates `cond` before every iteration.
- `match subject { Pattern => { ... } ... }` is a statement. The subject is an
  enum value expression (a bare enum variable, call result, or other enum
  expression); a non-variable subject is materialized into a hidden local that
  the enclosing block releases. Arms must be exhaustive; `break`/`continue`
  inside an arm apply to the enclosing loop.
- `unsafe { ... }` is a statement scope, not an expression; it produces no
  value. [R:expressions.statement-forms]

## 11. Borrow arguments

A call argument may borrow a place instead of moving or copying it:

- `f(&name)`, `f(&mut name)`, `f(&name.field)`, `f(&name[index])`, and
  `f(&name[start..end])` are the accepted spellings. The borrowed place must be
  a binding (or a field/element of one); a temporary or an arbitrary expression
  cannot be borrowed.
- The borrow lasts for the duration of the call and ends with the statement
  that made the call; the callee cannot store or return it. For `&mut`, the
  caller must own a `var` binding, no other borrow of the root may be live in
  the same statement, and the callee writes through the pointer.
- `&x` outside a call argument is not an expression; it must be the address-of
  cast `&x as *const T` / `&mut x as *mut T`. The operand is a bare local
  variable, never an owned value.
- Borrowing a moved or immutable place is rejected (E0102/E0103). A borrow
  cannot be stored in a `let` or returned (`-> &T` is rejected). [R:expressions.borrow-arguments]

## 12. Propagation (`?`)

- `let x = call()?;` and `call()?;` are the two statement forms. The operand
  must be a result-shaped enum: `{ Ok(T), Err(E) }` or
  `{ Some(T), None }` (the nine preset families and shape-compatible custom
  enums count).
- On success, the `let` form binds the single success payload; the bare form
  releases the payload and continues. On failure, every live owned local is
  released exactly once, then the result value is returned to the caller.
- The enclosing result must have the same `Ok` payload types. Its error type
  must match exactly, or `Result[T, string]` may convert to
  `Result[T, ErrorContext]` with code 0, the source message, and the current
  function name as `context`. Other error conversions need an explicit
  `match`. `?` is rejected in `main` (there is no caller to return to) and
  cannot be used inside a larger expression.
- A bare call statement without `?` is rejected unless the call is a statement
  builtin or returns unit.

## 13. Evaluation-order summary

| Construct | Order |
|---|---|
| `a + b`, `a && b`, `a == b` | `a`, then `b` (short-circuit `&&`/`||`) |
| `f(a, b)`, `g<T>(a, b)` | arguments `a`, then `b`; receiver first for `x.m(b)` |
| `v[i]` | `v` place, then `i` |
| `v[i] = rhs` | `v`, `i` (checked), then `rhs`, release old, store |
| `v[i] += rhs` | place `v`, `i`, read old, then `rhs`, then store |
| `s.f = rhs` | `s` place, then `rhs`, release old, store |
| `Name { a: x, b: y }` | declaration order: `a`'s initializer then `b`'s, regardless of source order |
| `vec[x, y]`, `[x, y]`, `E::V(x, y)` | left to right |
| `x?` | `x`, then either bind/discard or release live locals and return |
| `if c { a } else { b }` | `c`, then exactly one branch |
| `match s { ... }` | `s` (materialized if needed), then one arm |

## 14. Explicit non-features

The following are not implemented and must not be inferred from this chapter:
generic iterator objects (`dyn Iterator`), a nominal `String` type distinct from
`string`, operator overloading, user-defined `Deref`/`Index` traits,
`if`/`match` expressions, `?` in expression position, and implicit numeric
conversions. `std/core/iter.ae` has the `Iterator` trait
(`next(&mut self) -> Option[i64]`), a concrete `Range` implementation and
vector adapters; a concrete user struct implementing `Iterator` is a valid
`for` source, and `std/alloc/bytes.ae` defines `Bytes` as a nominal struct over
`Vec[u8]`. Those are standard-library and `for`-lowering values, not new
expression semantics.
