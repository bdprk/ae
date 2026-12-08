# Release artifact flags: `-O3 -s` and a lean compiler profile

## Environment & methodology

- **Date**: 2026-12-08 (Asia/Shanghai)
- **Host**: Windows 10 x86-64, Intel64 Family 6 Model 141
- **Toolchain**: GCC (MinGW), `ae 1.0.2`
- **Purpose**: measure the effect of changing the generated-C release flags from
  `-O2` to `-O3 -s`, and of enabling thin LTO + symbol stripping for the `ae`
  compiler's own release build.
- **Method**: `ae build` with a fresh `AE_CACHE` per measurement; runtimes are
  wall-clock samples of the produced executable. This is a quick single-machine
  check, not a controlled performance report.

## Generated program artifacts

| Program | Source | `-O2` size (B) | `-O3 -s` size (B) | Size change | `-O2` best run (ms) | `-O3 -s` best run (ms) |
|---|---:|---:|---:|---:|---:|---:|
| hello | `examples/hello.ae` | 61,602 | 20,480 | -66.8% | — | — |
| fib(35) | `bench/fib.ae` | 66,817 | 23,552 | -64.7% | 33 | 8 |
| map | `bench/map.ae` | 72,894 | 31,232 | -57.2% | 106 | 90 |

The fib samples use 7 runs and the map samples 3 runs; both binaries print
identical output in every run. `-s` removes the symbol table only; `--debug`
builds stay at `-O0` and keep symbols.

## Compiler binary

| `ae.exe` release build | Size (B) |
|---|---:|
| default profile | 7,898,624 |
| thin LTO + `codegen-units = 1` + `strip = true` | 7,414,272 |

Size change: -6.1%. The release profile only affects the compiler artifact; the
development/test profile is unchanged.

## Reproduction

```sh
ae cache clear
ae build examples/hello.ae -o hello.exe
ae build bench/fib.ae -o fib.exe
ae build bench/map.ae -o map.exe
cargo build --release --bin ae
```

## Limits

The 1/1000-of-binary-size target is not reachable: a PE/ELF header plus the C
runtime already exceeds 61 bytes, so no hello-world executable of that size can
exist on these platforms. This report records the measured, reproducible wins
for the release pipeline instead of an unreachable multiplier.
