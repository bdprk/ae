# ADR-0252: A method without `->` returns unit; a struct field may hold a vector

- Status: Implemented (Dual platform)
- Date: 2026-12-01
- Associated Milestone: M3.1.05 groundwork (owned byte buffers), S1.B #3 (defaults)

## Context

Two unrelated-looking gaps shared one cause: the body route's idea of what a
value is.

1. **Implicit method returns.** An inherent impl method that wrote no return
   type was registered `-> i64`. Free functions default to unit, so the
   language had two answers to one question, and the i64 one made the most
   ordinary statement in an object-shaped program illegal:

   ```
   fn bump(&mut self) { self.n = self.n + 1; }   // registers as -> i64
   s.bump();   // "a statement that only calls a function must end with '?'"
   ```

   Writing `-> ()` fixed it, which is a workaround, not a rule.

2. **Container fields.** A struct field could be `vec[T]`, and the release
   routine already freed a `vec` field (`owned_field_struct`'s
   `release_member`), but a bound vector could not *move into* the field:

   ```
   struct Buf { data: vec[i64] }
   let d = vec[1, 2, 3];
   var b = Buf { data: d };   // body not on the resolved route
   ```

   A vector *literal* in the field position compiled; a binding did not,
   because the route's struct-literal arm admitted owned field values for
   `string`, structs and enums but not for vectors.

Both are gates in the same front end (`route_body_expr.rs` and the impl
signature pass), and both blocked the `Bytes` work (ADR-0249): a nominal byte
buffer is a struct with a `vec[u8]` field.

## Options

| Option | Pros | Cons | Resource Cost |
|---|---|---|---|
| A. Document `-> ()` and keep the i64 default | No change | The default is wrong, invisible, and makes a statement call unreachable without a marker | none |
| B. Default to unit, add the field move | One rule per question, matching free functions | Source-breaking for a method that relied on the implicit i64 | compile only |
| C. Accept both (infer the return from the body) | No break | Inference in return position is exactly what S1.B #3 has not decided; a body-driven return type would make signatures unstable | compile-time inference over every method body |

## Decision

**Option B.**

1. `parse_impl_def`'s signature pass defaults a missing `->` to `Type::Unit`
   for every method. `drop` keeps its own signature check, so nothing about
   destructors changes.
2. `route_body_expr.rs`'s struct-literal arm admits a field value that is an
   ident bound to an owned vector (`resolved.owned_vectors`). The lowering's
   existing move path (`check_variable_move` + `moved`) transfers the value and
   trims the source binding's release, so the field owns the elements exactly
   once; the exit `Frees` walks the struct through the generated
   `ae_tN_release`.

## Evidence

- `tests/run/method_unit_return.ae`: `bump`/`reset` mutate through `&mut self`
  and `show` reads through `&self`, all called as statements; a second struct
  pushes into a `vec[string]` field through a method. Output
  `8 9 0 2 two`.
- `tests/run/struct_vec_field.ae`: a bound `vec[string]` moves into a field, a
  `&self` method reads its length, a `&mut self` method pushes, the struct
  moves into a parameter and returns from a function, and a temporary struct
  literal is passed straight into a call. Output `3 3 4 dddd 2 1`.
- Both fixtures are registered in the capability list, so they are compared
  across mir/tree/default/release/interp.
- `cargo test --test execution` and `cargo test --test snapshots` green.

## Consequences

- Statement-position method calls work without `-> ()`. Programs that wrote
  `-> ()` explicitly are unchanged.
- A struct with a vector field is an ordinary container: construct, return,
  pass, mutate its field through `&mut self`, and release on every exit path.
  This is the shape `Bytes` needs (ADR-0249).
- Source break inventory: `docs/stabilization/breaking-changes.md` §2.7;
  `ae fix --migrate` will add the `-> i64` an arrow-less method used to get.
- Revisit criteria: when `Vec[T]` becomes a language primitive (P2.4), a field
  of that type must lower through the same move path; nothing in this decision
  assumes the lowercase spelling.
