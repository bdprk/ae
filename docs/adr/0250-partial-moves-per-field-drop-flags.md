# ADR-0250: Partial moves and per-field drop flags

- Status: Implemented (Dual platform); field, vector-element, return-position, nested-path and reassignment rungs implemented
- Date: 2026-12-01 (extended 2026-12-02, 2026-12-18)
- Associated Milestone: S1 (language stabilization), B4 / P3.3 (M2.2.04–05)

## Context

The resource model currently forbids moving an owned field out of a struct:
the whole struct owns its fields, so a field move would leave two owners for
the same buffer. The restriction is safe but rejects a common shape (take a
`string` field, leave the rest usable). Per-field drop flags are the runtime
counterpart: if a field moved, scope exit must release only the remaining
fields.

The compiler's move state is variable-granular (`moved: HashSet<var_id>`),
the drop manifests are whole-variable, and the legacy, pure-MIR and
interpreter paths each lower struct release independently. A partial-move
implementation must change all four together or the backends diverge.

## Options

| Option | Pros | Cons | Resource Cost (Compile/Runtime/Memory/Disk) |
|---|---|---|---|
| Keep the restriction frozen | Smallest model; no backend work | Rejects safe programs; 1.0 cannot promise the resource model users expect | None |
| Field-granular moves with compile-time drop manifests | No hidden runtime state; matches the existing drop-elaboration architecture | Touches parser, both codegen paths, interpreter, and every field-move rejection site | Compile: moderate; Runtime: unchanged |
| Runtime drop flags in every struct | Simple proof | Hidden state in generated C, slower; contradicts the no-runtime-sentinel direction | Runtime: flag store/branch per struct |

## Decision

Implement field-granular partial moves with compile-time per-field drop
manifests. The model is:

1. A move place is `(variable, field path)`. Moving `s.field` records that
   path in the moved set; it does not mark the whole variable moved.
2. Reading/writing the moved field, using the whole variable, or passing the
   whole variable by value is rejected while any field is moved. Reading and
   writing a disjoint initialized field is allowed.
3. Scope exit releases the fields that remain initialized, in declaration
   order (the existing field drop order); a moved field is never released by
   its old slot. Whole-value release stays the fast path when no field moved.
4. The move place is a field path, not a single name: `let s = p.field;`,
   `let s = a.b.field;` and the return-position forms `return p.field;` /
   `return a.b.field;` are all legal for owned leaves. Every intermediate
   step must be an owned inline struct with no Drop impl; a borrowed receiver
   (`&Struct`/`&mut Struct`) stays rejected because a borrow cannot transfer
   ownership. Vector-element partial moves follow the same place rule.
5. A return-position move transfers the leaf to the caller. The lowering
   materializes the leaf first, forfeits the source place, then runs the
   return's releases; the source's release skips the forfeited leaf and frees
   the remaining fields exactly once.
6. The interpreter must implement the same observable drop sequence; a
   backend that cannot prove the manifest rejects the construct rather than
   emitting a guess.
7. Reassignment moves follow the same place rule: `dest = source.path` and
   `dest.path = source.path` snapshot the leaf, release the old destination
   (or destination field), install the moved bytes, then forfeit only the
   source leaf. The destination and source places must not overlap; the
   source's remaining fields stay readable and its scope release skips the
   forfeited leaf.

## Evidence plan

- New fixtures: `partial_field_move.ae`, `partial_multi_owned.ae`,
  `partial_sequential_fields.ae`, `partial_return_field.ae`,
  `partial_nested_field.ae` and `partial_vector_element.ae` move one owned
  leaf, read disjoint fields, and prove the moved leaf's destructor does not
  run twice while the remaining fields release once (`emit-tree`/`emit-mir`
  plus execution on legacy, `--pure`, `--interp`).
- Negative fixtures: use after field move, moving from `&Struct`
  (`field_move_from_borrow.ae`), moving a field twice, moving a field while a
  view of it is live, and moving a field out of a Drop impl
  (`field_move_drop_struct.ae`).
- `struct_field_assign_move.ae` covers `inner = outer.inner` and
  `outer.other = source.field`; `field_assign_move_whole_use.ae` rejects
  using the source struct as a whole after the move.
- Leak/allocation counts via `scripts/verify_generated_c.py --leak` stay at
  the baseline.

## Consequences

- `docs/resource-model.md` §3/§8 change from "no partial moves" to the
  place-based rule; the M2.2.04/05 `[1.0-gap]` markers clear when the rung
  lands.
- Lifting the restriction only accepts more programs; no migration is needed.
- Rollback: keep the old whole-variable rejection behind the same diagnostic
  if a backend cannot honor the manifest; do not ship a backend-specific
  ownership rule.
