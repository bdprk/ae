# AE 1.x Compatibility Policy

This document defines the user-facing compatibility promise for AE 1.x (as of AE 1.0.2), expanding on [spec/stability.md](../spec/stability.md) and [ADR-0248](adr/0248-1.0-scope-and-compatibility.md).

An accepted AE 1.0 program continues to compile and produce the same observable behavior across all 1.x releases, except where a change is explicitly introduced behind a new edition with an automated migration path.

## 1. What is covered by the 1.0 promise

- **Language syntax and semantics (`edition = "2026"`):** Accepted grammar, reserved keywords (`async`, `await`, `yield`, `macro`, `where`, `dyn`, `type`), type and ownership rules (partial moves, borrow lifetimes, closure environment capture), static trait dispatch, `Iterator` / `for` desugaring, `Option[T]` / `Result[T, E]` / `?` propagation, exhaustive `match`, and checked arithmetic trap semantics. Legacy `edition = "0.1"` and `"0.2"` packages remain accepted with deprecation warnings on lowercase container spellings.
- **`#[stable]` standard-library surface:** The 26 `stable 1.0` modules cataloged in [stabilization/std-api-review.md](stabilization/std-api-review.md) across `std/alloc`, `std/core`, `std/std`, and `std/net` (including `Bytes`, `Allocator`, `Set[T]`, `Deque[T]`, `Iterator`/`Range`, `Duration`, `Instant`, `SystemTime`, `ByteReader`/`BufReader`, `Write`/`BufWriter`, `Once`, `Arc`, `Mutex`, `Chan`, `TcpListener`/`TcpStream`, and `UdpSocket`).
- **Package manifest and lockfile (`ae.toml` / `ae.lock` v1):** `ae.toml` v1 tables (`[package]`, `[dependencies]`, `[dev-dependencies]`, `[target.<selector>]`; unknown keys ignored for forward compatibility) and the deterministic SHA-256-verified `ae.lock` v1 format ([spec/lockfile.md](../spec/lockfile.md)), including MVS resolution, local-directory and plain-`http://` static registries, and `--offline` fail-closed guarantees.
- **Stable CLI contract:** The stable subcommands (`new`, `init`, `build`, `run`, `test`, `bench`, `publish`, `vendor`, `check`, `fmt`, `vet`, `clean`, `add`, `remove`, `update`, `deps`, `fix --migrate`, `cache`, `doc`, `lsp`, `version`), `ae fmt` formatting output, `ae version --json` schema, and exit codes (`0` success, `1` rejected program or check diagnostic, `2` CLI usage error) defined in [spec/cli.md](../spec/cli.md).

## 2. What is explicitly outside the 1.0 promise

- **`#[unstable]` and `internal` standard-library modules:** Any module marked `unstable`, `internal`, or `delete/deprecate` in [stabilization/std-api-review.md](stabilization/std-api-review.md) (for example `Box`/`Rc`, `std/net/http.ae`, CSV/JSON/regex helpers, and `std/core` prototype helpers) may change, move, or be removed without an edition bump. Calling `#[unstable]` items emits a warning.
- **Debug and inspection dumps:** All `emit-*` subcommands (`emit-c`, `emit-pure-c`, `emit-pure-mir`, `emit-tree`, `emit-cfg`, `emit-mir`, `emit-resolve`, `emit-types`, `emit-hir`, `emit-ast`, `emit-tokens`), as well as `bindgen`, `release`, `explain`, and human-readable timing or diagnostic wording outside pinned conformance cases.
- **Self-hosting compiler tree:** Everything under `selfhost/` is outside the public standard-library and language stability surface.
- **Generated backend output:** Internal compiler IRs, cache layouts, and the exact C11 or WASM text emitted by compiler backends.

## 3. What is NOT a breaking change

The following changes are explicitly permitted within the 1.x line without an edition bump:

- **Soundness and memory-safety bug fixes:** Rejecting programs that previously compiled due to an unsoundness, borrow-check, or memory-safety hole.
- **Type-inference improvements:** Accepting programs that were previously rejected due to incomplete inference (for example, deeper bidirectional inference).
- **New compiler warnings and lints:** Adding non-fatal warnings (including deprecation or `#[unstable]` notices) and diagnostic clarity improvements.
- **New backends and performance optimizations:** Adding or switching default backends (such as pure-MIR vs legacy MIR or WASM), improving code generation, or changing cache internals while preserving observable program behavior.
- **Additive surface:** Adding new standard-library modules/items, CLI flags/subcommands, or additive language capabilities that do not alter existing 1.0 code.

## 4. How breaking changes are handled

Any intentional breaking change to the frozen 1.0 surface is gated by three mechanisms:

1. **Edition boundary and migration:** Breaking syntax or semantic changes are introduced only in a new edition (leaving `edition = "2026"` behavior intact for existing packages), paired with an idempotent `ae fix --migrate` rewrite. See [migration-0x-to-1.0.md](migration-0x-to-1.0.md) for the 0.x-to-2026 workflow.
2. **Automated API-diff gate:** [scripts/api_diff.py](../scripts/api_diff.py) (`--check`) snapshots every `stable 1.0` stdlib module and fails the release gate if any stable item is removed or has its signature altered.
3. **Append-only conformance and release-train gates:** Frozen observable behaviors are pinned in [conformance.md](conformance.md) (existing cases may never be altered to accept a different outcome; breaking changes require a new edition and a new case ID) and verified through the release-train gates in [release-train.md](release-train.md).
