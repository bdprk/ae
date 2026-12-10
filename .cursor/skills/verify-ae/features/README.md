# AE CLI verification map

This directory is the maintained source for verifying the user-facing
behavior of the AE compiler CLI. Read this index before driving the tool,
then use the matching feature file as the recipe.

## Baseline preconditions

- The repository root contains `Cargo.toml` and `.cursor/skills/verify-ae`.
- A fresh release binary was built from the current source: `cargo build --release -p ae`
  followed by `cp ../_cache/ae/target/release/ae.exe target/release/ae.exe`.
- Each run uses a disposable work directory `$TMP/ae-verify-<RUN_ID>` and a
  disposable cache `AE_CACHE=$WORK/cache`; never share them with another run.
- `py -3 .cursor/skills/verify-ae/scripts/verify_ae.py doctor --ae "$AE_BIN"`
  reports `"ok": true` before any drive.
- Never drive a binary that predates the source under test.

## Driving conventions

- Start every recipe from the baseline state unless its preconditions say otherwise.
- Treat every command as literal. Keep quoted source text and flags unchanged.
- Run all commands through `verify_ae.py exec --ae "$AE_BIN" --evidence "$EV/<feature>/<step>" -- ...`
  so stdout, stderr, and exit code are captured together.
- Compare text after normalizing CRLF to LF; the Windows console may print `\r\n`.
- Prefer `--json` forms for machine assertions (`check --json`, `--version --json`).
- Use a new output name for a second build; `ae build` refuses to overwrite an existing artifact.

## Proof and skip reporting

- Capture the action and its resulting state, not only a final status line.
- CLI proof includes the command, stdout, stderr, and exit code.
- Build proof also includes the artifact fingerprint and a run of the artifact.
- Format proof includes the file bytes after `fmt`.
- Report an unreachable step with the attempted command and the unmet precondition.
- Do not report a feature as verified through a different entry point than the one named.

## Feature entry contract

Each feature file starts with an H1 title and one paragraph describing the
user-visible behavior. It then uses exactly four H2 sections in this order.

1. `Sub-features` lists short IDs with one line for each behavior.
2. `How to get to it (user POV)` lists every user entry point.
3. `Driving it with verify_ae.py` starts with `Preconditions:` and uses labeled
   bullets that pair each user action with an exact command and observable result.
4. `Gotchas` lists traps that can waste or invalidate a verification run.

## Features

- [Project lifecycle](./project-lifecycle.md) covers `ae new`/`init`, run/test/fmt/vet from a package, and local path dependencies with a lockfile.
- [Run programs](./run-programs.md) covers `ae run` in development, release, and interpreter modes.
- [Check diagnostics](./check-diagnostics.md) covers text and JSON diagnostics for accepted and rejected programs.
- [Build artifacts](./build-artifacts.md) covers `ae build`, running the artifact, and content-addressed cache hits.
- [Format source](./format-source.md) covers `ae fmt` and `ae fmt --check`.
- [Run test suites](./test-suites.md) covers `ae test` suites, filters, and failing tests.
