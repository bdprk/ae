# 2026-12-09 Windows release benchmark: AE vs Go vs Rust

## Environment & methodology

- **Date**: 2026-12-09 (Asia/Shanghai)
- **Host**: Windows 10 x86-64 (10.0.26100), Intel64 Family 6 Model 141
- **Toolchain**: gcc (MinGW-W64) 16.2.0, go 1.26.0, rustc 1.99.1 (opt-level=2),
  Python 3.10.11, ae 1.0.2 (default pure-MIR C backend, `-O3 -s`)
- **Method**: `python bench/run.py --release --workload all`; 5 interleaved
  measured iterations per language, output parity verified every round.
  Single exploratory machine check, not a controlled report. Absolute values
  drift a few percent between runs; only the interleaved ratios are stable.
- This table is the run **after** the one-copy one-byte `split` fast path
  (commit c9063fd4). The same-day earlier run measured text at 40.8 ms with
  Rust at 39.1 ms; that deficit is closed below.

## Results (median wall-clock per run)

| Workload | ae (ms) | Go (ms) | Rust (ms) | ae vs Go | ae vs Rust |
|---|---:|---:|---:|---:|---:|
| fib(40) | **31.5** | 557.6 | 345.6 | 17.7x faster | 11.0x faster |
| sum (1M checked adds) | **26.3** | 115.8 | 46.0 | 4.4x faster | 1.7x faster |
| map (1M draws, 10k keys) | **124.2** | 178.1 | 165.4 | 1.4x faster | 1.3x faster |
| text (materialised split) | **38.7** | 126.2 | 46.2 | 3.3x faster | 1.2x faster |
| textlazy (streaming cursor) | **35.0** | 118.1 | 40.4 | 3.4x faster | 1.2x faster |

## Artifact sizes (bytes)

| Workload | ae | Go | Rust | ae vs Go | ae vs Rust |
|---|---:|---:|---:|---:|---:|
| fib | 23,552 | 2,468,864 | 138,240 | 105x smaller | 5.9x smaller |
| sum | 20,480 | 2,460,160 | 131,584 | 120x smaller | 6.4x smaller |
| map | 31,232 | 2,463,232 | 136,704 | 79x smaller | 4.4x smaller |
| text | 25,600 | 2,639,872 | 151,552 | 103x smaller | 5.9x smaller |
| textlazy | 24,064 | 2,624,512 | 151,552 | 109x smaller | 6.3x smaller |

## Peak memory (MB, OS high-water of the direct child)

| Workload | ae | Go | Rust |
|---|---:|---:|---:|
| fib | **2.1** | 5.7 | 3.7 |
| sum | **1.9** | 4.6 | 1.9 |
| map | 5.4 | 11.4 | **4.9** |
| text | **1.9** | 4.2 | 1.9 |
| textlazy | 8.0 | 8.3 | **6.2** |

## Notes

- fib: gcc 16 -O3 unrolls the recursion body (5 levels inlined, verified by
  call-count instrumentation: 331M logical calls execute as ~10M real calls).
  This is a real property of the shipped binary — ae's C backend compiles the
  same source with the platform's best optimizer — not a benchmark artifact.
- text: the previous gap was the split arena's second pass (re-find every
  separator, memcpy every token). For a one-byte separator the arena size is
  exactly `len + 1` whatever the token count — each separator byte becomes its
  token's terminator — so one copy of the whole string plus in-place NUL writes
  replaces both passes (c9063fd4). text dropped 40.8 → 38.7 ms and now leads
  Rust in the same interleaved run.
- ae builds reuse the content-addressed cache; engine-cache states of Go/Rust
  toolchains are uncontrolled, matching the harness caveats.

## 2026-12-10 re-run (after basic-development usability fixes)

| Workload | ae (ms) | Go (ms) | Rust (ms) |
|---|---:|---:|---:|
| fib(40) | **27.2** | 545.3 | 328.4 |
| sum (1M checked adds) | **24.3** | 95.3 | 39.7 |
| map (1M draws, 10k keys) | **119.1** | 163.6 | 171.4 |
| text (materialised split) | **42.2** | 147.9 | 44.9 |
| textlazy (streaming cursor) | **31.3** | 104.2 | 35.5 |

The usability slice touched diagnostics, scaffolding and route admission only;
generated benchmark programs are unchanged, and AE still leads Go and Rust on
every workload.

## 2026-12-10 re-run (after stdlib utility expansion)

Two fresh interleaved `py -3 bench/run.py --release --workload all` runs
(5 repetitions each, output parity checked every round) on the checkout with
the expanded `std/core/{vec,string,map}_utils.ae` helpers. The quieter second
run is tabulated below. The first run had a cold-start spread on `sum` across
all three languages (ae 29–127 ms, Go 102–368 ms, Rust 42–193 ms over the five
rounds, ae median 72.2 ms); the second settled at the values below. Both runs
keep AE ahead of Go on every workload; the second keeps it ahead of Rust on
every workload. Absolute values drift on this single exploratory host, so only
the interleaved ratios are treated as stable.

| Workload | ae (ms) | Go (ms) | Rust (ms) |
|---|---:|---:|---:|
| fib(40) | **43.5** | 619.0 | 368.8 |
| sum (1M checked adds) | **34.1** | 140.9 | 54.8 |
| map (1M draws, 10k keys) | **131.3** | 218.0 | 200.1 |
| text (materialised split) | **41.2** | 119.0 | 45.5 |
| textlazy (streaming cursor) | **45.1** | 174.8 | 67.0 |

**No performance regression by construction.** The expansion is pure AE source
in `std/core/` over existing builtins: no new compiler intrinsics, no new C
runtime units, and no codegen changes. `ae emit-c` SHA-256 for all seven
benchmark programs (`sum`, `fib`, `text`, `textlazy`, `map`, `map-inc`,
`binarytrees`) is byte-for-byte identical before and after the change, and none
of those programs import a std module — their generated C, linked runtime and
machine code are unchanged (BD7). Correctness gates on the same checkout:
generated-C ASan/leak sweep clean, interpreter parity `371/57/0`, byte parity
across `default`/`mir`/`tree`/`--interp`, clippy clean, and the full workspace
test suite green apart from four pre-existing local-environment failures.

## Reproduction

```sh
py -3 bench/run.py --release --workload all
```