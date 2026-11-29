# Handover — expand

- Date: 2026-11-29 (+08:00)
- Branch: `agent/expand`, based on `b9a8b3c9`; all work is committed and pushed
- Worktree: `D:/用户/trevv/桌面/projects-bdprk-副号/worktrees/expand`
- Areas: frontend lowering, the two C backends (legacy + pure), the MIR
  interpreter, std modules, benchmarks, CI and docs

## What is done

Twenty slices, each with fixtures/docs and a green verification run:

- **Language surface.** `match` takes an enum-typed value subject (a call
  result), materialized into a hidden local with correct release on early
  return; `std/std/path.ae` gained `normalize` and `stem`; bare generic calls
  infer `&vec[T]`, `&map[K, V]` and single-parameter composites (P2.5.2).
- **Code generation / runtime.** Checked `i64` arithmetic lowers to
  `__builtin_*_overflow` (gcc emits `add` + `jo`); generated functions carry
  `__attribute__((used))` so gcc splits recursion (ADR-0246); the pure emitter
  writes a two-way `bool` branch as `if`/`else`. `fib(40)` release: legacy
  0.369 s → 0.204 s, pure 0.258 s → 0.221 s; both are ~40% faster than Rust
  with `-C overflow-checks=on`.
- **Toolchain.** `ae build` keeps a running cache size (`<cache>/total`) instead
  of walking 100k cache entries per publish (cold build 9.0 s → 0.30 s).
  `bench/run.py --pure` measures the pure backend; reports and raw JSONs live
  in `bench/reports/2026-11-29-*`.
- **Interpreter.** Every accepted fixture and example the interpreter can run
  now answers exactly what the compiled backend answers: `map_inc` write-back,
  `&mut` map/vector copy-back, `remove_at` `Drop`, canonical float text,
  POSIX-spelled file errors, signed-zero `min`/`max`, `path_name`/`path_parent`
  trailing separators, `args()` = the program's own argv, `join` over a
  `&vec[string]` parameter. `scripts/interp_parity.py` walks 296 programs and
  is now a CI step (`--max 0`).
- **Merge readiness.** R5.1's ledger → `docs/checklist.md` regeneration is
  consistent again (the M4.4 rows carry evidence in the ledger, Prototype
  154/202, Charter-1.0 125/202); `cargo clippy --workspace --all-targets --
  -D warnings` is green on the current toolchain.

## What is half-done

- **Pure backend performance.** The 41% `text` gap was traced (parallel
  investigation: runtime diff, disassembly, staged timing) to `ae_vec_split`
  malloc'ing and freeing each of ~400k tokens; slice 177 replaced it with the
  legacy two-pass arena, so `text` is now 48.9 ms pure vs 49.8 ms legacy
  (report: `bench/reports/2026-11-29-windows-pure-split-arena.md`). `--pure`
  still trails legacy on the other workloads: sum 35 vs 31 ms, fib 251 vs 228,
  map 174 vs 151, with textlazy tied. Those gaps are unprofiled.
- **Open checklist items.** M4.4.02 (Linux `epoll`), M4.4.03 (Windows IOCP),
  M4.4.07 (a language-level query for bounded queued bytes), the M5.1/M5.2
  native-backend ABI steps, M7 interop/self-hosting and M8 release engineering.
  P2.5 still lacks return-only inference (`fn make[T]() -> T` driven by a
  local annotation) — the last inference rung.

## Next step

```sh
cd 'D:/用户/trevv/桌面/projects-bdprk-副号/worktrees/expand'
cargo test --test execution
cargo test --test pure_e2e_corpus_gate
python scripts/interp_parity.py --max 0
python bench/run.py --release --pure
```

Highest-value next slices: (1) profile and fix the pure backend's `text` gap;
(2) Linux `epoll` rung for M4.4.02; (3) return-only generic inference. Before
merging to `main`, wait for the GitHub Test workflow to go green — the local
rehearsal (workspace tests, clippy, checklist regeneration, std layering,
route/deny ratchets, interpreter parity, WSL `verify_generated_c.py
--sanitize`) is fully green, but CI itself has not run on this branch.

## Evidence (final local run)

- `cargo test --workspace --locked`: all green; `execution` 381/381;
  pure corpus gate 244/244; p25 inference 2/2.
- `python scripts/diff_fuzz.py --seeds 400 --start 5000`: 400 seeds, 0 failures,
  400/400 compared through the pure-MIR C backend.
- `python scripts/interp_parity.py --max 0`: agreed=242, uncovered=54
  (extern and network shapes the interpreter refuses), diverged=0 — same
  numbers on Windows and WSL Ubuntu.
- `scripts/wsl-linux-gate.sh`: Linux build + AddressSanitizer verification
  passed; `cargo clippy --workspace --all-targets -- -D warnings`: green.
- `python scripts/gen_checklist.py --check`: green.

## Files touched

`crates/ae-compiler/src/frontend/*` (lowering, interp, codegen), `crates/
ae-codegen-c/src/*` (pure emitter/runtime), `crates/ae-compiler/src/runtime*.c`
(legacy runtime), `src/main.rs` (CLI cache/argv), `std/std/path.ae`,
`tests/run/*`, `tests/execution.rs`, `scripts/interp_parity.py`, `bench/*`,
`.github/workflows/test.yml`, `AGENTS.md`, `CHANGELOG.md`, `docs/adr/0246-*`,
`docs/current-language.md`, `docs/architecture/grammar-inventory.md`,
`docs/implementation-ledger.md`, `docs/checklist.md`, `AGENT_PROGRESS.md`.
