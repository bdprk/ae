# Run test suites

`ae test` runs every `fn test_<name>() -> i64` in a source file in
declaration order. Returning `0` passes; any other return is a failure whose
value becomes the process exit code. A filter argument runs matching tests
only.

## Sub-features

- `test-pass` runs a passing suite and reports `ok: N passed`.
- `test-filter` runs only tests whose names contain the filter.
- `test-fail` reports `FAIL <name>` and exits with the test's code.
- `test-assert` keeps assert failures bound to their source location.

## How to get to it (user POV)

- Run `ae test <source.ae>` in a terminal.
- Add a filter: `ae test <source.ae> <filter>`.

## Driving it with verify_ae.py

Preconditions:

- `Doctor` passed for the current binary.
- The repository ships `tests_demo/strings_test.ae` with three passing tests.
- `$WORK/fail.ae` contains `fn test_ok() -> i64 { return 0; }` and
  `fn test_bad() -> i64 { return 3; }`.

- **Passing suite.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/test/pass" -- test "$REPO/tests_demo/strings_test.ae"`.
  Exit code `0`; stdout contains `RUN test_concat`, `PASS test_concat`, and
  `ok: 3 passed`.
- **Filter.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/test/filter" -- test "$REPO/tests_demo/strings_test.ae" test_concat`.
  Exit code `0`; stdout contains `ok: 1 passed` and does not contain
  `test_utf8_len`.
- **Failing test.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/test/fail" -- test "$WORK/fail.ae"`.
  Exit code `3`; stdout contains `PASS test_ok` and `FAIL test_bad`.
- **Assert location.** A test that calls `assert(false)` exits `1` and stderr
  carries the assertion's `file:line:column` position.

## Gotchas

- Test files do not need `main`; a file with `main` still runs its tests, but
  `ae test` is not `ae run`.
- The filter matches by substring of the test name.
- A test's non-zero return value becomes the process exit code; do not assume `1`.
- `ae test --interp` runs the suite through the interpreter and covers a subset
  of builtins; use the default compiled path for full coverage.
