# Tutorial: from source to a 1.0 package

Status: applies to the `1.0.0-rc.1` compatibility candidate (2026-12-02). The
exact rules are in the [language specification](../spec/README.md); the
0.x-to-1.0 source changes belong to the
[migration guide](migration-0.x-to-1.0.md). Every complete `.ae` example below
was checked with `cargo run --locked -- check <file>`; programs that print
output were also run.

## 1. Build the compiler

From a checkout of this repository:

```sh
cargo build --release --locked
./target/release/ae version          # ae.exe on Windows
# ae 1.0.0-rc.1 (windows, x86-64)
```

`ae version --json` prints the stable object scripts should parse:
`{"name":"ae","version":"1.0.0-rc.1","target_os":"windows","target_arch":"x86_64"}`.
The build needs Rust and a C11 GCC (`AE_CC` selects a different compiler) and
is verified on Windows (MinGW) and Linux x86-64. In this repository,
`cargo run --locked -- <command>` is equivalent to `ae <command>`.

## 2. A first package

```sh
ae new hello
cd hello
ae run
```

`ae new` creates the package directory, `src/main.ae` and an `ae.toml` with
`edition = "2026"` and an `ae = "1.0.0"` floor. `src/main.ae` is a complete
program:

```ae
fn main() {
    print("Hello, ae!");
}
```

`ae run` builds and runs it, printing `Hello, ae!`. `ae init [directory]`
scaffolds an existing directory and leaves an existing `src/main.ae` untouched.

```sh
ae build -o hello.exe     # -O3 -s; add --debug for -O0
./hello.exe
ae fmt --check .          # ae fmt . rewrites to the canonical format
ae vet                    # fmt --check plus a full check pass
```

Tests live in `src/test.ae` and use the harness convention
`fn test_<name>() -> i64`; return `0` to pass.

```ae
fn test_hello() -> i64 {
    if len("Hello, ae!") != 10 { return 1; }
    return 0;
}
```

`ae test` prints `RUN test_hello`, `PASS test_hello`, `ok: 1 passed`. Exit codes
are part of the interface: `0` success, `2` command-line misuse, `1` a rejected
program or toolchain failure.

## 3. Language basics

`let` binds immutably, `var` mutably. A type annotation follows `:`; the scalar
types used here are `i64`, `f64`, `bool` and `String` (`string` is the same
type's byte-container spelling). Numeric conversions are never implicit:
`to_string`, `to_i64` and `to_f64` are explicit.
```ae
struct Point { x: i64, y: i64 }

enum Shape { Circle(i64), Rect(i64, i64) }

fn area(shape: Shape) -> i64 {
    match shape {
        Shape::Circle(r) => { return 3 * r * r; }
        Shape::Rect(w, h) => { return w * h; }
    }
}

fn main() {
    let name: String = "ae";
    var count: i64 = 3;
    let ratio: f64 = 1.5;
    let ready: bool = true;

    if ready && count > 0 { print(name + " " + to_string(count)); }
    while count > 0 { count = count - 1; }
    for i in 0..3 { print(i); }

    let origin = Point { x: 0, y: 0 };
    print(origin.x + origin.y);

    print(area(Shape::Circle(2)));
    print(area(Shape::Rect(3, 4)));

    var numbers: Vec[i64] = Vec[1, 2, 3];
    push(numbers, 4);
    var total = 0;
    for value in numbers { total = total + value; }
    print(total);

    var ages: Map[string, i64] = map_new();
    ages["ada"] = 36;
    match map_get(ages, "ada") {
        IntResult::Ok(age) => { print(age); }
        IntResult::Err(reason) => { print(reason); }
    }
    print(ratio);
}
````match` must cover every enum variant. `Vec[T]` is the growable vector and
`Map[K, V]` the string-keyed map; `push` mutates in place, `len` works on both,
and `map_get` returns a `Result` value rather than a sentinel. Edition 2026
requires the capitalized `Vec[...]`/`Map[K, V]` spellings.

`Option[T]` models absence, `Result[T, string]` a recoverable failure, and `?`
returns the failure variant to the caller. A function propagates one result
family, and `?` is not allowed in `main`.

```ae
fn double(text: &string) -> Result[i64, string] {
    let value = parse_int(text)?;
    return Result[i64, string]::Ok(value * 2);
}

fn first_word(text: &string) -> Option[string] {
    let words = split(text, " ");
    if len(words) == 0 { return Option[string]::None; }
    return Option[string]::Some(slice(words[0], 0, len(words[0])));
}

fn main() {
    match double("21") {
        Result::Ok(value) => { print(value); }
        Result::Err(reason) => { print(reason); }
    }
    match double("x") {
        Result::Ok(value) => { print(value); }
        Result::Err(reason) => { print(reason); }
    }
    match first_word("ae tutorial") {
        Option::Some(word) => { print(word); }
        Option::None => { print("no words"); }
    }
}
```

## 4. Ownership

- Assigning an owned value moves it; the source cannot be used again until it
  is re-initialized. `print`, `len` and `&value` borrow instead of moving.
- `&T` is a read-only borrow, `&mut T` an exclusive one; `&self` methods are
  auto-borrowed, `&mut self` methods can write the receiver.
- A local struct may move one owned field at a time, including a nested path;
  only that field is forfeited, disjoint `Copy` fields stay readable, and the
  rest releases once at scope exit. Moving out of a borrow or a `Drop` type is
  rejected.

```ae
struct Person { name: String, note: String, id: i64 }

fn rename(p: &mut Person, name: String) { p.name = name; }

fn label(p: &Person) -> String { return p.name + " #" + to_string(p.id); }

fn main() {
    var p = Person { name: "ada", note: "kept", id: 7 };
    print(label(&p));
    rename(&mut p, "grace");
    print(label(&p));

    let name = p.name;   // local partial move: only this field is forfeited
    print(name);
    print(p.id);         // a disjoint Copy field stays readable

    let note = p.note;   // the second owned field moves the same way
    print(note);
}
```

The `Iterator` protocol makes a user type a `for` source. `std/core/iter.ae`
declares `pub trait Iterator { fn next(&mut self) -> Option[i64]; }`; a concrete
impl desugars `for value in it` to repeated `next` calls.

```ae
use "std/core/iter.ae";

struct Countdown { at: i64 }

impl Iterator for Countdown {
    fn next(&mut self) -> Option[i64] {
        if self.at <= 0 { return Option[i64]::None; }
        self.at = self.at - 1;
        return Option[i64]::Some(self.at + 1);
    }
}

fn main() {
    var countdown = Countdown { at: 3 };
    for value in countdown { print(value); }
    print(countdown.at);
}
```

`use` paths are relative to the importing file. A `std/...` import additionally
falls back to the standard library that ships with the compiler (or the
directory named by `AE_STD`, which must contain `core/`), so a standalone
package can write `use "std/core/iter.ae";` without copying std files. The
repository layout also keeps `std/` at the checkout root for the examples.

## 5. Modules and packages

Each source file is a module. `pub` exports an item to importers; everything
else stays private. `src/math.ae`:

```ae
pub fn square(n: i64) -> i64 { return n * n; }
```

`src/main.ae` loads it by file-relative path:

```ae
use "math.ae";

fn main() {
    print(square(7));
}
```

A package declares its dependencies in `ae.toml`. Path dependencies are for
in-repo development; a registry dependency names a local registry directory or
a plain-HTTP static index and a version range:

```toml
[package]
name = "app"
version = "0.1.0"
edition = "2026"
ae = "1.0.0"
[dependencies]
calc = { path = "../calc" }
util = { registry = "../registry", version = "0.3" }
[dev-dependencies]
testkit = { path = "../testkit" }
```

An importer reaches a dependency's `src/lib.ae` with the alias:

```ae
use "@calc";

fn main() {
    print(add(20, 22));
}
```

`[dev-dependencies]` resolves only for `ae test`, so the import belongs in
`src/test.ae`; `ae run` and `ae build` reject it. `ae add <path>` and
`ae remove <name>` edit the manifest, `ae deps` prints the graph, and
`ae update` resolves it and writes `ae.lock` (shape shown; the digests are real
SHA-256 values):

```text
ae-lock-v1
manifest <sha256> "../calc/ae.toml"
manifest <sha256> "ae.toml"
source <sha256> "src/main.ae"
```

Commit `ae.toml` and `ae.lock` together. `ae build` verifies every digest before
compiling; a stale or corrupt lock fails closed. Once resolved online,
`ae check|build|run|test --offline` opens no network connection: locked archives
come from the verified cache, while an unlocked HTTP registry fails with an
actionable message. A local directory registry stays usable offline.
`ae vendor [project] [--dir <vendor>]` copies local path dependencies (and local
registry archives) into a vendor directory for a source drop.

## 6. Concurrency and C interop

`spawn` starts a closure on a new thread and `wait` joins it. Channels are
typed by their first use; `chan_new(0)` is a rendezvous channel.

```ae
fn main() {
    let channel = chan_new(0);
    let worker = spawn(|| -> bool { return chan_send(channel, 21); });
    let value = chan_recv(channel);
    print(value * 2);
    print(wait(worker));
}
```

This runs on the native thread runtime on Windows and Linux x86-64 and assumes
a hosted target with OS threads.

C interop is explicit. `extern "C"` declarations call C, and
`#[no_mangle] extern "C"` definitions are callable from C. This complete
program exports a function and still runs as a normal executable:

```ae
#[no_mangle]
extern "C" fn ae_tutorial_add(a: i64, b: i64) -> i64 {
    return a + b;
}

fn main() {
    print(ae_tutorial_add(20, 22));
}
```

```sh
ae build c_export.ae --shared -o libae_tutorial.dll     # .so on Linux
```

A C host declares the same prototype and links the library:

```c
#include <stdio.h>

long long ae_tutorial_add(long long, long long);

int main(void) {
    printf("%lld\n", ae_tutorial_add(20, 22));
    return 0;
}
```

```sh
gcc host.c -L. -lae_tutorial -o host.exe && ./host.exe
```

Platform assumptions: the library suffix and link flags follow the host C
toolchain (`.dll`/`.so`), and the C compiler must match `AE_CC`. To call C
instead, declare `extern "C" fn myapp_helper(value: i64) -> i64;` and call it
inside `unsafe { ... }`; the symbol must be linked and its signature must match
the C prototype. Structs crossing the boundary need `#[repr(C)]`, and
`c_size_of[T]()`/`c_offset_of[T]("field")` pin the layout. Avoid names already
used by the C runtime (the generated runtime uses `ae_` names).

## 7. Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| A diagnostic is missing or you need machine output | Diagnostics go to stderr; `check --json` writes an array to stdout and `check --render` adds a source snippet | Use `ae check --json` for tools, `ae check --render` for a pointed-at token, and `ae explain E0203` (any code from a diagnostic) for the rule |
| A rebuild behaves like stale code | The content-addressed cache holds an old entry | `ae clean` clears it; `AE_CACHE=<dir>` isolates a cache; `ae cache stats` inspects it |
| `C compiler failed` or a conflicting C type | No C11 compiler, wrong `AE_CC`, or an `extern "C"` name collides with a libc/runtime symbol | Install GCC, set `AE_CC`, and prefix exported symbols (`myapp_...`) |
| `invalid lockfile header (expected ae-lock-v1)` | Pre-v1, stale or corrupt `ae.lock` | Run `ae update` online |
| `offline mode: registry '<url>' is not cached; run ae update without --offline` | An unlocked HTTP registry with `--offline` | Run `ae update` once online, then rebuild offline |
| `the lowercase 'vec' spelling is not available in edition 2026` (same for `map`) | Edition 2026 source still uses 0.x spellings | Write `Vec[T]`/`Map[K, V]`, or run `ae fix --migrate <package>` |
| `unknown package dependency 'testkit'` | `src/main.ae` imports a `[dev-dependencies]` entry | Move the import to `src/test.ae`, or declare it in `[dependencies]` |

For the complete rule set read the [language specification](../spec/README.md),
the [CLI contract](../spec/cli.md), the [manifest](../spec/manifest.md) and
[lockfile](../spec/lockfile.md) chapters, and the
[1.0 breaking-change inventory](stabilization/breaking-changes.md).
