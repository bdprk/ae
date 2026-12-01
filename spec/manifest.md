# The manifest (`ae.toml`)

Status: **1.0 surface** (S3.1). `ae.toml` names a package, its edition and its
dependencies. v1 is frozen: every key below is read by the toolchain, unknown
content is a warning (never an error), and a later toolchain may only *add*
keys and tables to this shape.

## 1. Discovery

A package is a directory holding `ae.toml`. A command given a directory reads
`<dir>/ae.toml`; a command given a `.ae` file uses the nearest `ae.toml`
above it. A command with no path starts at the current directory and walks upward;
when nothing is found:

```
no ae.toml found in <cwd> or its parent directories
```

The file is UTF-8 TOML. A syntax error is reported as
`<manifest>: <toml error>`, with the byte offset TOML gives.

The manifest's **raw bytes** (before parsing) are what the lockfile records: the
manifest digest is the SHA-256 of exactly the bytes on disk, so a comment-only
edit changes the digest and asks for `ae update`.

## 2. `[package]`

Required table. Read keys:

| Key | Type | Rule | On violation |
|---|---|---|---|
| `name` | string | 1–64 characters, `[a-z0-9_-]` only | `package.name must have 1 to 64 lowercase letters, digits, underscores or hyphens` |
| `version` | string | three components, `0.1.0` | `package.version must be a three-component version such as 0.1.0` |
| `ae` | string | minimum toolchain version, `0.1` or `0.1.1` | `package.ae must be a toolchain version such as 0.1 or 0.1.1`; a floor above the installed version reports `package requires ae <floor> or later, installed version is <current>` |
| `edition` | string | optional; `0.1` (default) or `0.2` | `package.edition must be a string such as 0.2`; an unknown value reports `package.edition is not supported; this toolchain accepts: 0.1, 0.2` |

The edition is the dialect switch: `0.1` and `0.2` are both accepted by this
toolchain, and the S1 plan adds `2026` (container spelling `Vec[T]`, reserved
keywords) without removing either. A manifest without `edition` means `0.1`.

Metadata this toolchain does not consume — `authors`, `license`, `description` —
is accepted and ignored. Any other `[package]` key is a warning:

```
ae: <manifest>: warning: unknown [package] key '<key>' is ignored
```

Each warning is printed once per manifest and message per process, so a build
that reads the same manifest through several crates reports it once.

## 3. `[dependencies]`

Every entry is a table. Read keys:

| Key | Type | Meaning |
|---|---|---|
| `path` | string | a directory relative to the manifest's directory; must contain `ae.toml` |
| `version` | string | a major.minor requirement, `0.3` (see §4) |
| `archive` | string | the package name to read from the lockfile's `archive` records |

Rules, with their messages:

- A dependency must be a table:
  `dependency resolution for '<alias>' requires a nonempty path table`.
- An unknown key is an error, not a warning:
  `dependency '<alias>' has unsupported key '<key>'`.
- `path` must be relative:
  `dependency '<alias>' path must be relative to its manifest`. It is resolved
  against the manifest's directory and canonicalized; a path that does not exist
  reports the OS error.
- `path` and `archive` are mutually exclusive:
  `dependency '<alias>' cannot specify both 'path' and 'archive'`.
- A dependency with no `path` is resolved from `ae.lock`: its `archive` record
  supplies the version and hash, and the cache supplies the bytes. If no record
  exists, the build fails at resolution, not at compile time.
- `version` on a path dependency constrains the target's `package.version` with
  the §4 range; a mismatch reports
  `dependency '<alias>' requires version <req> but <path> is <version>`.
- `version` without `path` compares against the locked archive's version:
  `dependency '<alias>' requires version <req> but locked archive is <version>`.

Two declarations of one alias are allowed only when they are byte-identical
tables (the `[target]` merge in §5 relies on this); differing ones report
`multiple active declarations for dependency '<alias>'`.

Dependency graphs are acyclic (`package dependency cycle: <a -> b -> a>`) and
nested at most 128 manifests deep
(`<manifest>: package dependency nesting exceeds 128 levels`).

## 4. Version requirements

A requirement is a `major.minor` prefix, parsed with an implied patch zero and a
caret-style ceiling:

| Written | Accepts |
|---|---|
| `1.2` | `>=1.2.0`, `<2.0.0` |
| `0.3` | `>=0.3.0`, `<0.4.0` |
| `0.0.5` | `>=0.0.5`, `<0.0.6` |

A malformed requirement reports
`dependency '<alias>' version '<text>' must be a major.minor version such as 0.3`.

**MVS (registry era, specified now, implemented with the registry).** Resolution
picks, for every package, the *lowest* version that satisfies every requirer's
range and is present in the registry index — the minimum version selection rule.
If no such version exists, resolution fails naming the package, the ranges and
the versions considered. Path dependencies do not participate: a path is used
exactly as written, and a package reachable both by path and by name is one node,
not two (the duplicate-copy rejection in `spec/packages.md`).

## 5. `[target]`

Platform-conditional dependencies:

```toml
[target.'cfg(windows)'.dependencies]
winmm = { path = "../winmm" }
```

The selector is `cfg(<platform>)` with exactly one platform from
`windows`, `unix`, `x86_64`, `arm64`; anything else reports
`unsupported target selector '<selector>'`. The table under it must contain
exactly one `dependencies` table, else
`target '<selector>' requires a dependencies table`. A selector that matches the
host adds its dependencies to the graph; a selector that does not is ignored, but
its shape is still validated. Merging uses the byte-identical duplicate rule in
§3 — two active declarations with different content are an error, never a
silent override.

## 5a. `[dev-dependencies]` (S3.2)

Same entry shape and rules as `[dependencies]` (§3): every entry is a table
with `path` / `version` / `archive`, an unknown key is an error, paths are
relative, and `path`/`archive` are mutually exclusive. A non-table
`[dev-dependencies]` reports `expected a [dev-dependencies] table`.

The difference is *when* the entries resolve:

- `ae test` pulls the **root package's** dev-dependencies into the graph, so
  `src/test.ae` may `use "@alias"` them.
- `ae build`, `ae run`, `ae check` and the emit commands do not: a dev-dep is
  not a build dependency, and `src/main.ae` importing one fails resolution.
- A dependency's own `[dev-dependencies]` are never resolved — only the root's
  are read (the standard rule), so a library's test-only helpers do not leak
  into a consumer's graph.

A dev-dep alias that also appears in `[dependencies]` must be a byte-identical
table; a conflicting one reports `multiple active declarations for dependency
'<alias>'`, exactly like the `[target]` merge.

Lockfile coverage of dev-dependencies is a later refinement: `ae update` locks
the build graph, and `ae test` resolves dev-deps without verifying the lock.

## 6. Forward compatibility

A v1 reader must accept a manifest written for a newer toolchain. Unknown
**top-level tables** are warnings:

```
ae: <manifest>: warning: unknown manifest table [<table>] is ignored
```

and for the tables this roadmap already names, the warning adds a hint:

```
unknown manifest table [features] is ignored (not supported by this toolchain yet)
```

The hinted names are `features`, `profile`, `lib`, `bin` and `workspace`
(`dev-dependencies` is read since S3.2, §5a). They are warnings, not errors, precisely so a manifest can carry them
before the toolchain implements them; when one of them is implemented, reading it
must be additive — no existing manifest changes meaning.

Unknown keys *inside* `[dependencies]` stay errors (§3): a dependency table is a
resolution instruction, and silently ignoring half of one would build a different
graph than the author asked for.

## 7. What v1 does not have

`[features]`, `[profile.*]`, `[lib]`, `[[bin]]` and `[workspace]` are reserved,
not implemented. `[dev-dependencies]` is implemented (§5a). `ae new` / `ae init`
write a `[package]` table with `name`, `version`, `edition` and `ae` only.

## 8. Error surface

Every message above is prefixed with the manifest path and printed on stderr with
the `ae: ` prefix (`spec/cli.md` §3). Nothing in this file is a warning except the
two unknown-content classes in §2 and §6: a manifest either names a package the
toolchain can build, or the build stops before compiling anything.
