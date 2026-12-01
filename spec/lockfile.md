# Lockfile format (`ae.lock`) — v1

> Stable from 1.0. Implemented by `src/package.rs` (`PackageLock::render`,
> `verify`, `parse_lock_archives`); round-trip and corruption tests in
> `tests/execution.rs` (`lockfile_is_independent_of_dependency_order_and_
> working_directory`, `concurrent_cache_writers_leave_one_usable_entry`,
> `release_manifest_verifies_hashes_and_completeness` covers the sibling
> release-manifest format).

## File shape

```
ae-lock-v1
archive <name> <version> <sha256> [<path>]
manifest <sha256> "<relative path>"
source <sha256> "<relative path>"
```

- Line 1 is the format version. A file without `ae-lock-v1` is rejected with
  `invalid lockfile header (expected ae-lock-v1)` and the build asks for
  `ae update`.
- `archive` pins a cached/registry package: name, version, SHA-256 of the
  archive bytes, and optionally the archive path relative to the lockfile.
  Verification fails closed **before extraction**: a tampered archive is
  rejected (`cached package '<alias>' hash mismatch: expected …, observed …`).
- `manifest <digest> "<path>"` pins every package manifest in the graph
  (digest = SHA-256 of the manifest bytes), so editing a dependency's
  `ae.toml` invalidates the lock instead of silently rebuilding.
- `source <digest> "<path>"` pins every compiled source unit; the digest covers
  the unit's content and the frontend's interface summary.
- Paths are written relative to the lockfile's directory with `/` separators
  and are quoted. A non-UTF-8 path is rejected. [R:lockfile.format]

## Determinism

- Lines are sorted: archives lexicographically, manifests and sources by path.
- The same dependency graph produces byte-identical lockfiles regardless of
  manifest ordering or the working directory (tested).
- Generation is atomic: a temporary file is written and renamed, and two
  concurrent writers leave one usable entry (tested). [R:lockfile.determinism]

## Verification

`ae build` verifies the lock against the compiled unit set and refuses to
publish a binary whose units do not match; `ae update` regenerates it. The
lock is the only trusted input for offline builds (v1: path/cached archives).

## Compatibility promise (1.0)

- The header `ae-lock-v1` and the three line kinds are frozen. A future format
  uses `ae-lock-v2`; readers accept v1 and upgrade in memory.
- Adding a new line kind is a format change and needs the version bump; unknown
  line kinds are ignored by v1 readers (forward compatibility).
- Reordering entries must not change the graph (canonical ordering above). [R:lockfile.verification-compat]
