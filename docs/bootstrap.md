# Self-Hosted Compiler Bootstrap (P7.3)

This document specifies the reproducible 3-stage bootstrap protocol for the
self-hosted AE compiler stages under `selfhost/` and how to run it locally or in
CI.

## Overview

The self-hosted compiler pipeline currently consists of six standalone stages
written in AE:

- `selfhost/lexer.ae` — lexical scanner
- `selfhost/parser.ae` — recursive-descent parser
- `selfhost/resolver.ae` — top-level item and local name resolution
- `selfhost/typechecker.ae` — type inference and checking
- `selfhost/mir.ae` — MIR lowering and move/borrow checking
- `selfhost/codegen.ae` — C11 code generator

`scripts/bootstrap.py` orchestrates a clean 3-stage verification pass using
only the Python 3 standard library, the pinned Rust seed `ae` binary, and a
C11 compiler (`AE_CC`, defaulting to `gcc -std=c11`).

## 3-Stage Bootstrap Protocol

1. **Stage 1 — Seed Compile**
   - Locates the pinned Rust seed `ae` binary (`AE_SEED_BIN`, `target/debug/ae`,
     or Cargo's `target_directory`) and records `git rev-parse HEAD` plus the
     seed binary's SHA-256 digest.
   - Compiles all six `selfhost/*.ae` stages into a clean temporary `stage1`
     directory and records the SHA-256 digest of every Stage 1 executable.

2. **Stage 2 — Stage Verification**
   - Executes the five differential parity gates against the Rust reference
     compiler:
     - `scripts/parser_parity.py`
     - `scripts/resolver_parity.py`
     - `scripts/typechecker_parity.py`
     - `scripts/mir_parity.py`
     - `scripts/codegen_parity.py`
   - Requires exit code `0` and `0 diverged` across all five gates.

3. **Stage 3 — Deterministic Artifact Check**
   - Compiles the curated AE corpus (`codegen_parity.CURATED_PROGRAMS`) twice
     through the Stage 1 `codegen` executable in two clean, isolated temporary
     directories (`stage3_run1` and `stage3_run2`).
   - Asserts **bit-for-bit identical SHA-256 digests** for the emitted C11
     outputs across both runs, compiles each C11 file with `AE_CC`, and
     asserts identical native execution `stdout` and exit codes.

## One-Command Rebuild and Verification

Ensure the Rust seed compiler is built, then run `scripts/bootstrap.py`:

```sh
cargo build --bin ae
python scripts/bootstrap.py
```

Optional flags and environment variables:

- `--json <path>` — write a structured JSON report containing the seed commit,
  Stage 1 executable SHA-256 digests, Stage 2 parity counts, and Stage 3
  per-case C11 SHA-256 digests.
- `--backend legacy|pure` — select the compiler backend used to build Stage 1
  binaries and run Stage 2 parity (default: `legacy`).
- `AE_SEED_BIN` — override the path to the Rust seed `ae` binary.
- `AE_CC` — override the C11 compiler command (default: `gcc -std=c11`).

On success, `scripts/bootstrap.py` exits `0` and prints:

```text
bootstrap: PASS (seed=<sha>, stage1=6/6 built, parity=5/5 green, stage3=bit-for-bit identical)
```

## Using the AE-Written Checkers

The parser, resolver, typechecker and MIR stages are ordinary AE programs. The
`scripts/selfhost_check.py` driver builds them once and runs them in order:

```sh
python scripts/selfhost_check.py path/to/program.ae
```

To build and invoke each stage directly with the seed compiler:

```sh
cargo build --bin ae
./target/debug/ae build selfhost/parser.ae      -o parser
./target/debug/ae build selfhost/resolver.ae    -o resolver
./target/debug/ae build selfhost/typechecker.ae -o typechecker
./target/debug/ae build selfhost/mir.ae         -o mir

./parser     path/to/program.ae
./resolver   path/to/program.ae
./typechecker path/to/program.ae
./mir        path/to/program.ae
```

Each program exits `0` when it accepts the source. The parser prints its syntax
tree or a positioned syntax error; the resolver prints its item and local
tables; the typechecker prints function signatures and type diagnostics; the
MIR stage prints `mir check <file>: ok` or the lowering dump with `--dump`.

## Current Self-Host Coverage (2026-12-17)

Measured by the gates above on the `tests/run` corpus:

- lexer and parser: 1302/1302 files agree on both backends;
- resolver: 493/493 accepted programs resolve with no false diagnostic, plus
  9/9 curated `tests/resolve` fixtures and 232/232 examples;
- typechecker: 493/493 accepted programs keep their accept verdict, plus the
  curated positive and negative fixtures and 232/232 examples;
- MIR + borrow checker: 491/493 accepted programs pass the stage (99.6%), and
  the curated move/borrow fixtures keep their accept/reject verdicts; all 232
  examples pass;
- the flagship `examples/pi_coding_agent.ae` passes the resolver, typechecker
  and MIR stages with no diagnostics;
- the combined parser + resolver + typechecker + MIR pipeline accepts the
  725-program valid corpus at 99.7% and rejects 37/145 `tests/ui` negative
  fixtures; negative coverage is a ratchet because range, unsafe and trait
  rules are not modelled yet;
- codegen: the curated corpus builds and runs with identical output, and the
  stage-3 corpus emits bit-identical C11 across runs.

The remaining MIR gaps are one moved-field case after a generic `&mut` call and
the raw-pointer rebinding case; the codegen stage still covers the documented
core subset rather than structs, enums, vectors and traits.

## Scope Boundaries

The six `selfhost/*.ae` stages implement and differentially verify the
documented self-hosting AE language subset (scalars, strings, control flow,
functions, structs, enums, vectors, and the core borrow/MIR checks). Full 1.0
self-compilation—compiling the entire AE compiler and `std` tree without the
Rust seed—remains an incremental 1.x milestone.
