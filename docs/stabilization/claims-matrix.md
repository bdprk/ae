# Claims matrix (Phase 0.5)

Every user-visible claim in `README.md`, `spec/`, and `docs/tutorial.md` maps to
evidence and a status. A claim without evidence is a `gap`, not "implemented".
This matrix is the honesty gate for the 1.0 plan; it is updated when a claim or
its evidence changes.

Status values:

- `works` — the claim is pinned by a named test, fixture, or script and is
  green on the current tree.
- `gap` — the claim is stated but the evidence is missing, partial, or the
  implementation is known to be incomplete. A `gap` is a 1.0 blocker when the
  claim is part of the documented 1.0 surface.
- `1.x` — the claim is explicitly outside the 1.0 promise and cannot change an
  accepted program.

| # | Claim (source) | Evidence | Status |
|---|---|---|---|
| C01 | Core language: functions, `let`/`var`, scalars, checked arithmetic, `if`/`while`/`for`, `break`/`continue`, `assert` (`README`) | `tests/execution.rs`, `tests/run/*.ae`, `tests/ui/*.ae` | works |
| C02 | Data: arrays, `vec`, structs, enums + exhaustive `match`, slices (`README`) | `tests/run/*.ae`, `tests/snapshots.rs` | works |
| C03 | Memory: moves, deterministic release, borrow checking, partial field moves (`README`, `docs/resource-model.md`) | `tests/ui/borrow_*`, `tests/run/partial_*`, `tests/pure_borrowck_calibration.rs` | works for the documented local shapes; field-level drop flags remain `gap` (plan L4) |
| C04 | Generics, traits, closures, `Option[T]`, `?` (`README`, `spec/generics.md`) | `tests/run/*generic*`, `tests/types`, `tests/run/option_*`, `tests/run/annotated_enum_inference.ae`, `tests/run/enum_struct_payloads.ae`, `tests/run/nested_vector_*.ae`, `tests/run/int_keyed_map.ae`, `tests/run/field_borrow_inference.ae` | works; generic containers still rest on per-family internals (`gap`, plan L2) |
| C05 | Struct fields of enum type, enum struct payloads, and recursive enums (`Option` field, `Box[List]`) | `tests/run/option_struct_field.ae`, `tests/run/enum_struct_payloads.ae`, `tests/run/recursive_enum.ae`, `tests/ui/recursive_enum_box.ae`, `tests/ui/recursive_enum_ptr.ae`, `tests/ui/enum_payload_field_move.ae` | works (2026-12-05); raw-pointer payloads are a documented `gap` with a clean rejection (E0402) |
| C06 | `Vec[T]`/`Map[K,V]` spellings and `Bytes`/`String` boundary (`README`, `spec/bytes.md`) | `tests/run/container_spellings.ae`, `tests/run/nested_vector_index.ae`, `tests/run/nested_vector_fields.ae`, `tests/run/int_keyed_map.ae`, `tests/run/nested_map_fields.ae`, `tests/run/copy_prelude.ae`, `tests/run/vector_of_maps.ae`, `tests/run/vector_map_literal.ae`, `tests/run/int_float_map.ae`, `tests/run/generic_vec_field.ae`, `tests/run/generic_map_field.ae`, `tests/run/vector_wrapper.ae`, `tests/run/table_wrapper.ae`, `tests/run/container_spelling_inference.ae`, `tests/run/field_borrow_inference.ae`, `tests/run/bytes_*.ae`, `tests/ui/bytes_*` | works at the language surface (`Map[i64, i64]`/`Map[i64, string]` included); a real `std/alloc` implementation is `gap` (plan S1) |
| C07 | Strings: split/join/lines/slice/find/trim/tokenize (`README`) | `tests/run/string_utils.ae`, `tests/run/string_*.ae` | works |
| C08 | Concurrency: `spawn`/`wait`, channels, `select`, atomics, mutexes, tasks, pool (`README`) | `tests/run/chan_*`, `tests/run/arc_*`, `tests/run/mutex_*`, `tests/run/pool_*` | works for the API shapes; leak/handle/polling fixes are `gap` (plan Phase 5.7, F5) |
| C09 | Files/process/system: `try_*` file API, paths, metadata, `run_command`, `args`, env, clocks (`README`) | `tests/run/fs_*`, `tests/run/path_*`, `tests/run/env_*`, `tests/run/time_*` | works |
| C10 | Networking: TCP/UDP, deadlines, readiness, half-close, queued bytes (`README`) | `tests/run/tcp_*`, `tests/run/udp_*`, `scripts/verify_generated_c.py --leak` | works; Windows IOCP is `1.x` |
| C11 | C/Python interop: `extern "C"`, `#[no_mangle]`, `#[repr(C)]`, callbacks, `--shared`, bindgen (`README`) | `tests/run/extern_*`, `tests/run/ptr_*`, `tests/execution.rs` interop tests | works |
| C12 | Toolchain: check/build/run/test/fmt/vet/clean/bench/publish/vendor/doc/lsp, `emit-*`, editions, `fix --migrate` (`README`, `spec/cli.md`) | `tests/execution.rs`, `tests/lsp_server.rs`, `tests/run/legacy`, `scripts/check_conformance.py` | works; LSP syntax-error completion remains `gap` (P6.5, F9) |
| C13 | Packages: `ae.toml` v1, `ae.lock` v1, MVS, local/HTTP registries, offline/vendor (`spec/manifest.md`, `spec/lockfile.md`) | `tests/package_mvs_tests.rs`, `tests/package_integrity_m3307.rs`, `tests/execution.rs` offline tests | works for the documented v1 surface; HTTPS/TLS/git deps are `1.x` |
| C14 | Spec traceability: every rule has a fixture and vice versa (`spec/README.md`) | `scripts/spec_coverage.py --check` (122 rules, 109 fixtures, 0 unpaired) | works |
| C15 | Editions: `0.1`/`0.2`/`2026`, deprecation warnings, idempotent `ae fix --migrate` (`spec/stability.md`) | `tests/run/legacy`, `tests/execution.rs` edition tests | works |
| C16 | Dual platform: Windows x86-64 + Linux x86-64 (`README`, `docs/support-windows.md`) | CI `Test` workflow on both hosts | works in CI; the repository's recorded Windows/Linux `Test` runs are the platform evidence |
| C17 | 1.0 compatibility promise: the stable surface is frozen (`README`, ADR-0248) | `docs/stabilization/known-issues.md`, this matrix | **gap** — F1 (container internals), F4 (single borrowck), F5 (runtime leaks), F6 (real `std/alloc`) remain 1.0 gates; `v1.0.x` is a technology preview |

## How to update

1. Add or change a claim only with a named test/fixture/script in the same
   change.
2. A `gap` needs an owner and a plan phase; a `1.x` needs an ADR-0248
   rationale.
3. Run `scripts/spec_coverage.py --check` and the narrowest test for every
   changed row before committing.
