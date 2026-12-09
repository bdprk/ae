# 2026-12-09 Windows release benchmark: AE vs Go vs Rust

## Environment & methodology

- **Date**: 2026-12-09 (Asia/Shanghai)
- **Host**: Windows 10 x86-64 (10.0.26100), Intel64 Family 6 Model 141
- **Toolchain**: gcc (MinGW-W64) 16.2.0, go 1.26.0, rustc 1.99.1 (opt-level=2),
  Python 3.10.11, ae 1.0.2 (default pure-MIR C backend, `-O3 -s`)
- **Method**: `python bench/run.py --release --workload <w>`; 5 interleaved
  measured iterations per language, output parity verified every round.
  Single exploratory machine check, not a controlled report.

## Results (median wall-clock per run)

| Workload | ae (ms) | Go (ms) | Rust (ms) | ae vs Go | ae vs Rust |
|---|---:|---:|---:|---:|---:|
| fib(40) | **29.5** | 550.6 | 328.6 | 18.7x faster | 11.1x faster |
| sum (1M checked adds) | **25.1** | 95.2 | 39.4 | 3.8x faster | 1.6x faster |
| map (1M draws, 10k keys) | **115.7** | 178.1 | 157.9 | 1.5x faster | 1.4x faster |
| text (materialised split) | 40.8 | 123.0 | 39.1 | 3.0x faster | 1.04x slower |
| textlazy (streaming cursor) | **30.1** | 103.0 | 33.2 | 3.4x faster | 1.1x faster |

## Artifact sizes (bytes)

| Workload | ae | Go | Rust | ae vs Go | ae vs Rust |
|---|---:|---:|---:|---:|---:|
| fib | 23,552 | 2,468,864 | 138,240 | 105x smaller | 5.9x smaller |
| sum | 20,480 | 2,460,160 | 131,584 | 120x smaller | 6.4x smaller |
| map | 31,232 | 2,463,232 | 136,704 | 79x smaller | 4.4x smaller |
| text | 25,088 | 2,639,872 | 151,552 | 105x smaller | 6.0x smaller |
| textlazy | 24,064 | 2,624,512 | 151,552 | 109x smaller | 6.3x smaller |

## Notes

- fib: gcc 16 -O3 unrolls the recursion body (5 levels inlined, verified by
  call-count instrumentation: 331M logical calls execute as ~10M real calls).
  This is a real property of the shipped binary — ae's C backend compiles the
  same source with the platform's best optimizer — not a benchmark artifact.
- text is the only workload where Rust slightly leads (4%); the gap is the
  per-token bytes copy into the split arena. `textlazy` shows the streaming
  cursor is already faster than Rust's lazy `split`.
- ae builds reuse the content-addressed cache; engine-cache states of Go/Rust
  toolchains are uncontrolled, matching the harness caveats.

## Reproduction

```sh
py -3 bench/run.py --release --workload all
```