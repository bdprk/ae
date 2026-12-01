# ADR-0257: `[dev-dependencies]` resolves for `ae test` only

- Status: Implemented (Dual platform)
- Date: 2026-12-01
- Associated Milestone: S3.2 (toolchain manifest)

## Context

`spec/manifest.md` froze the v1 manifest shape and reserved `[dev-dependencies]`,
`[features]`, `[profile.*]`, `[lib]`, `[[bin]]` and `[workspace]` as tables a
reader must accept (warn, never error) before the toolchain implements them.
`ae test` already exists: it stages `src/test.ae`, discovers `fn test_*() -> i64`
functions and compiles them with the package's import graph. The natural first
table to implement is `[dev-dependencies]` — test-only helpers a package wants
available to its tests but not linked into its shipped binary.

The import graph is built by `PathGraph::visit_inner`, which walks
`[dependencies]` recursively and records each alias as `@alias -> src/lib.ae`.
The lockfile (`ae.lock`) records the visited manifests and the compiled sources;
`ae build`/`run`/`check` verify it, while `ae test` resolves imports without
verifying the lock.

## Options

| Option | Pros | Cons | Resource Cost |
|---|---|---|---|
| A. Root dev-deps join the graph for `ae test` only; same entry rules as `[dependencies]` | Additive (no existing manifest changes meaning); reuses the whole resolution/lock machinery; matches the standard dev-dep rule | Lock does not yet pin dev-dep digests (test does not verify the lock anyway) | one bool on `PathGraph`, one merge at depth zero |
| B. Treat dev-deps as regular dependencies in every mode | Zero new logic | Defeats the purpose — test helpers link into the binary; misleading name | none |
| C. Mode-aware lockfile that pins dev-deps separately | Full integrity | Large change to `render`/`verify` and every command's lock path; far beyond the first slice | high |

## Decision

**Option A.**

1. **Parse.** `Manifest` gains `dev_dependencies: toml::Table`.
   `parse_manifest_str` extracts `[dev-dependencies]` (a non-table reports
   `expected a [dev-dependencies] table`) and removes it from the document so it
   no longer draws the "unknown manifest table" warning. Per-entry validation
   (table shape, known keys, relative path, path/archive exclusivity) is the
   existing `[dependencies]` loop, unchanged.
2. **Resolve.** `PathGraph` gains `include_dev: bool`. `entry_path_with(input,
   dev)` sets it; `entry_path` is `entry_path_with(input, false)`. In
   `visit_inner`, at depth zero only (`is_root`), the root's dev-deps merge into
   the dependency iteration. A duplicate alias must be byte-identical (the
   `[target]` merge rule); a conflicting one is an error. A dependency's own
   dev-deps are never read.
3. **Activate.** `ae test` calls `entry_path_with(&input, true)`; every other
   command keeps `false`. The empty-graph short-circuit considers dev-deps when
   `dev` is set, so a package with only dev-deps still visits for test.
4. **Lock.** `ae update` locks the build graph (dev=false); `ae test` resolves
   dev-deps without verifying the lock. Pinning dev-dep digests in the lock is a
   later refinement (option C), recorded here so it is not mistaken for an
   oversight.

## Consequences

- `src/test.ae` may `use "@alias"` a dev-dep; `src/main.ae` may not (resolution
  fails, as for any unknown alias).
- A library's `[dev-dependencies]` do not leak into a consumer's graph.
- `spec/manifest.md` §5a documents the table; §6/§7 drop it from the
  reserved/unimplemented lists.
- Test `dev_dependencies_resolve_for_test_only` pins all three halves: test
  resolves the dev-dep, build succeeds without it, and main.ae importing it is
  rejected.
