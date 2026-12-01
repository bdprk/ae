# Conformance registry (M8.1.01)

Every frozen observable behavior of the language and toolchain maps to a
numbered conformance case in `tests/conformance.rs`. A behavior is *frozen*
once a release ships it: its observable outcome (exit code, stdout, stderr
text, JSON shape, trap position) may not change without a new edition
(M8.1.02) or a new case id.

The rule for changes:

1. Adding a frozen behavior adds a case and a row here.
2. Changing a frozen behavior's observable outcome is a breaking change: it
   needs an edition boundary and a migration path (M8.1.03/M8.1.04), plus a
   new case id for the new spelling. The old case keeps pinning the old
   behavior for packages on the old edition.
3. A case may never be edited to accept a different outcome; if the outcome
   was wrong, the fix is a new case and a note on the old one.

| Id | Frozen behavior | Case |
|---|---|---|
| C001 | A successful `run` prints the computed value and exits 0 with empty stderr | `c001_run_prints_and_exits_zero` |
| C002 | Signed integer overflow traps at its source position (`ae:<line>:<col>: integer overflow`), exit 1 | `c002_integer_overflow_traps` |
| C003 | Division by zero traps at its source position, exit 1 | `c003_division_by_zero_traps` |
| C004 | An out-of-bounds vector index traps at its source position, exit 1 | `c004_index_out_of_bounds_traps` |
| C005 | Slicing inside a UTF-8 character traps (`string index splits a UTF-8 character`) | `c005_utf8_split_traps` |
| C006 | A rejected program reports `ae: <path>:<line>:<column>: <message>` and exits 1 | `c006_rejected_program_diagnostic_shape` |
| C007 | `check --json` prints one JSON array; entries carry file, line, column, message, byte range and code | `c007_json_diagnostics_shape` |
| C008 | Command-line misuse exits 2, distinct from a rejected program (exit 1) | `c008_usage_errors_exit_two` |
| C009 | A non-exhaustive `match` is rejected naming the uncovered variant | `c009_match_exhaustiveness_diagnostic` |
| C010 | Owned values are released in reverse declaration order at scope exit | `c010_drop_order_is_reverse_declaration` |
| C011 | A shift count that is negative or at/past the width traps at its position | `c011_shift_count_out_of_range_traps` |
| C012 | `as` truncates two's complement; a constant out of range is a compile diagnostic | `c012_integer_cast_truncates` |
| C013 | Binary operands and call arguments evaluate left to right | `c013_evaluation_order_is_left_to_right` |
| C014 | `?` propagation releases live locals exactly once before publishing the error | `c014_question_propagation_drops_locals_once` |
| C015 | Edition 2026 rejects the lowercase `vec[T]`/`map[K, V]` spellings while a 0.x package keeps them; the diagnosis names `Vec[T]` and `ae fix --migrate` | `c015_edition_2026_requires_canonical_containers` |
| C016 | Moving two owned fields out of a local struct one at a time leaves disjoint Copy fields readable | `c016_partial_field_moves_keep_disjoint_fields` |
| C017 | `Bytes` is a nominal struct distinct from `Vec[u8]` and `String`; its checked conversion rejects invalid UTF-8 | `c017_bytes_is_nominal_and_utf8_checked` |

Not yet frozen (tracked by their own milestones): the diagnostic *codes*
(`E0xxx`) beyond the ones already asserted in `tests/ui`, the exact float
formatting text (pinned by the interpreter-parity suite), the cache file
format (`CACHE_VERSION` covers it), and the `ae.toml`/`ae.lock` formats
(pinned by the package tests).

## Appendix B: edition differences (S1.D.3)

| Surface | `edition = "0.1"` / `"0.2"` | `edition = "2026"` |
|---|---|---|
| Container type spelling | `vec[T]`/`map[K, V]` accepted; canonical `Vec[T]`/`Map[K, V]` also accepted | `Vec[T]`/`Map[K, V]` required |
| Container literal | `vec[...]` accepted | `Vec[...]` required |
| Legacy spelling diagnostics | one `ae: warning: <file>: lowercase container spellings are deprecated; use Vec[T]/Map[K, V] and edition 2026` per affected source file | a hard error naming `Vec[T]`/`Map[K, V]` and `ae fix --migrate` |
| Migration | `ae fix --migrate <project>` rewrites sources and pins the manifest to 2026; the second run prints `no changes` | already canonical |

Packages declare their edition in `ae.toml`; every source file is parsed under
the edition of the package root that contains it, so a 2026 application can
consume a 0.2 library that still uses the lowercase spelling.
