# ADR-0250: Partial moves and per-field drop flags

- Status: Implemented (Dual platform); narrow rung implemented
- Date: 2026-12-01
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
4. The first rung covers owned fields of local structs (including nested
   paths). Vector-element partial moves and moving fields out of borrowed or
   `&mut` receivers stay rejected (a borrow cannot transfer ownership).
5. The interpreter must implement the same observable drop sequence; a
   backend that cannot prove the manifest rejects the construct rather than
   emitting a guess.

## Evidence plan

- New fixture: move one owned field, read a disjoint field, prove the moved
  field's destructor does not run twice and the remaining fields release once
  (`emit-tree`/`emit-mir` plus execution on legacy, `--pure`, `--interp`).
- Negative fixtures: use after field move, moving from `&Struct`, moving a
  field twice, and moving a field while a view of it is live.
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
