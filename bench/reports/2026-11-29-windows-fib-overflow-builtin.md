# Checked arithmetic through the overflow builtin — fib(40) (2026-11-29)

- Status: exploratory but reproducible; Windows x86-64 only (Linux not measured).
- Source: expand branch with the `__builtin_*_overflow` runtime change (both backends).
- Raw results: [2026-11-29-windows-fib-overflow-builtin.json](2026-11-29-windows-fib-overflow-builtin.json).
- Purpose: measure what ae's always-on integer overflow checks cost on a pure call
  workload, and whether lowering them to the hardware overflow flag closes the gap to
  Rust's own checked arithmetic. Not measured: allocation, I/O, code size, Linux.

## Environment

- Windows 11 x86-64, Intel i7-11800H @ 2.30 GHz, 16 GB; machine otherwise idle.
- gcc 16.2.0 (MinGW-W64 ucrt posix seh), rustc 1.99.1, go 1.26.0.
- ae: `cargo build` of the branch under test; `ae build` compiles the generated C with `-O2`
  (legacy backend), `ae build --pure` uses the pure-MIR C backend (also `-O2`).
- No CPU pinning, no power-policy control, no randomization; one process per timed run.

## Workload

`bench/fib.ae`: naive two-branch recursion returning `i64`, depth read from argv
(`fib(40)` = 331,160,281 calls). The depth comes from argv on purpose: with a literal
`40`, gcc `-O2` constant-folds the entire program (0.14 s for C is the folded case;
the measured C column above is the argv version and still folds per-call bodies only).
Every call performs one checked `n - 1`, one checked `n - 2` and one checked `+`.

## Reproduction

```sh
ae build bench/fib.ae -o fib_ae            # legacy
ae build bench/fib.ae --pure -o fib_pure   # pure C backend
gcc -O2 fib_c.c -o fib_c                   # plain int64_t, no checks
rustc -O fib_rs.rs -o fib_rs               # release, overflow checks off
rustc -O -C overflow-checks=on fib_rs.rs -o fib_rs_checked
go build -o fib_go fib_go.go
```

Each binary was warmed once, then four interleaved rounds; every timed run's stdout was
validated against `102334155`. Times are wall clock of the whole process.

The same workload is now wired into the shared runner, which is the reproducible form of
this table (`bench/fib.ae|.go|.rs`, expected output checked on every timed run):

```sh
python bench/run.py --release --workload fib
```

Raw runner output: [2026-11-29-windows-fib-runner.json](2026-11-29-windows-fib-runner.json).
That run overlapped other builds on the same machine, so its absolute medians are higher
than the isolated table below (ae 366 ms, Rust 310 ms, Go 510 ms); the ordering and the
ae-vs-Go and ae-vs-Rust ratios are the same.

## Results (seconds, n=4)

| Implementation | min | median | samples |
| --- | ---: | ---: | --- |
| ae legacy, before this change | 0.444 | 0.464 | 0.464 / 0.487 / 0.463 / 0.444 |
| ae legacy, after | 0.344 | 0.350 | 0.344 / 0.372 / 0.356 / 0.344 |
| ae pure, after | **0.267** | 0.279 | 0.267 / 0.287 / 0.270 / 0.297 |
| C, unchecked `int64_t` | 0.144 | 0.145 | 0.148 / 0.144 / 0.144 / 0.145 |
| Rust, unchecked (`-O`) | 0.210 | 0.214 | 0.217 / 0.213 / 0.210 / 0.215 |
| Rust, `-C overflow-checks=on` | 0.341 | 0.348 | 0.352 / 0.371 / 0.341 / 0.344 |
| Go (default build) | 0.432 | 0.435 | 0.437 / 0.432 / 0.437 / 0.434 |

## Reading

- The legacy backend's `i64` helpers were the portable pre-check form
  (`if ((b > 0 && a > INT64_MAX - b) || ...)`), which needs several compares per add and
  hides the carry from the CPU. Emitting `__builtin_add_overflow` / `_sub_` / `_mul_`
  (guarded by `__GNUC__ || __clang__`, the portable form stays as the fallback) turns each
  check into `add` + `jo`: legacy fib fell 0.444 → 0.344 s (**-22%**).
- With checks done that way, ae-legacy (0.344) sits exactly on Rust's checked build
  (0.341): the remaining difference to `-O` Rust (0.210) and C (0.144) is the checks
  themselves, which the charter keeps on in both profiles (Hard Rule 7).
- The pure backend is faster than the legacy one on this workload (0.267 vs 0.344): its
  direct expression emission keeps intermediate values in registers instead of routing
  every operation through a statement slot. Both ae backends are faster than Go's
  default build (0.432).
- Interpretation is limited to this call-only, `i64`-only workload on one Windows host;
  the same helpers serve every checked operation in every program, but the size of the
  win elsewhere is not established here.
