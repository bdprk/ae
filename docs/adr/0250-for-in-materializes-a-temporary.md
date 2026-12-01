# ADR-0250: A `for` loop materializes a temporary iterable

- Status: Implemented (Dual platform)
- Date: 2026-12-01
- Associated Milestone: M3.1.07 (iteration surface), S1.B #8 groundwork

## Context

`for x in <place>` iterated a bare variable, a vector field (`self.parts`) or a
slice parameter. Anything else — a call (`for k in keys(m)`), a vector literal
(`for x in vec[1, 2, 3]`) — was rejected with

```
for-in needs a bare vec, slice or array variable or an int range (start..end)
```

The restriction was a lowering limitation, not a semantic one: the loop needs a
stable base to read `len` from and to index into, and a call result has no
binding to name. Programs worked around it with `let ks = keys(m); for k in ks`,
which is noise and, for a temporary, an extra name that outlives its use.

## Options

| Option | Pros | Cons | Resource Cost |
|---|---|---|---|
| A. Keep the restriction; document the workaround | No compiler change | Every `keys(m)` loop pays a line; the diagnostic points at a rule the language does not have | none |
| B. Materialize the value into a hidden local, iterate that, release at loop exit | One implementation, no new syntax; the loop reuses the existing vector lowering unchanged | One extra slot per such loop; the release must not be skipped on error paths | compile +1 slot; runtime: same allocations as the hand-written `let` |
| C. Desugar at the parser level (`for x in f()` → `let tmp = f(); for x in tmp`) | Same surface as B | The parser has no scope or ownership model; a hidden statement would leak into AST dumps and move analysis | none |

## Decision

**Option B.** In `lower_scalar_for_in` (`crates/ae-compiler/src/frontend/lower_loop.rs`),
when the lowered iterable is neither `Expr::Variable` nor `Expr::Field` and its
type is `Type::Vector(_)`:

1. allocate a hidden slot (`next_var`), emit `Statement::Declare(slot, value)`
   *before* the loop;
2. rewrite the iterable to `Expr::Variable(slot, ty, line, column)` and reuse
   `lower_vector_loop` unchanged;
3. after the loop, emit `Statement::Frees([(slot, ty)])` so the temporary's
   elements are released exactly once, at loop exit.

The route gate (`route_body_stmt.rs`) admits `ExpressionKind::Vector(_)` in
addition to a call, so a literal routes to the same lowering. The release is
emitted only when lowering the loop succeeded, so a diagnostic never leaves a
half-declared temporary behind.

The loop variable still binds by value with the existing element rules
(`VectorRef`, `StructRef` views, `StrView`), so nothing about mutation or moves
inside the body changes.

## Evidence

- `tests/run/for_call_iterable.ae` (+ `.stdout`), registered in
  `tests/execution.rs`'s capability list, compared across mir/tree/default/
  release/interp.
- `cargo test --test execution` — 395 passed.

## Consequences

- `for k in keys(m)`, `for x in make_vec()`, `for i in vec[1, 2, 3]` now work;
  the hand-written `let` remains valid and is still the way to keep the value
  after the loop.
- Claims inventory: the "for-in needs a bare variable" limitation entry becomes
  "for-in iterates a place or a materialized temporary".
- Revisit criteria: when the iterator protocol (`Iterator::next`) lands, a
  `for` over an iterator will desugar through this same materialization point;
  the temporary rule then extends from vectors to iterator state.
