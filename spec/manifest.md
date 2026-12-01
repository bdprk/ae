# Manifest format (`ae.toml`) — v1

> Stable from 1.0. Status: implemented by `src/package.rs`; tests in
> `tests/execution.rs` (package fixtures) and `tests/legacy/`.

## File shape

`ae.toml` is a TOML document. The supported top-level tables are
`[package]`, `[dependencies]` and `[target.<selector>]`. v1 reads those three
and ignores other top-level tables (an unknown *dependency* key is an error;
unknown keys inside `[package]` are ignored). A 1.x refinement will warn on
unknown keys and fail on unknown tables so typos cannot silently do nothing. [R:manifest.tables]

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
- Duplicate dependency aliases across `[dependencies]` and an active
  `[target.cfg(...)]` table are an error unless byte-identical.
- Two packages with the same name and different versions may not be linked
  into one program (path-graph v1 rule, M3.3.04). [R:manifest.dependencies]

## Compatibility promise (1.0)

- Removing or renaming a `[package]` key, or changing its meaning, is breaking
  and needs an edition.
- Adding an optional key is not breaking; it must default to the 1.0 behavior.
- v1 ignores unknown keys/tables; a 1.x release will turn unknown keys into
  warnings and unknown tables into errors (forward compatibility with a typo
  guard). That tightening is not breaking: no valid 1.0 manifest changes
  meaning.
