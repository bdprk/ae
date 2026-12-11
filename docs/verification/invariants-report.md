# AE Compiler & Runtime Implicit Invariants Report

Verified by [tests/invariant_verification.rs](../../tests/invariant_verification.rs) and [tests/bug_properties.rs](../../tests/bug_properties.rs).

| ID | Invariant | Scope | Verification Method | Status |
|---|---|---|---|---|
| INV-1a | Struct `align` is power-of-two, `size % align == 0`, fields aligned & non-overlapping, `repr(C)` offsets monotonic, packed size ≤ `repr(C)` size | `ae-layout` | 500 randomized struct layouts | Verified (0 counterexamples) |
| INV-1b | Enum `tag` precedes `payload_offset`, every variant fits in `layout.size`, `size % align == 0` | `ae-layout` (all 5 `TargetSpec`s) | 200 randomized enum layouts | Verified (0 counterexamples) |
| INV-2 | Every accepted example's lowered MIR passes `validate` & `check_body`, and `optimize_body` preserves `validate` | `ae-compiler` + `ae-mir` | Full `examples/*.ae` corpus | Verified (0 counterexamples) |
| INV-3 | `optimize_body` (constant folding, copy prop, goto compression, DCE) preserves exact `eval_body` semantics | `ae-mir` | 30 generated pure functions | Verified (0 counterexamples) |
| INV-4 | Direct recursive value types rejected with `E0303` without stack overflow; use-after-move (`E0102`) & immutable assign (`E0103`) rejected | `ae-compiler` | Property tests (`bug_properties.rs`) | Verified; **Note**: mutual forward-struct cycles (`A -> B -> A`) currently fail earlier with `unknown type` because struct declarations are single-pass |
| INV-5 | `TargetSpec` pointer/long ABI axioms & `align_to` idempotence/monotonicity/divisibility | `ae-layout` | Exhaustive bounded check | Verified (0 counterexamples) |
| INV-6 | Lexer never panics; every token span satisfies `offset <= end <= src.len()` on valid UTF-8 char boundaries | `ae-syntax` | 400 randomized UTF-8/CRLF inputs | Verified (0 counterexamples) |
