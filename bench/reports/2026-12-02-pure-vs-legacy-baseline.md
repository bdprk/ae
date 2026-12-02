# Legacy vs Pure-MIR vs Rust (`rustc -O`) Comparative Benchmark Report

## Environment & Methodology

- **Timestamp (UTC)**: `2026-12-02T15:04:09Z`
- **ae version**: `ae 1.0.2 (windows, x86-64)`
- **rustc version**: `rustc 1.99.1 (58cf8f9c3 2026-10-13)` (compiled with `-O`)
- **OS**: `Windows 10 (Windows-10-10.0.26300-SP0)`
- **CPU / Arch**: `AMD64` / `Intel64 Family 6 Model 141 Stepping 1, GenuineIntel`
- **Python**: `3.10.11`
- **Sample Size**: `5` measured iterations (`1` warmup), interleaved execution

## Results

| Workload | Parity | Legacy Med (ms) | Legacy p95 (ms) | Pure Med (ms) | Pure p95 (ms) | Speedup (leg/pure) | Rust Med (ms) | Rust p95 (ms) | Pure/Rust | Legacy Size (B) | Pure Size (B) | Rust Size (B) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| fib_compute | PASS | 122.82 | 129.44 | 119.12 | 125.42 | 1.031x | 106.34 | 112.92 | 1.120x | 76162 | 85244 | 137216 |
| map_alloc | PASS | 52.16 | 65.16 | 68.33 | 93.07 | 0.763x | 64.07 | 75.10 | 1.067x | 76344 | 86695 | 138240 |
| text_scan | PASS | 72.25 | 79.00 | 59.84 | 62.33 | 1.208x | 26.05 | 27.51 | 2.297x | 78098 | 87473 | 136192 |

## Parity Verification

All compiled binaries (AE Legacy, AE Pure-MIR, and Rust `-O`) are verified for byte-for-byte stdout parity prior to timing and on every measured iteration.

| Workload | Source | Parity | Stdout Bytes | Stdout SHA-256 |
|---|---|---:|---:|---|
| fib_compute | `bench/suite/fib_compute.ae` | PASS | 52 | `4095062e6555af848e91e63701c5149fad78cb36b50b3179e3fead14d7fb1a91` |
| map_alloc | `bench/suite/map_alloc.ae` | PASS | 70 | `e1690d7a9778706679f42c41f1bb7f019140487a4248f0daa674a06b15c17fe1` |
| text_scan | `bench/suite/text_scan.ae` | PASS | 94 | `94d160e2a349516514ae10155d734e9a5e26ae3bf7b4cfbebd231e9d7f047715` |
