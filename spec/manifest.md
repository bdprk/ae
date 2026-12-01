# Manifest format (`ae.toml`) — v1

> Stable from 1.0. Status: implemented by `src/package.rs`; tests in
> `tests/execution.rs` (package fixtures) and `tests/legacy/`.

## File shape

`ae.toml` is a TOML document. The supported top-level tables are
`[package]`, `[dependencies]`, `[dev-dependencies]` and
`[target.<selector>]`. v1 reads those four and ignores other top-level tables
(an unknown *dependency* key is an error; unknown keys inside `[package]` are
ignored). A 1.x refinement will warn on unknown keys and fail on unknown tables
so typos cannot silently do nothing. [R:manifest.tables]

```toml
[package]
name = "report"           # 1–64 chars: lowercase letters, digits, '-' or '_'
version = "0.1.0"         # three components; the package's own version
edition = "2026"          # optional; "0.1" | "0.2" | "2026" (default "0.1")
ae = "0.1"                # minimum toolchain version ("0.1" or "0.1.1")

[dependencies]
calc = { path = "../calc" }
# A cached/registry dependency (v1 form; registry transport is S3 work):
# util = { version = "0.3", archive = "util-0.3.0.aepkg" }

[dev-dependencies]
testkit = { path = "../testkit" }   # resolved by `ae test` only

[target.cfg(windows)]
[dependencies]
winhelper = { path = "../winhelper" }
# Selectors: cfg(windows) / cfg(unix); an unsupported selector is an error.
```

## Rules

- `package.name` must be a valid package name (the scaffold uses the directory
  name and rejects anything else).
- `package.version` is required and must be `major.minor.patch`.
- `package.edition` is optional and selects the syntax edition (M8.1.02):
  `0.1` and `0.2` are the pre-1.0 editions; `2026` is the 1.0 edition (S1.D.3).
  Anything else fails with the supported list.
- `package.ae` is the minimum toolchain version; a newer installed version is
  accepted, an older one is an error naming both versions. [R:manifest.package-fields]
- A dependency entry may be `{ path = "..." }` (relative to the manifest's
  directory, `/` separators) or `{ version = "...", archive = "..." }` for a
  cached archive. `path` and `archive` together is an error.
- `version` on a path dependency is a caret requirement (`0.3` admits `0.3.x`,
  not `0.4.0`); the locked/actual version must satisfy it.
- `[dev-dependencies]` entries follow the same shape and rules as
  `[dependencies]`; they resolve only for `ae test` (see below).
- Duplicate dependency aliases across `[dependencies]`, `[dev-dependencies]`
  and an active `[target.cfg(...)]` table are an error unless byte-identical.
- Two packages with the same name and different versions may not be linked
  into one program (path-graph v1 rule, M3.3.04). [R:manifest.dependencies]

## `[dev-dependencies]`

`[dev-dependencies]` is the test-only dependency table. It has the same entry
shape and rules as `[dependencies]`: every entry is a table, an unknown key is
an error, paths are relative, and `path` and `archive` are mutually exclusive.
A non-table value reports `expected a [dev-dependencies] table`.

The difference is *when* the entries resolve:

- `ae test` resolves the **root package's** dev-dependencies, so `src/test.ae`
  may `use "@alias"` them.
- `ae build`, `ae run`, `ae check` and the emit commands ignore the table; a
  dev-dependency is not a build dependency, and `src/main.ae` importing one
  fails resolution.
- A dependency's own `[dev-dependencies]` are never resolved — only the root's
  are read, so a library's test-only helpers do not leak into a consumer's
  graph.

A dev-dependency alias that also appears in `[dependencies]` must be
byte-identical; a conflicting one reports
`multiple active declarations for dependency '<alias>'`, exactly like the
`[target]` merge.

Lockfile coverage is a later refinement: `ae update` locks the build graph
only, and `ae test` resolves test-only path and registry dependencies on
demand.

## Compatibility promise (1.0)

- Removing or renaming a `[package]` key, or changing its meaning, is breaking
  and needs an edition.
- Adding an optional key is not breaking; it must default to the 1.0 behavior.
- v1 ignores unknown keys/tables; a 1.x release will turn unknown keys into
  warnings and unknown tables into errors (forward compatibility with a typo
  guard). That tightening is not breaking: no valid 1.0 manifest changes
  meaning.
- `[dev-dependencies]` was a reserved table in earlier 1.0 drafts. Reading it
  is additive: build and run semantics are unchanged, and only `ae test`
  gains the extra graph edges.
