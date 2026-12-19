# Basic development level (BDL)

This page defines the bar AE must clear before it can be used for everyday
development, short of the full 1.0 release. It is a capability contract:
every requirement names a command that must pass on the checkout under test.

## What "basic development" means

A developer can create a project, write multi-file programs with the core
language and standard library, run and test them with clear diagnostics,
depend on a local package, and ship a native executable — without hitting
internal errors, missing tools, or performance regressions.

## Requirements

### BD1 — Project lifecycle

- `cargo build --release -p ae` succeeds and `ae --version` answers.
- `ae new hello` creates `ae.toml`, `src/main.ae`, and a passing `src/test.ae`;
  `ae init <dir>` adds the manifest and suite to an existing directory without
  touching an existing `src/main.ae`.
- `ae run`, `ae build -o`, `ae fmt --check .`, `ae vet`, and `ae test` work
  from the project root and from a nested directory; `ae test <name>` filters
  by test name.
- `ae add ../lib`, `use "@lib"`, `ae update` (writes `ae.lock`), and
  `ae build --offline` work for a local path dependency.

### BD2 — Core language

- Scalars (`i64`, `f64`, `bool`, `char`, unit), strings, `Vec[T]`,
  `Map[K,V]`, fixed arrays, structs, enums, exhaustive `match`.
- Generics and constraints, traits/`impl`, inherent methods, closures and
  function types, `Option`/`Result` with `?`.
- Ownership: moves, partial moves, `&T`/`&mut T`, user `Drop`, deterministic
  destruction. Common misuse produces a positioned diagnostic, never an
  internal error.
- Verification: `cargo test --test execution` (all accepted/rejected cases)
  and `cargo test --test pure_examples_gate -- --ignored` (examples agree on
  both C backends).

### BD3 — Standard library

- Files/paths: `read_file`/`write_file`, `try_*` file operations, `path_*`,
  `try_list_dir`, `run_command`.
- Text: `split`/`join`/`lines`/`slice`/`find`/`trim`/`replace`/`repeat`/
  `contains`/`starts_with`/`ends_with`, UTF-8 helpers.
- Console: `print` plus the raw byte sinks `write_stdout`/`write_stderr`
  (no trailing newline, byte-count result); `read_stdin`/`read_stdin_line` cover
  whole-input and prompt-loop input.
- Data: `Vec[T]`, `Map[K,V]`, JSON path queries, parsing/formatting.
- Hosted services: TCP (listen/connect/accept/read/write/timeouts), UDP,
  HTTP helpers in `std/net`.
- Concurrency: `spawn`/`wait`, channels, `select`, atomics, mutex, shared,
  task scope/pool.
- Standard-library imports resolve from any project: `use "std/..."`
  falls back to `AE_STD` (the directory containing `core/`) or the
  compiler's bundled/repository layout, with file-relative imports first.
- Verification: the run corpus in `tests/run` plus the examples gate.

### BD4 — Tooling and diagnostics

- `ae check` text mode: one positioned diagnostic; `ae check --json`: array
  with `file`, `line`, `column`, `message`, `code`, byte offsets.
- `ae fmt` is idempotent (`fmt --check` passes after one `fmt`).
- `ae test` runs `fn test_<name>() -> i64` suites, supports filters, and
  returns a failing test's code.
- LSP: `cargo test --test lsp_server` passes.
- No `internal:` diagnostics on the common misuse corpus (moved values,
  wrong builtin arity, missing files, bad indices).

### BD5 — Real programs

- `examples/grep_cli.ae` runs as a CLI over a real file and reports matches.
- `examples/http_roundtrip.ae` completes a loopback HTTP/1.1 request.
- All examples compile and agree on output across both C backends
  (`cargo test --test pure_examples_gate -- --ignored`).

### BD6 — Quality gates

- `cargo test --test execution` green.
- `cargo test --test snapshots` green (run, UI, UI-JSON, resolve).
- `cargo test --test pure_e2e_corpus_gate` green (byte parity).
- `python scripts/interp_parity.py` reports `diverged=0`.
- `cargo clippy --workspace --all-targets --locked -- -D warnings` is clean.

### BD7 — Performance is not regressed

- The release benchmark report in `bench/reports/` still shows AE ahead of
  Go and Rust on every workload (`py -3 bench/run.py --release --workload all`).
- Correctness work must not change generated code for benchmark programs;
  performance changes need a fresh interleaved run recorded in the report.

## One-command gate

`python3 scripts/basic_dev_gate.py --ae <path-to-ae>` runs the whole quickstart
on a disposable workspace: version, `ae new`, run, test, build + artifact
execution, `fmt --check`, `vet`, a `std/` import from an external project, and
a local path dependency with lockfile + offline check. It prints one PASS line
per step and `basic-dev: ok`, or exits non-zero with the failing command.

## Current status (2026-12-10)

All seven requirements are green on Windows x86-64, on Linux x86-64
(WSL Ubuntu 24.04, gcc 13.3, rustc 1.100.1) and on the InstaBox `eva`
test server (Debian 12, gcc 14.2, rustc 1.99.0; 4 vCPU / 8 GiB) with the
checkout at `agent/f5d-posix-uthreads`: the release compiler builds from
source on all three and the quickstart (`ae new`, `run`, `test`, `build`,
`fmt --check`, `vet`) passes. On `eva` the full workspace suite
(`cargo test --workspace --locked`) passed together with execution 421,
snapshots 6/6, corpus byte parity, interp parity 369/57/0, the
52-example two-backend gate, and the generated-C ASan/UBSan + leak sweeps. Verified along the way: the project
quickstart, local path dependencies with a verified lockfile, multi-file
modules, dev-only test dependencies, grep CLI and HTTP roundtrip, plus the
test suites listed above. Known gaps beyond BDL (not blockers for basic
use): true generic container internals, registry-capable package solving,
production epoll/IOCP networking, native backends, self-hosting, and the
full 1.0 compatibility freeze — tracked in the master checklist.
