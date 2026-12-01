# CLI contract (S3.3)

Status: **1.0 candidate**. The stable verbs below are part of the compatibility
promise; `emit-*` is explicitly unstable and may change shape without an
edition.

## Stable commands

| Command | Contract |
|---|---|
| `ae new <dir>` / `ae init [dir]` | scaffold a package with `edition = "2026"` |
| `ae build [project] -o <out>` | compile an executable (or `--shared` library) |
| `ae run [project] [-- <args>]` | build and run |
| `ae test [project] [filter]` | run `src/test.ae` through the harness |
| `ae bench [project]` | run `benches/*.ae` (or one file) and print per-file wall-clock |
| `ae publish [project] --registry <dir>` | write `<name>-<version>.aepkg` plus a version-sorted `<name>.index` to a local filesystem registry; dependency tables consume that directory with `registry = "<dir>"` or a static HTTP index with `registry = "http://host:port"` + `version`, selecting the minimum version satisfying every requirement collected for the package (MVS; plain HTTP only in v1) |
| `ae vendor [project] [--dir <vendor>]` | copy local path dependencies into a vendor source drop |
| `ae check [project]` | type-check only; `--json` / `--render` are diagnostic views |
| `ae fmt [--check]` | format a file or a package tree |
| `ae vet [project]` | `fmt --check` plus a full check pass |
| `ae clean` | clear the build/frontend cache |
| `ae add` / `ae remove` / `ae update` / `ae deps` | package graph operations |
| `ae fix --migrate <file\|project>` | moved-builtin headers + edition-2026 container spelling |
| `ae cache [stats\|clear]` | inspect or clear the cache |
| `ae doc [--test]` | render or test doc comments |
| `ae lsp` | language server over stdin/stdout |
| `ae version [--json]` | toolchain version, host and architecture; `--json` prints the stable object `{name, version, target_os, target_arch}` |

## Unstable commands

`emit-c`, `emit-pure-c`, `emit-pure-mir`, `emit-tree`, `emit-cfg`, `emit-mir`,
`emit-resolve`, `emit-types`, `emit-hir`, `emit-ast`, `emit-tokens`,
`--offline` is accepted by `check`/`build`/`run`/`test`; a static `http://` index is contacted only for an unlocked resolve or `ae update`, while locked builds read the verified cache and a missing pinned archive fails closed.

`bindgen`, `release` and `explain` are tooling surfaces. They
are versioned with the toolchain but are not covered by the 1.0 language
promise.

## Exit codes

- `0`: success.
- `1`: a user program failed to compile/run, or a check found a diagnostic.
- `2`: usage error (unknown command, wrong flags, malformed invocation).

Compilation diagnostics go to stderr in `ae: file:line:column: message` form;
program stdout is forwarded unchanged. `check --json` is the exception: its
structured diagnostic array is the stdout payload.

## Stability rules

- Adding a command or a flag is not breaking. Removing/renaming a stable
  command, changing its exit-code meaning, or changing `fmt` output is a
  breaking change and requires an edition/release-train decision.
- `--offline` is accepted by `check`/`build`/`run`/`test`; static HTTP registry
  transport is part of S3 and is used only when a manifest names an `http://`
  registry.
