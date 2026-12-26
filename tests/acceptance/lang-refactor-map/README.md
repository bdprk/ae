# lang-refactor generic-Map acceptance cases (Phase 0 preservation)

Provenance: extracted from the retired `lang-refactor` worktree
(branch `archive/lang-refactor-phase0` @ 060b5119, base `agent/lang-refactor`
@ e5ed9cb6). These cases were the uncommitted Phase-2 acceptance work for
generic Map values recorded in `AE-重构方案.md` §8 task 1 ("先抽取仅其
tests/run/map_*.ae 和 tests/ui/map_*.ae 测试用例作为 Phase 2 验收案例").

Status: NOT wired into the live test suite (the execution harness globs only
`tests/run` and `examples`). They are the acceptance target for the Phase-2
generic-Map rebuild on the v2 architecture — they are expected to FAIL until
that work lands, which is why they live here instead of `tests/run/`.

Contents:
- `run/` — 27 positive cases (`map_*.ae` + expected `*.stdout`): Map with
  value types (i64, f64, str, Vec, Map, struct, enum/tagged, nested combos),
  builtin borrow/param passing, field borrows, slot passing, iteration.
- `ui/` — 3 negative cases (`map_*.ae` + expected `*.stderr`): diagnostic
  shapes for invalid Map key/value usage.

v2 already carries six of these names in `tests/run/` (older, pre-generic
variants): map_borrow_param, map_builtin_borrow, map_field_borrow,
map_slot_pass, map_utils, map_values. When Phase-2 lands, promote the
generic variants here into `tests/run/` (replacing the old six) and delete
this directory.