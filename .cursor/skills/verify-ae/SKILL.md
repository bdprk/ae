---
name: verify-ae
description: Prove AE CLI behavior by running the executable feature suite. Use when validating changes to the AE language, compiler pipeline, runtime, stdlib, or CLI, or when reproducing a user report against the real binary.
---

# Verify AE (compiler CLI)

The feature recipes are code, not prose: `scripts/verify_cli_features.py`.
It drives the real `ae` binary through project lifecycle, run modes,
diagnostics, build/cache, fmt, and test suites, asserting exit codes and
stdout/stderr at every step.

```sh
cargo build --release -p ae
python scripts/verify_cli_features.py --ae ../_cache/ae/target/release/ae.exe
```

- `--list` names the feature groups; `--only build-artifacts` runs one.
- The first mismatch prints `FAIL <feature>.<step>` and exits 1.
- `--evidence DIR` writes `command.txt`, `stdout.txt`, `stderr.txt`, `exit.txt`
  per step; `--keep` preserves the disposable workspace; `--work DIR` reuses one.
- The suite prints the binary path first; rebuild when it predates the source.

To cover a new behavior, add a step to the script and a case to CI, not a new
Markdown page.