# The `ae` command-line contract

Status: **1.0 surface** (S3.3). Everything on this page is a promise the
toolchain makes to scripts, editors and CI systems: the command names, their
arguments, which stream each byte goes to, and what the process exit status
means. A change to any of it is a breaking change and follows
`docs/stabilization/breaking-changes.md`.

Anything this page does not name — the exact wording of a diagnostic, the text
of a dump, the order of two warnings — is deliberately outside the contract.
Those may improve in a patch release.

## 1. Exit status

| Status | Meaning |
| --- | --- |
| `0` | The command did what it was asked. For `ae test` and `ae run`, the program itself also exited 0. |
| `1` | The user's program (or package) is at fault: a compile error, a failed test, a missing lock entry, a trap at run time. For `ae run`/`ae test`, a non-zero program status is passed through unchanged when it fits in a byte; a signal death or an out-of-range status becomes `1`. |
| `2` | The invocation is wrong: unknown command, wrong number of arguments, a flag in the wrong position, a missing required option, a non-UTF-8 argument where text is required. `2` never means "your code is broken". |

A command that fails prints its reason and exits non-zero; it never exits `0`
after writing a diagnostic. The reverse — a warning on stderr with exit `0` — is
normal: an unknown `ae.toml` key warns and the build still succeeds
(`spec/packages.md` §Unknown content).

## 2. Streams

- **stdout carries the requested artifact and nothing else.** `emit-c` prints
  one C translation unit, `emit-*` prints the dump the name promises, `check
  --json` prints one JSON array, `deps`/`doc` print their text, `run`/`test`
  print what the program printed. A script can redirect stdout to a file and
  get a valid artifact.
- **stderr carries everything about the run.** Diagnostics, warnings, progress
  and timings go here. Every line the toolchain writes about itself begins with
  `ae: ` (or `ae timing: `, §6), so a program's own output on stdout can never
  be confused with a toolchain message.
- **Diagnostics are one line each**, in the form

  ```
  ae: <file>:<line>:<column>: <message>
  ```

  where `<line>` and `<column>` are 1-based, `<column>` counts Unicode scalar
  values (not bytes) from the start of the line, and `<file>` is the path as it
  was named on the command line or in the manifest (relative paths stay
  relative). A message with no source position (a missing `main`, an I/O
  failure) prints as `ae: <message>`.

## 3. Commands

Below, *input* means a `.ae` file, a package directory, or nothing (the
manifest is discovered by walking up from the working directory to the first
`ae.toml`). A package builds its entry (`src/main.ae`, or the package's
declared entry) with its declared imports.

| Command | Arguments | stdout | Notes |
| --- | --- | --- | --- |
| `ae check` | `[input]` | nothing | Type-checks and borrow-checks. Diagnostics on stderr. |
| `ae check --json` | `[input]` | one JSON array (§4) | `[]` on success. Exit `1` when the array is not empty. |
| `ae check --render` | `[input]` | nothing | Like `check`, plus a source snippet under each diagnostic (§5). |
| `ae run` | `[input] [--release\|--interp\|--pure] [-- args...]` | the program's output | Compiles to a temporary executable, runs it, propagates its status (§1). `--` ends toolchain flags; everything after it reaches the program's `args()`. |
| `ae test` | `[input] [filter] [--interp]` | the test harness's output | Runs `#[test]` functions whose names contain `filter`. Exit `1` on any failure. |
| `ae build` | `[input] -o <output> [--debug] [--pure] [--shared]` | nothing | Writes an executable. **Never overwrites an existing file** — an existing output is a usage error. `--shared` emits a shared library instead. |
| `ae fmt` | `[--check] <file\|directory>` | nothing | Rewrites in place; with `--check`, prints `would reformat <file>` per file and exits `1` if any file would change. A directory means every `.ae` file beneath it. |
| `ae doc` | `[--test] [input]` | rendered docs | `--test` runs the doc examples instead of printing them. |
| `ae deps` | `[input]` | the dependency description | One line per dependency plus the resolved graph. |
| `ae new` | `<directory>` | `created package in <dir>` | Scaffolds a package. |
| `ae init` | `[directory]` | `initialized package in <dir>` | Adds a manifest to an existing tree. |
| `ae add` | `<path>` | the manifest line it wrote | Adds a path dependency. |
| `ae remove` | `<name>` | the manifest line it removed | Removes a dependency by alias. |
| `ae update` | `[input]` | nothing | Re-resolves and rewrites `ae.lock`. |
| `ae cache` | `[stats\|dir\|clear]` | the queried value | `stats` (the default) prints entry counts, byte totals and the active limit; `dir` prints the cache root; `clear` empties the cache. |
| `ae release` | `manifest <dir> -o <manifest>` \| `verify <manifest> [dir]` | `manifest written to …` / `manifest verified: …` | Release-artifact manifests: every artifact with its SHA-256, and a verifier that recomputes them before a tool is trusted. |
| `ae fix --migrate` | `<file.ae>` | a summary of edits | Applies the mechanical edition migrations (D3). |
| `ae bindgen` | `<header.h> [-o <out.ae>]` | the generated AE declarations, or the file | Translates a C header's declarations. |
| `ae explain` | `<E0000>` | `<CODE>: <explanation>` | Explains a diagnostic code. An unknown code is a usage error. |
| `ae lsp` | none | the protocol stream | Speaks LSP over stdin/stdout. Nothing else may be printed to stdout. |
| `ae version` | none | `ae <version> (<platform>, <arch>)` | One line. |
| `ae emit-c`, `emit-pure-c`, `emit-pure-mir`, `emit-tree`, `emit-cfg`, `emit-mir`, `emit-resolve`, `emit-types`, `emit-hir`, `emit-ast`, `emit-tokens` | `<file>` | the dump | Compiler-internal views. Their text is not a stable promise, but a dump never mixes in diagnostics. |

`ae --offline` (accepted by `check`, `build`, `run`, `test`) forbids the
resolver from touching the network; without it a path-only dependency graph
still never downloads anything.

## 4. `check --json`

One JSON array on stdout, one object per diagnostic, in source order:

```json
[{"file":"src/main.ae","line":3,"column":14,"message":"unknown variable 'x'",
  "byte_start":42,"byte_end":43,"code":"E0101","suggestions":[],"secondary":[]}]
```

- `file`, `line`, `column` are `null` when the diagnostic has no source
  position; `byte_start`/`byte_end` are `null` when the span is unknown, and
  are byte offsets into the file named by `file`.
- `code` is the stable diagnostic code (`E0101`) or `null`.
- `suggestions` is an array of strings; `secondary` is an array of
  `{"line","column","message"}` labels.
- Success prints exactly `[]`. The array always parses: one diagnostic is a
  one-element array, never a bare object.

## 5. `check --render`

Each diagnostic keeps its `ae: file:line:column: message` line and is followed
by the source line and a caret run under the primary span (ADR-0212's display
policy). Tabs in the source are reproduced so the caret stays under the right
character. A diagnostic without a drawable span prints alone rather than
inventing a snippet. Suggested fixes and secondary labels print under the
snippet, indented.

## 6. Timings

With `AE_TIMINGS=1`, commands that do measurable work add lines of the form

```
ae timing: <phase>_ms=<seconds*1000 with 3 decimals> (<key>=<value>, ...)
```

to stderr. Timing lines are informational: their phases and fields may change
between patch releases, and they never appear unless the variable is set.

## 7. Environment

| Variable | Effect |
| --- | --- |
| `AE_CACHE` | Overrides the cache root. |
| `AE_CACHE_LIMIT` | Byte budget for the frontend cache. |
| `AE_CC` | The C compiler used for the final link (`cc`, `gcc`, `clang` by default). |
| `AE_TIMINGS` | Enables the timing lines above. |
| `AE_ROUTE_REPORT` | Prints one line per function body the resolved route does not take (P1.1 coverage report). |
| `AE_ROUTE_REASONS` | Explains why a body was refused by the route. |
| `AE_DEBUG_MIR`, `AE_DEBUG_CFG`, `AE_DROP_STATS`, `AE_DROP_DEBUG` | Compiler-internal debugging aids; their output is not part of the contract. |

## 8. What 1.0 freezes

- The command names and their argument shapes in §3.
- The exit-status split `0` / `1` / `2` and the pass-through rule for `run` and
  `test`.
- The stream split: artifacts on stdout, toolchain talk on stderr.
- The diagnostic line shape, the JSON array shape, and the `ae: ` prefix.

Adding a command, a flag or a JSON field is allowed in a minor release;
removing or renaming one, changing an exit status, or moving a byte between
stdout and stderr is a breaking change and needs an edition.
