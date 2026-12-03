# Legacy vs Pure-MIR (Post-Inliner) vs Rust (`rustc -O`) Comparative Benchmark Report

## Environment & Methodology

- **Commit SHA**: `5f8171d6` (`Merge commit 'b3396cf3'; commit '9183da4e'; commit 'a85126fc'; commit 'f3b6d19f'`)
- **Timestamp (UTC)**: `2026-12-03T15:39:13Z`
- **ae version**: `ae 1.0.2 (windows, x86-64)`
- **rustc version**: `rustc 1.99.1 (58cf8f9c3 2026-10-13)` (compiled with `-O`)
- **OS**: `Windows 10 (Windows-10-10.0.26300-SP0)`
- **CPU / Arch**: `AMD64` / `Intel64 Family 6 Model 141 Stepping 1, GenuineIntel`
- **Python**: `3.10.11`
- **Sample Size**: `5` measured iterations (`1` warmup), interleaved execution across `--legacy`, `--pure`, and `rustc -O`

### Exact Commands

```powershell
cargo build --release --bin ae --locked
```

Because `ae build` now defaults to Pure-MIR (`--pure`), `bench/run_compare.py` was invoked with an explicit `--legacy` flag override on the legacy build path (`ae build <src> -o <exe> --legacy` vs `ae build <src> -o <exe> --pure`), using the same interleaved harness, parity check, and `rustc -O` reference compilation (`--iterations 5 --warmup 1 --compare-rustc`).

## Results

| Workload | Parity | Legacy Med (ms) | Legacy p95 (ms) | Pure Med (ms) | Pure p95 (ms) | Speedup (leg/pure) | Rust Med (ms) | Rust p95 (ms) | Pure/Rust | Legacy Size (B) | Pure Size (B) | Rust Size (B) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fib_compute | PASS | 104.76 | 107.27 | 79.37 | 83.01 | 1.320x | 80.93 | 85.09 | 0.981x | 76162 | 69396 | 137216 |
| map_alloc | PASS | 44.20 | 45.87 | 30.28 | 34.55 | 1.460x | 48.00 | 48.83 | 0.631x | 76344 | 73634 | 138240 |
| text_scan | PASS | 48.74 | 48.85 | 29.71 | 30.10 | 1.641x | 14.92 | 15.83 | 1.992x | 78098 | 74697 | 136192 |

Compared against the pre-inliner baseline in [2026-12-03-pure-after-codegen-opt.md](2026-12-03-pure-after-codegen-opt.md), Pure-MIR with CSE, DSE, `SwitchInt` simplification, and leaf inlining (`inline_small_leaf_functions`) maintains or improves the Legacy-vs-Pure speedup across all three workloads (`1.320x` vs `1.299x` on `fib_compute`, `1.460x` vs `1.385x` on `map_alloc`, `1.641x` vs `1.630x` on `text_scan`) with identical compact output binaries (`69,396` B, `73,634` B, `74,697` B).

## Raw Timings (ms)

| Workload | Mode | Samples (5 measured iterations, ms) | Median (ms) | p95 (ms) |
|---|---|---|---:|---:|
| `fib_compute` | Legacy (`--legacy`) | `107.461, 99.447, 98.733, 106.517, 104.763` | 104.763 | 107.272 |
| `fib_compute` | Pure-MIR (`--pure`) | `79.374, 77.216, 77.444, 83.215, 82.193` | 79.374 | 83.011 |
| `fib_compute` | Rust (`rustc -O`) | `80.933, 79.584, 80.085, 84.976, 85.113` | 80.933 | 85.086 |
| `map_alloc` | Legacy (`--legacy`) | `46.267, 44.297, 43.528, 41.209, 44.195` | 44.195 | 45.873 |
| `map_alloc` | Pure-MIR (`--pure`) | `34.288, 34.613, 30.093, 30.277, 29.834` | 30.277 | 34.548 |
| `map_alloc` | Rust (`rustc -O`) | `48.737, 48.853, 48.001, 44.810, 45.010` | 48.001 | 48.830 |
| `text_scan` | Legacy (`--legacy`) | `47.971, 48.745, 48.343, 48.846, 48.848` | 48.745 | 48.847 |
| `text_scan` | Pure-MIR (`--pure`) | `29.028, 29.714, 29.790, 30.175, 29.523` | 29.714 | 30.098 |
| `text_scan` | Rust (`rustc -O`) | `14.019, 15.916, 14.918, 14.652, 15.489` | 14.918 | 15.831 |

## Parity Verification

All compiled binaries (AE Legacy, AE Pure-MIR, and Rust `-O`) are verified for byte-for-byte stdout parity prior to timing and on every warmup and measured iteration.

| Workload | Source | Parity | Stdout Bytes | Stdout SHA-256 |
|---|---|---:|---:|---|
| fib_compute | `bench/suite/fib_compute.ae` | PASS | 52 | `4095062e6555af848e91e63701c5149fad78cb36b50b3179e3fead14d7fb1a91` |
| map_alloc | `bench/suite/map_alloc.ae` | PASS | 70 | `e1690d7a9778706679f42c41f1bb7f019140487a4248f0daa674a06b15c17fe1` |
| text_scan | `bench/suite/text_scan.ae` | PASS | 94 | `94d160e2a349516514ae10155d734e9a5e26ae3bf7b4cfbebd231e9d7f047715` |
