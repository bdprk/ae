# ADR-249: `Bytes` for binary data; `string` stays a byte container

- Status: Implemented (both halves: ADR-0253 landed the type and the byte bridge, ADR-0256 the validating file entry points)
- Date: 2026-11-30
- Associated Milestone: M3.1.05 (P4.3), roadmap D2

## Context

`string` currently carries both text and binary. It is an owned buffer with a
byte length; its character-level operations (`slice`, `slice_view`, `utf8_len`,
`utf8_prefix`, `split`, `lines`, `trim`) refuse to split a UTF-8 character and
trap with `string index splits a UTF-8 character`, but the bytes themselves are
never validated (ADR-0244): `try_read_file` returns whatever was on disk,
including `a\0b\0c`, and a program is expected to round-trip that byte-exactly.

That was the right call for a first implementation and the wrong promise for
1.0: after 1.0 the meaning of `string` cannot change, and "one type for both
jobs" is exactly the confusion the roadmap's D2 wanted to end. But D2's one-line
form — "`String` guarantees UTF-8" — would require a tagged representation and
would reject every program that deliberately holds binary in a `string`,
including the toolchain's own fixtures.

## Options

| Option | Pros | Cons | Resource Cost (Compile/Runtime/Memory/Disk) |
|---|---|---|---|
| A. Keep `string` as-is, no new type | No work | Binary and text stay one type forever; every later "is this valid text?" helper is advisory | None |
| B. Retag `string` as guaranteed UTF-8, add `Bytes` for binary | Cleanest type story | Rejects programs that store binary today (fixtures, `a\0b\0c`); needs a representation change and a `try_read_file`-returning-`Bytes` migration in one edition; large | Representation change touches every string literal, field layout and FFI edge |
| C. Add `Bytes` as a new nominal type; freeze `string`'s current meaning; checked text enters through a validating constructor | Ends the type confusion where new code needs it; no existing program changes; `string` cannot tighten later, which is a promise the toolchain can keep | Two types to document; `string` stays "bytes that text ops validate" | `Bytes` is an owned byte buffer sharing the string runtime; new module, no layout change to `string` |

## Decision

**Option C.**

1. `Bytes` is a nominal owned byte buffer (a `vec[u8]`-shaped value with its own
   name and its own release), with `bytes_new`/`bytes_from_string`/`bytes_len`/
   `bytes_get`/`bytes_slice`/`bytes_to_string` in `std/bytes.ae`. `bytes_to_string`
   validates UTF-8 and returns a `ReadResult`-style answer; `bytes_from_string`
   always succeeds.
2. `string` keeps exactly today's meaning: a byte container whose character-level
   operations enforce UTF-8. **The 1.0 promise is that this never tightens** — a
   program that stores arbitrary bytes in a `string` compiles in 1.x.
3. File I/O splits by intent: `try_read_bytes(path) -> ReadResult[Bytes]` is the
   binary entry point; `try_read_text(path)` is the validating one (invalid UTF-8
   is an `Err` value, not a trap). `try_read_file` keeps its signature for
   compatibility and is deprecated in favour of the pair.
4. If a future edition retags `string` to guaranteed UTF-8, that edition carries
   the migration and `ae fix --migrate` rewrites the binary holders. It is not a
   1.x change.

## Evidence

- `docs/stabilization/breaking-changes.md` §2.2 records the inventory entry and
  the corpus count (0 files change; the type is additive).
- `tests/execution.rs::hosted_files_preserve_bytes_and_processes_recover_status`
  pins `a\0b\0c` round-tripping, which is the behaviour clause 2 promises.
- `spec/types.md` gains the `Bytes` section and the `string` invariant statement;
  `spec/stdlib.md` lists `std/bytes.ae` when it lands (line D, slice `S4.2-B`).

## Consequences

- **Claims inventory.** The claim "AE has one text type" becomes "AE separates
  binary (`Bytes`) from text (`string` plus checked constructors)". The claim
  "`String` is guaranteed UTF-8" is withdrawn from 1.0 and replaced by clause 2.
- **Migration.** Additive: no existing call site changes. `try_read_file` users
  are warned once per build (deprecation warning) and move at their pace.
- **Risk.** Two similar types invite the question "which one is a string?" The
  answer is written down: `string` is what the language's text syntax produces
  (`"…"`, interpolation, `+`), `Bytes` is what byte I/O produces. Conversion is
  explicit in both directions.
- **Revisit criteria.** Reopen if a tagged `string` becomes cheap enough to carry
  the migration, or if the `Bytes` surface ends up duplicating `std/alloc/vec.ae`
  without adding a guarantee — in that case `Bytes` becomes a type alias and this
  ADR is superseded.
