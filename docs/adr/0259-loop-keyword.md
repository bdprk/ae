# ADR-0259: `loop` as the unconditional form of `while`

- Status: Implemented
- Date: 2026-12-14
- Associated Milestone: S1.B #8 (language surface)

## Context

The grammar had `while`, `for` and `break`, but an endless loop had to be
written as `while true { .. }`. The grammar spec listed `do`/`loop` as
not-supported, and every standard-library search loop paid the extra condition.
`loop` is also the spelling a reader expects for "exit only through break".

## Decision

`loop` is a keyword (`Kind::Loop`) whose statement parses as a block and
**desugars in the statement parser** to `while true { .. }`:

- The loop body is parsed exactly like a `while` body.
- The condition is a synthetic `true` atom whose span sits on the `loop` token;
  every later stage — route scan, lowering, MIR, codegen, interpreter —
  sees the one loop shape it already handles.
- `break`/`continue` and the loop-nesting guards therefore work without a
  second path.

The self-hosted lexer's keyword table gains the same mapping so the lexer
parity sweep stays exact, and the grammar spec documents `LoopStmt`.

## Evidence

- `tests/run/loop_keyword.ae` (+ `.stdout`): a counted `loop` with the break
  in the middle and a `continue`-driven second loop print `3` and `2`.
- `cargo test` snapshots/pure/workspace on the eva server (the test runs in the
  run-snapshot suite).

## Consequences

- `loop` is no longer usable as an identifier; no standard-library or test file
  used it.
- A value-producing `loop` (break with a result) is not part of this change;
  `while` conditions stay boolean and statements stay statements.
- Revisit criteria: a loop expression would need the desugar to keep the
  break-value type instead of discarding it.