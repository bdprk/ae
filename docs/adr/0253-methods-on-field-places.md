# ADR-0253: Methods on field places

- Status: Implemented (Resolved route)
- Date: 2026-12-14
- Associated Milestone: S1.B #8 (std surfaces), MCP stdio transport

## Context

A method call whose receiver was anything other than a bare variable was
outside the resolved route: `o.child.finish()` reported `this expression is not
supported by the resolved route yet`. The workaround in the standard library
was to spell the receiver's builtin directly — `proc_wait(client.child.handle)`
instead of `client.child.finish()` — which defeats the point of the wrapper
type and duplicates its semantics at every call site (including the `Drop`
path's handle-zeroing contract).

## Options

| Option | Pros | Cons | Resource Cost |
|---|---|---|---|
| A. Copy the field into a temporary, call, store back | No compiler change | `&mut self` writes go to a copy; a failed call leaves the field half-written; aliasing rules lost | none |
| B. Add a place-borrow argument variant to `Argument` | Explicit place semantics | Touches C emission, MIR lowering, pure lowering, interpreter and every walker | compiler-wide plumbing |
| C. Lower the field read and pass `Argument::Value(BorrowAs(place))` | Reuses the borrow expression the free-call `&field` path already emits; codegen is `&(expr)`, no new plumbing | Receiver bookkeeping must be derived from the chain's root binding | compile only; no runtime cost |

## Decision

**Option C.** `lower_scalar_method_call` gains one arm for a `Field` base:

1. The base lowers as an ordinary field read (`Expr::Field`), which already
   resolves the whole chain from its root slot and checks partial moves.
2. `resolve_inherent_method` answers on the field's type. A method whose first
   parameter is `StructMut`/`StructRef` is called with
   `Argument::Value(Expr::BorrowAs(place, wants_mut))`; `expr_type` gives that
   borrow the `StructMut`/`StructRef` type the callee expects, and codegen
   emits `&(place)`, so a `&mut self` body writes through to the owner's field.
3. The chain root (from `field_chain_root`) supplies the owning binding's slot,
   declared-mutability flag and type. The mutable path applies the same three
   rules as a bare-variable receiver: a read-only borrow (`&T`) cannot grant a
   `&mut` call (E0105), a `let` binding cannot be written, and an active
   non-view borrow is a conflict (E0106); it then records the mut-borrow in the
   graph. The shared path records a call borrow when none is active.
4. A method that takes its receiver by value stays a separate diagnostic: a
   field place has no owner to move from, so the caller binds the field into a
   local first.

The declared-argument tail (view conversion, type checks, move marking) was
extracted into `lower_method_arguments`, shared by the slot and place paths, so
the two receiver forms cannot drift.

## Evidence

- `tests/run/field_receiver_methods.ae` (+ `.stdout`): `o.child.peek()`
  (`&self`, one level) and `o.mid.inner.add(2)` (`&mut self`, two levels) print
  `40 3 3 42 42` — the writes are visible in the fields afterwards.
- `tests/ui/field_receiver_readonly.ae` / `field_receiver_immutable.ae`:
  the `&mut` call on a `&T` parameter and on a `let` binding are rejected with
  the same wording as the bare-variable path.
- `tests/run/mcp_client.ae` calls `mcp_close(&mut client)`, which now reaches
  `client.child.finish()` — the field-receiver form — and prints `pong 1 1 0`.
- `cargo test --test snapshots`, `--test pure_e2e_corpus_gate`, and the
  workspace suite run on the eva server.

## Consequences

- A method call on a field chain works on every route that lowers field reads
  (mir, tree/default, pure, interpreter), because it compiles to the existing
  borrow expression.
- By-value receivers on fields, generic-impl field receivers, and trait methods
  resolved through a field receiver are not part of this slice; they still
  report the route diagnostic. The root-based bookkeeping is reusable when they
  land.
- A field receiver that the field read itself cannot type (`o.enum_field.m()`
  before payload binding) keeps the field read's diagnostic.