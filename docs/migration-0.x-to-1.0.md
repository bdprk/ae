# Migrating an ae 0.x package to 1.0

Status: applies to the `1.0.0-rc.1` compatibility candidate (2026-12-02). The
frozen surface is [spec/stability.md](../spec/stability.md); the scope decision
is [ADR-0248](adr/0248-1.0-scope-and-compatibility.md); the item-by-item
inventory is [breaking-changes.md](stabilization/breaking-changes.md). This
guide is the practical path from an `edition = "0.1"` or `"0.2"` package to
`edition = "2026"`.

1.0 does not require a rewrite. The 0.1 and 0.2 editions remain accepted and
keep the lowercase container spellings, with a deprecation warning. Edition
2026 is opt-in per package; `ae new` and `ae init` scaffold new packages with
it. A 2026 package may consume a 0.x dependency: every source file is parsed
under its own package's edition.

## The short version

```sh
ae version --json
ae fix --migrate path/to/package
ae check path/to/package
```

If the package has `src/test.ae`, also run `ae test path/to/package`. Then
review the diff, commit, and run the package the way you normally do.

## What changes

| Surface | 0.x | 1.0 / edition 2026 | Source edit? |
|---|---|---|---|
| Container spelling | `vec[T]`, `map[K, V]` and `vec[...]` accepted | `Vec[T]`, `Map[K, V]` and `Vec[...]` required | Yes; `ae fix --migrate` does it |
| Edition | optional, defaults to `0.1` | explicit `edition = "2026"` for new code | Yes, one manifest line |
| `String` / `Bytes` | `string` is the byte container; `Bytes` is not a separate type | `String` is the text spelling; `Bytes` is a nominal struct; `fs` has a byte/text read surface | Only at byte/text boundaries |
| Local partial moves | moving a field out of a local struct is rejected | one owned field at a time, including nested paths and `return` | No; additive |
| `Iterator` | `for` over ranges, vectors, arrays and slices | the `Iterator` trait and `for` desugaring; the inherent `next_value` surface stays | Only custom iterator types |
| `ae.toml` | `[dev-dependencies]` reserved | read for `ae test` only | Add the table when needed |
| Lockfile | pre-v1 locks | `ae-lock-v1`; verified cache and `--offline` | Run `ae update` |
| CLI | human-readable `ae version` | stable `ae version --json`; frozen exit codes | Scripts only |

## Edition 2026 and the container spelling

`package.edition` accepts `0.1`, `0.2` and `2026`. Omitting it means `0.1`.
Edition 2026 is the 1.0 grammar: it rejects the lowercase `vec` and `map[...]`
tokens and accepts `Vec[T]`, `Map[K, V]` and `Vec[...]` literals. A 0.x package
still accepts both spellings and prints one warning per source file:

```text
ae: warning: src/main.ae: lowercase container spellings are deprecated; use Vec[T]/Map[K, V] and edition 2026
```

`ae fix --migrate` has two forms:

- `ae fix --migrate <package-dir|ae.toml>` rewrites every `.ae` file under
  `src/`, pins `edition = "2026"` in `[package]`, and reports how many files
  changed. It does not migrate dependencies or files outside `src/`; run it
  once per package.
- `ae fix --migrate <file.ae>` rewrites that file only and adds the `use`
  headers for builtins that moved to a std module (`cancel_*` and `timer_*`).
  It does not change a manifest.

The rewrite is token-based and idempotent. `vec` becomes `Vec`; `map` becomes
`Map` only when the brackets contain a top-level comma, so a variable named
`map` and an index expression such as `map[0]` are left alone. A second run
reports `no changes`.

### Before and after

Before, an edition 0.2 package:

```toml
[package]
name = "wordcount"
version = "0.1.0"
edition = "0.2"
ae = "1.0.0"
```

```ae
fn total(items: &vec[i64]) -> i64 {
    var sum = 0;
    for item in items {
        sum += item;
    }
    return sum;
}

fn main() {
    var numbers: vec[i64] = vec[1, 2, 3];
    var counts: map[string, i64] = map_new();
    counts["a"] = total(&numbers);
    print(len(counts));
}
```

Run the migration:

```sh
ae fix --migrate wordcount
```

```text
migrated 1 of 1 file(s) to edition 2026 in wordcount
```

After, the manifest and source are:

```toml
[package]
name = "wordcount"
version = "0.1.0"
edition = "2026"
ae = "1.0.0"
```

```ae
fn total(items: &Vec[i64]) -> i64 {
    var sum = 0;
    for item in items {
        sum += item;
    }
    return sum;
}

fn main() {
    var numbers: Vec[i64] = Vec[1, 2, 3];
    var counts: Map[string, i64] = map_new();
    counts["a"] = total(&numbers);
    print(len(counts));
}
```

A second run is a no-op:

```sh
ae fix --migrate wordcount
```

```text
no changes wordcount (1 file(s), edition 2026)
```

`ae fix --migrate` pins the edition but leaves `package.ae` alone. If the
package now relies on a 1.0 feature, raise the floor explicitly, for example
`ae = "1.0.0"`; an installed toolchain newer than the floor is accepted.

## `String`, `string`, `Bytes` and file reads

`string` is the language's byte container and `String` is its text spelling;
the two names denote the same type, so an existing `string` annotation keeps
compiling. `Bytes` is a nominal struct in `std/alloc/bytes.ae` over
`Vec[u8]`. It is distinct from `String` and from a bare `Vec[u8]`; text and
bytes cross only through the explicit conversion surface:

```ae
// fragment: import std/alloc/bytes.ae in the file
let text: String = "héllo";
let buffer: Bytes = bytes_from_text(text);
print(bytes_length(&buffer));
match bytes_to_string(buffer) {
    ReadResult::Ok(value) => { print(value); }
    ReadResult::Err(reason) => { print(reason); }
}
```

The `fs` module (`std/std/fs.ae`) is the named file API. Its read calls are:

| Call | Returns | Use |
|---|---|---|
| `read_to_string(path)` | `ReadResult` | Text; fails with `Err("invalid UTF-8")` when the bytes are not valid UTF-8 |
| `read(path)` | `ByteReadResult` | The whole file as `Bytes` |
| `read_bytes(path, offset, max_bytes)` | `BytesResult` | A byte window as the builtin `Vec[i64]` shape |
| `read_bytes_value(path, offset, max_bytes)` | `ByteReadResult` | A byte window as an owned `Bytes` |
| `read_file(path)` / `try_read_file(path)` | `string` / `ReadResult` | Legacy builtins; no UTF-8 validation |

The migration decision is semantic, not syntactic: a caller that treats the
contents as text should use `read_to_string`; a caller that treats them as
bytes should use `read` or `read_bytes` and validate with `bytes_is_utf8` or
`bytes_to_string`. `ae fix --migrate` does not rewrite `read_file` calls.

```ae
// fragment: import std/std/fs.ae in the file
match read_to_string(path) {
    ReadResult::Ok(text) => { print(text); }
    ReadResult::Err(reason) => { print(reason); }
}
```

## Local partial moves

Moving a field out of a local struct is additive in 1.0: code that 0.x
rejected now compiles, and no source change is required. The 1.0 rule applies
to a local struct with no `Drop` implementation. One owned field may move at a
time, including a nested field path (`a.b.field`) and a `return` position.
Only that field is forfeited; disjoint `Copy` fields stay readable and the
remaining owned fields release exactly once at scope exit.

```ae
struct Person {
    name: string,
    note: string,
    id: i64,
}

fn main() {
    let p = Person { name: "ada", note: "kept", id: 7 };
    let name = p.name;
    print(name);
    print(p.id);
}
```

A local vector permits moving one owned element. The vector keeps its length
and its other elements; the moved slot is zeroed so the vector's release does
not double-free it.

```ae
fn main() {
    var v = strvec_new();
    push(v, "a");
    push(v, "b");
    let first = v[0];
    print(first);
    print(v[1]);
    print(len(v));
}
```

The following remain rejected, and these rejections are part of the 1.0 rule:

- moving a field out of a borrowed or `&mut` receiver;
- moving a field of a struct with a `Drop` implementation;
- moving an element through an unproven dynamic index, or reading a vector
  element through a dynamic index after another element move;
- moving the whole source while one of its fields is moved;
- reading or moving an already moved field or slot.

## The `Iterator` protocol

`std/core/iter.ae` defines the advancing protocol:

```ae
// fragment: declaration excerpt from std/core/iter.ae
pub trait Iterator {
    fn next(&mut self) -> Option[i64];
}
```

`Range` implements it. `for x in iterator` over any concrete `impl Iterator`
desugars to repeated `Iterator::next(&mut iterator)` calls, including a
`&mut T` parameter in a bounded generic body. The inherent `Range` convenience
surface (`next_value`, `remaining`, `collect_remaining`) delegates to the same
cursor and keeps working. Vector, array, slice and token `for` forms keep
their existing statement lowering.

Only custom iterator types need an edit. Implement the trait with a `&mut
self` receiver:

```ae
// fragment: import std/core/iter.ae; the path is relative to the source file
struct Countdown {
    at: i64,
}

impl Iterator for Countdown {
    fn next(&mut self) -> Option[i64] {
        if self.at <= 0 {
            return Option[i64]::None;
        }
        self.at = self.at - 1;
        return Option[i64]::Some(self.at + 1);
    }
}

fn main() {
    var countdown = Countdown { at: 3 };
    for value in countdown {
        print(value);
    }
}
```

The old by-value trait-method spelling (`fn next(it: T)`) is gone from the
stdlib; a user trait that deliberately declares a positional receiver keeps
working. `dyn Iterator`, trait-object iterators and arbitrary adapter
chaining are additive 1.x work; there is no `.iter()`/`.collect()` chain in
1.0.

## `ae.toml`, the lockfile and offline builds

`ae.toml` v1 reads `[package]`, `[dependencies]`, `[dev-dependencies]` and
`[target.<selector>]`. A minimal migrated manifest:

```toml
[package]
name = "app"
version = "0.1.0"
edition = "2026"
ae = "1.0.0"

[dependencies]
calc = { path = "../calc" }

[dev-dependencies]
testkit = { path = "../testkit" }
```

`[dev-dependencies]` is test-only. Entries have the same shape and rules as
`[dependencies]`; only the root package's dev-dependencies are read, and only
`ae test` resolves them. `ae check`, `ae build` and `ae run` ignore the table,
so `src/main.ae` importing a dev-dependency fails with
`unknown package dependency '<alias>'`. Put that import in `src/test.ae`
instead, or declare the dependency in `[dependencies]`.

`ae update` writes `ae.lock`. Version 1 starts with `ae-lock-v1` and records
`archive`, `manifest` and `source` lines with SHA-256 digests:

```text
ae-lock-v1
archive util 0.3.0 <sha256> util-0.3.0.aepkg
manifest <sha256> "ae.toml"
source <sha256> "src/main.ae"
```

Commit the lock with the manifest for applications and libraries. `ae build`
verifies every hash before compiling; a pre-v1 or corrupt lock fails with
`invalid lockfile header (expected ae-lock-v1)`, which `ae update` regenerates.
A dependency-free project needs no lock; a build with local dependencies
requires a current one.

`--offline` is accepted by `check`, `build`, `run` and `test`. In that mode the
command opens no network connection:

- a locked build reads only the verified cache (the archive SHA-256 is checked
  before extraction);
- a missing or tampered pinned archive fails closed;
- an unlocked `http://` registry dependency fails with `offline mode: registry
  '<url>' is not cached; run ae update without --offline`;
- a local directory registry stays usable because it is read from disk.

Run `ae update` once online, then the offline commands are self-contained:

```sh
ae update app
ae build app --offline -o app.exe
ae test app --offline
```

## CLI and version

The stable commands, exit codes and stdout/stderr contract are frozen by
[spec/cli.md](../spec/cli.md). `ae version` prints a human line; `ae version
--json` prints the stable object. On this tree (Windows x86-64 shown; the
host fields follow the platform):

```sh
ae version
```

```text
ae 1.0.0-rc.1 (windows, x86-64)
```

```sh
ae version --json
```

```text
{"name":"ae","version":"1.0.0-rc.1","target_os":"windows","target_arch":"x86_64"}
```

The JSON keys `name`, `version`, `target_os` and `target_arch` are stable;
the values describe the host and the installed toolchain. Parse the JSON
object in scripts, not the human line.

| Exit code | Meaning |
|---|---|
| `0` | Success |
| `1` | A user program failed to compile/run, or a check found a diagnostic |
| `2` | Usage error: unknown command, wrong flags, malformed invocation |

`check --json` writes its diagnostic array to stdout and is the exception to
the "diagnostics go to stderr" rule. `emit-*`, `bindgen`, `release` and
`explain` are tooling surfaces outside the 1.0 language promise.

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| `the lowercase 'vec' spelling is not available in edition 2026; write Vec[T] / Vec[...] (run ae fix --migrate ...)` | Edition 2026 source still uses `vec` | Run `ae fix --migrate <package>`, or hand-edit to `Vec[...]` |
| `the lowercase 'map' spelling is not available in edition 2026; write Map[K, V] ...` | Edition 2026 source still uses `map[K, V]` | Same; a variable named `map` and `map[0]` are not type spellings and stay valid |
| `package.edition is not supported; this toolchain accepts: 0.1, 0.2, 2026` | Typo or a future edition | Use one of the three supported values |
| `unknown package dependency 'testkit'` | `src/main.ae` imports a `[dev-dependencies]` entry | Move the import to `src/test.ae`, or declare it in `[dependencies]` |
| `invalid lockfile header (expected ae-lock-v1)` | Pre-v1, stale or corrupt `ae.lock` | Run `ae update` online |
| `offline mode: registry '<url>' is not cached; run ae update without --offline` | Unlocked `http://` registry with `--offline` | Run `ae update` once online, then rebuild offline |
| `cannot move a field out of a struct with a Drop impl` | Partial move from a `Drop` type | Keep the field in place or move the whole value |
| `cannot move a field out of a struct: a borrow cannot transfer ownership` | Partial move from `&T` | Take ownership, or copy the value you need |
| `cannot use field 'name' because it was moved` | Reading an already moved field | Read before moving, or restructure the ownership |
| `cannot use a vector element because it was moved` | Reading a moved `v[i]` slot | Read the value before the move, or read a disjoint element |
| `cannot move a vector element through a dynamic index after another element move` | Dynamic index cannot be proven distinct | Move elements in a fixed order, or restructure |
| `the annotation says Vec[u8], but the initializer is Bytes` / `the annotation says string, but the initializer is Bytes` | Mixing `Bytes` with `Vec[u8]` or `String` | Convert explicitly with `bytes_to_string`, `bytes_from_text` or `bytes_from_i64_vec` |
| `ReadResult::Err("invalid UTF-8")` from `read_to_string` | The file is not valid UTF-8 | Use `read`/`read_bytes` and validate with `bytes_is_utf8` or `bytes_to_string` |
| `for-in needs a bare vec, slice or array variable or an int range (start..end)` | A custom loop source has no `Iterator` impl | Implement `Iterator::next(&mut self) -> Option[i64]` |
| `expected a [dev-dependencies] table` | The `[dev-dependencies]` key itself is not a table (reported when `ae test` reads the manifest) | Use a `[dev-dependencies]` table header |
| `dependency resolution for '<alias>' requires a nonempty path table` | A dev-dependency entry is not a `{ path = ... }` or `{ registry = ..., version = ... }` table | Use a table entry such as `alias = { path = "../alias" }` |
| `multiple active declarations for dependency '<alias>'` | Conflicting duplicate aliases | Make the declarations byte-identical or rename one |

## What is not in 1.0

These are additive 1.x work and are not migration failures:

- `dyn Iterator` and trait-object iterators, plus arbitrary adapter chaining;
- arbitrary owned payloads for `Chan[T]`, `Arc[T]` and `Mutex[T]`, and explicit
  `Send`/`Sync` bounds;
- a separately named validated-string type beyond `String`/`Bytes`;
- HTTPS/TLS, proxies, signing, yanking and git registries.

The 1.0 tag also depends on the release-train gates (the 0.9.x rehearsal, the
six-week observation window and the tag-time checks) described in
[release-train.md](release-train.md) and the candidate notes in
[releases/1.0.0-rc.1.md](releases/1.0.0-rc.1.md). This guide describes the
candidate surface; it does not claim those gates have passed.
