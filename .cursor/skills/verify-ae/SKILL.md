---
name: verify-ae
description: Launch and drive the AE compiler CLI (the `ae` binary built from this checkout) to prove user-facing behavior before claiming a change works. Use when validating changes to the AE language, compiler pipeline, runtime, stdlib, or CLI, or when reproducing a user report against the real binary.
---

# Verify AE (compiler CLI)

AE is a native compiled language. Its primary user surface is the `ae`
command-line tool: it type-checks programs, compiles them to a native
executable through C, runs them directly (compiled or interpreted), formats
sources, and runs inline test suites. A WASM target and an LSP server exist
but are secondary surfaces; this skill verifies the CLI.

## Launch

Work from the repository root (the directory containing `Cargo.toml` and this
`.cursor` directory).

```sh
cargo build --release -p ae
cp ../_cache/ae/target/release/ae.exe target/release/ae.exe
```

- The repo's `.cargo/config.toml` redirects the target directory to
  `../_cache/ae/target`, so the fresh binary is
  `../_cache/ae/target/release/ae.exe`; copying it to `target/release/ae.exe`
  keeps the repo-local path every command below uses.
- Ready means `./target/release/ae.exe --version` prints
  `ae 1.0.2 (windows, x86-64)` and exits 0.
- Linux (WSL Ubuntu 24.04 or native): the same build writes
  `../_cache/ae/target/release/ae` (no `.exe`); `--version` prints
  `ae 1.0.2 (unix, x86-64)`. Point `AE_BIN` at that binary and run the same
  drive commands.
- Preferred shared test host: the InstaBox `eva` box (Debian 12, 4 vCPU /
  8 GiB). `instabox resume eva`; sync the tree with
  `tar | instabox exec eva --stdin -- 'tar -xzf - -C /data/workspace/ae-server'`
  and build/run there per `D:\用户\trevv\桌面\矩阵\2-InstaBox\AGENTS.md`.
  Local Windows runs are fallback only and must be labelled as such.

There is no server to keep alive: each drive command starts, runs, and exits.
A short-lived CLI still needs a one-time build; the drive steps below assume
that build happened in this session.

## Doctor

```sh
py -3 .cursor/skills/verify-ae/scripts/verify_ae.py doctor --ae ./target/release/ae.exe
```

Read-only. Expect JSON with `"ok": true`, `"name": "ae"`, and the expected
version. Run it first whenever a result looks stale, a binary might predate
the current source, or a previous command behaved impossibly. A missing
binary or wrong version means rebuild (`Launch`) before driving.

## Drive

Set up one isolated run per verification session (Git Bash):

```sh
RUN_ID="$(date +%s)"
AE_BIN="$PWD/target/release/ae.exe"
WORK="$TMP/ae-verify-$RUN_ID"
EV="$PWD/.cursor/skills/verify-ae/evidence/$RUN_ID"
mkdir -p "$WORK"
```

Run every user command through the helper so the evidence is captured
verbatim:

```sh
py -3 .cursor/skills/verify-ae/scripts/verify_ae.py exec \
  --ae "$AE_BIN" --evidence "$EV/run-hello" -- \
  run "$WORK/hello.ae"
```

Each `exec` writes `command.txt`, `stdout.txt`, `stderr.txt`, and `exit.txt`
into the named evidence directory and echoes them. The exact paths and
assertions per feature live in [features/README.md](features/README.md) and
its feature files.

## Evidence

- Proof is a captured command plus its stdout, stderr, and exit code. For
  builds, also fingerprint the artifact with
  `py -3 .cursor/skills/verify-ae/scripts/verify_ae.py artifact --evidence "$EV/build" --file "$WORK/hello.exe"`.
- Verify side effects, not just status lines: run the built artifact and
  compare its output, read the formatted file bytes, inspect the cache-hit
  log lines, confirm the JSON diagnostic fields.
- Every artifact records the feature id and step name in its evidence path.
- Evidence lives under `.cursor/skills/verify-ae/evidence/` and must survive
  cleanup. Never point cleanup at that directory.

## Cleanup

```sh
rm -rf "$WORK"
```

Removes only the run's own work directory. No processes or ports were
created (the CLI exits after each command); never kill by process name.
Evidence stays in place.

## Helpers

`scripts/verify_ae.py` (run with `py -3`):

- `doctor --ae <path> [--expect-version V]` — read-only binary check.
- `exec --ae <path> --evidence <dir> -- <ae args...>` — run and capture
  command/stdout/stderr/exit.
- `artifact --evidence <dir> --file <path>` — write sha256 and byte size.
