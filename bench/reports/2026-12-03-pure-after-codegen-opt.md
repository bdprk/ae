# Legacy vs Pure-MIR vs Rust (`rustc -O`) Comparative Benchmark Report

## Environment & Methodology

- **Timestamp (UTC)**: `2026-12-03T02:32:18Z`
- **ae version**: `ae 1.0.2 (windows, x86-64)`
- **rustc version**: `rustc 1.99.1 (58cf8f9c3 2026-10-13)` (compiled with `-O`)
- **OS**: `Windows 10 (Windows-10-10.0.26300-SP0)`
- **CPU / Arch**: `AMD64` / `Intel64 Family 6 Model 141 Stepping 1, GenuineIntel`
- **Python**: `3.10.11`
- **Sample Size**: `5` measured iterations (`1` warmup), interleaved execution

## Results

| Workload | Parity | Legacy Med (ms) | Legacy p95 (ms) | Pure Med (ms) | Pure p95 (ms) | Speedup (leg/pure) | Rust Med (ms) | Rust p95 (ms) | Pure/Rust | Legacy Size (B) | Pure Size (B) | Rust Size (B) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fib_compute | PASS | 98.75 | 101.08 | 76.01 | 86.57 | 1.299x | 79.24 | 80.90 | 0.959x | 76162 | 69396 | 137216 |
| map_alloc | PASS | 40.95 | 41.27 | 29.57 | 30.36 | 1.385x | 44.09 | 45.30 | 0.671x | 76344 | 73634 | 138240 |
| text_scan | PASS | 47.20 | 47.34 | 28.95 | 30.22 | 1.630x | 14.08 | 15.92 | 2.056x | 78098 | 74697 | 136192 |

## Parity Verification

All compiled binaries (AE Legacy, AE Pure-MIR, and Rust `-O`) are verified for byte-for-byte stdout parity prior to timing and on every measured iteration.

| Workload | Source | Parity | Stdout Bytes | Stdout SHA-256 |
|---|---|---:|---:|---|
| fib_compute | `bench/suite/fib_compute.ae` | PASS | 52 | `4095062e6555af848e91e63701c5149fad78cb36b50b3179e3fead14d7fb1a91` |
| map_alloc | `bench/suite/map_alloc.ae` | PASS | 70 | `e1690d7a9778706679f42c41f1bb7f019140487a4248f0daa674a06b15c17fe1` |
| text_scan | `bench/suite/text_scan.ae` | PASS | 94 | `94d160e2a349516514ae10155d734e9a5e26ae3bf7b4cfbebd231e9d7f047715` |

## Snapshot Suite Under `AE_BACKEND=pure`

Command: `AE_BACKEND=pure cargo test --test snapshots --locked`

- **Result**: `5 passed; 1 failed` (`hir_snapshots`, `types_snapshots`, `resolve_snapshots`, `json_ui_snapshots`, `ui_snapshots` passed; `run_snapshots` failed).
- **Failure**: `tests/run/pool_blocking_io.ae` (`release=false` and `release=true`) failed C compilation (`exit code: 1`) with `error: unknown type name 'ae_task_entry_fn'` in `ae_pool_worker_run` / `ae_pool_spawn` and `implicit declaration of function 'ae_pool_spawn'`.
- **Readiness Note**: `ae-codegen-c` runtime pruning emits `ae_pool` without `ae_task_entry_fn` when `pool_blocking_io.ae` is compiled; this needs to be fixed in `crates/ae-codegen-c` before switching the default backend to Pure-MIR.
