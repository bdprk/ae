# ADR-0252: Trait methods borrow their receiver

- Status: Implemented (Dual platform)
- Date: 2026-12-01
- Associated Milestone: M3.1.07 (iteration surface), S1.B #8 groundwork

## Context

A trait method could not name its receiver. The spelling `fn area(shape: T)`
worked — the trait body's first parameter was an ordinary typed parameter, and
callers passed the value positionally (`area(square)`) — but the three forms
every implementation language uses were rejected:

```
trait Stepper { fn next(&mut self) -> Option[i64]; }   // expected identifier
impl Stepper for Ticker { fn next(&mut self) -> … }    // expected identifier
```

and inside a bounded generic body a method call such as `source.next()` reported
`type '<T>' has no methods; declare one in 'impl <T> { ... }'`, because no
signature existed for it to resolve to. The consequence reached the *standard
library*: `std/core/iter.ae` documented that it offered no lazy `Iterator`
trait, "because a trait method cannot borrow its subject", and `for` could not
desugar to `next`.

## Options

| Option | Pros | Cons | Resource Cost |
|---|---|---|---|
| A. Keep positional receiver parameters (`trait Area { fn area(s: T) -> i64 }`) | No compiler change | Every call site spells the receiver as an argument; the impl body cannot reach the fields through `self`; no iterator protocol can exist | none |
| B. Desugar `&self` to a synthetic first parameter at the parser | One AST shape | The parser has no type table, so it cannot decide `Struct` vs `StructRef`; borrow checking would see a by-value parameter | none |
| C. Parse the receiver spelling, store it on `TraitMethod`, and resolve the two dispatch paths the impl already supports | Reuses `StructRef`/`StructMut` params, so borrows and mutation are checked by the existing machinery | Two new dispatch lookups (generic body, concrete receiver) | compile only; no runtime cost |

## Decision

**Option C**, in four parts.

1. **Parsing.** `ae-syntax`'s `trait_body()` and `Declaration::receiver()` parse
   `self`, `&self`, `&mut self` as the first parameter of a trait method,
   recording mutability in `TypedName` and leaving the type range empty (the
   impl target supplies the type). The compiler's `parse_trait_def` does the
   same at token level and stores `ReceiverKind { ByValue, Shared, Mutable }`
   on `TraitMethod`. Any other borrowed spelling keeps the pinned hint
   `a trait method receiver is written 'self', '&self' or '&mut self'`.
2. **Impl signatures.** `collect_trait_impl` accepts the same three spellings
   on `fn …(…)` inside `impl Trait for Type`, mapping them to `Struct(sid)`,
   `StructRef(sid)` and `StructMut(sid)`. The declared trait method's
   `expected_params[0]` is rewritten through `receiver` before the arity and
   type comparison, so `&mut self` in the trait and in the impl check equal and
   `&self` against `&mut self` is a mismatch.
3. **Impl bodies.** `parse_impl_bodies` records the impl target (`impl_target`)
   and reads the receiver kind back out of the registered mangled signature
   (`Trait#method#Type`), whose first parameter is already
   `Struct`/`StructRef`/`StructMut`. This is what lets the body parser accept
   `self` where it previously reported `'self' is only available as the first
   parameter of an inherent impl method`.
4. **Dispatch.** `try_resolve_trait_call` resolves a method call inside a
   bounded generic body against the constraint (`source.next()` where
   `source: &mut T`, `T: Stepper`), and `concrete_trait_method` resolves the
   same call on a concrete receiver (`t.peek()` in `main`). Both look the
   mangled signature up by `ty.name(ctx)` — the spelling the impl registration
   and the coherence table use — so a struct whose display name is interned
   later still matches. `lower_expr`'s method-call fallback asks the trait
   tables before reporting `has no methods`.

Both dispatch paths hand the call to `lower_method_call` with the impl's
`Signature`, so the receiver borrow, the argument borrows, the `&mut` alias
rules and the move analysis are the ones inherent methods already use: `&mut
self` writes through to the caller's struct, `&self` is a read, and by-value
`self` copies or moves by the usual rules.

## Evidence

- `tests/run/trait_receiver.ae` (+ `.stdout`): a `Stepper` trait with
  `next(&mut self) -> Option[i64]` and `peek(&self) -> i64`, a `Ticker` impl,
  a bounded generic `drain[T: Stepper](source: &mut T)` and three calls —
  `t.peek()` (concrete, shared), `drain(&mut t)` (generic, mutable) and
  `t.peek()` again. Output `3 18 7` shows the mutation persisted and the second
  read sees it. Registered in the capability list, so it is compared across
  mir/tree/default/release/interp.
- `cargo test --test execution` — 396 passed.
- Trait fixtures that use the positional spelling (`tests/hir/traits.ae`,
  `trait_dispatch`, the JSON/HTTP examples) keep compiling unchanged.

## Consequences

- `std/core/iter.ae` can now declare the lazy `Iterator` trait with
  `next(&mut self) -> Option[T]`, and `for x in it` can desugar to it
  (M3.1.07 follow-up).
- `&self` is a shared borrow on every route: a `&mut` call while a `&self` call
  is live is rejected by the same alias rules as inherent methods.
- A trait method may not declare `self: Type` or a borrowed receiver with a
  type spelling; the parser's hint says so.
- Revisit criteria: when trait objects or `dyn` land, the receiver's dispatch
  table replaces the two compile-time lookups; nothing in the signature shape
  changes.
