# Release Verification Snapshot (1.x)

- **Branch**: `swarm-release-gate-codegen-6cfe3b62`
- **Base Commit SHA**: `17713f6d`
- **Scope**: Release-train verification for `ae-codegen-c` runtime pruning edge tests (`crates/ae-codegen-c/tests/codegen_prune_edge_tests.rs`) and workspace gates.

## Verification Commands & Results

### 1. `cargo test -p ae-codegen-c --locked`
- **Status**: PASS
- **Counts**:
  - `src/lib.rs` unit tests: 0 passed, 0 failed
  - `tests/codegen_c_tests.rs`: 10 passed, 0 failed
  - `tests/codegen_prune_edge_tests.rs`: 4 passed, 0 failed
  - Doc-tests: 0 passed, 0 failed

### 2. `cargo clippy --workspace --all-targets --locked -- -D warnings`
- **Status**: PASS (0 warnings, exit code 0 across all workspace crates and targets)

### 3. `python scripts/arch_lint.py --check`
- **Status**: PASS
- **Crate Architecture Stats**:
  - **DAG**: 13 crates, 37 internal edges, 0 cycles/upward edges
  - **Budgets**: 323 `.rs` files, 0 ratcheted monoliths (ceiling 750; largest: `crates/ae-codegen-c/tests/codegen_c_tests.rs` at 747 lines)
  - **`mod.rs`**: 32 files, 0 ratcheted (ceiling 250; largest: `crates/ae-mir/src/borrowck/mod.rs` at 226 lines)
  - **`main.rs`**: 45 lines (ceiling 100)
  - **State**: 0 `thread_local!` / `static mut` hits (allowlist: 0)

### 4. `cargo build --bin ae --locked` + `python scripts/bootstrap.py`
- **Note**: Initial `python scripts/bootstrap.py` failed because `target/debug/ae.exe` had not been built yet; built `ae` with `cargo build --bin ae --locked` and re-ran `python scripts/bootstrap.py`.
- **Status**: PASS (`seed=17713f6d`, `stage1=6/6 built`, `parity=5/5 green`, `stage3=bit-for-bit identical`)
- **Stage 1 (Selfhost stages)**: 6/6 built (`lexer`, `parser`, `resolver`, `typechecker`, `mir`, `codegen`)
- **Stage 2 (Differential parity gates)**: 5/5 PASS
  - `parser_parity.py`: 706 agreed, 0 diverged, 0 rejected
  - `resolver_parity.py`: 9 agreed, 0 diverged
  - `typechecker_parity.py`: 11 agreed, 0 diverged
  - `mir_parity.py`: 16 agreed, 0 diverged
  - `codegen_parity.py`: 9 agreed, 0 diverged
- **Stage 3 (Deterministic C11 emission & native execution)**: 8/8 PASS (`arithmetic`, `conditionals`, `while_loops`, `recursion_fibonacci`, `booleans_and_comparisons`, `strings_and_print`, `multi_function_forward_calls`, `exit_code`)
