# Project lifecycle

`ae new`/`ae init` create a package (`ae.toml` + `src/main.ae` + a passing
`src/test.ae`), and the everyday commands run from the project root or any
nested directory. Local path dependencies join through `ae add` and resolve
through `ae update` into a verified `ae.lock`.

## Sub-features

- `project-new` scaffolds a buildable, testable package.
- `project-init` adds the manifest to an existing directory without touching its sources.
- `project-run` runs the package entry point from the root or a nested directory.
- `project-test` runs `src/test.ae`; a package without one reports `no test files` and exits 0.
- `project-fmt-vet` checks formatting and performs a full check pass.
- `project-dependency` adds a local path dependency and builds against it.
- `project-lock` writes `ae.lock` and builds offline from it.

## How to get to it (user POV)

- `ae new <dir>` creates a package; `ae init [dir]` scaffolds an existing directory.
- Inside a package: `ae run`, `ae build -o <exe>`, `ae fmt --check .`, `ae vet`, `ae test`.
- `ae add <path>` and `ae remove <name>` edit `[dependencies]`; `ae update` resolves the lock.

## Driving it with verify_ae.py

Preconditions:

- `Doctor` passed for the current binary.
- `$WORK` is empty and `$WORK/lib` contains a package whose `src/lib.ae`
  exports `pub fn add(a: i64, b: i64) -> i64`.

- **Create.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/project/new" -- new "$WORK/app"`.
  Exit code `0`; `$WORK/app/ae.toml`, `src/main.ae`, and `src/test.ae` exist.
- **Run.** From `$WORK/app`, run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/project/run" -- run`.
  Exit code `0`; stdout contains `Hello, ae!`.
- **Test.** Run
  `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/project/test" -- test`.
  Exit code `0`; stdout contains `PASS test_hello` and `ok: 1 passed`.
- **Format and vet.** Run `fmt --check .` (exit 0) and `vet` (exit 0, prints
  `vet: ok`).
- **Dependency.** From `$WORK/app`, run `add "$WORK/lib"`, put
  `use "@lib";` plus a call to `add(20, 22)` in `src/main.ae`, then `run`;
  stdout contains `42`.
- **Lock.** Run `update`; `ae.lock` exists with `ae-lock-v1` and SHA-256
  manifest/source lines. Run `build -o app.exe` and execute it: same output
  as `run`. `check --offline` exits 0.
- **Remove tests.** Delete `src/test.ae`; `ae test` exits 0 and prints
  `no test files`.

## Gotchas

- `ae build` refuses to overwrite an existing `-o` path; use a new name.
- `ae test` runs `src/test.ae`, not `src/main.ae`; tests are `fn test_<name>() -> i64`.
- A `[dev-dependencies]` package is importable only from `src/test.ae`;
  `ae run`/`ae build` reject the import.
- `ae.lock` embeds SHA-256 digests; editing a dependency source invalidates
  the lock and the next build fails closed until `ae update` is rerun.
- Package names must be valid identifiers/directory names.
