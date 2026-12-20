# ae

ae is an independently developed, experimental native programming language, currently
targeting Windows and Linux x86-64.

It aims to combine Go's compile speed with Rust's runtime performance and safety, while
keeping CPU, memory and disk footprint small. Safety and correctness are non-negotiable;
runtime cost, compile speed and binary size are optimized jointly against benchmark
budgets. A broad ecosystem is a long-term but secondary goal.

Status: **1.0.2 technology preview** (tagged 2026-12-02), not the final 1.0
compatibility promise. The language, standard-library, package-format and CLI
surfaces exist and are tested, but the user-visible 1.0 surface is still being
closed: generic containers, a single borrow-checker authority, a real
`std/alloc`, and the last inference/lifetime rules. The open gates are tracked in
[docs/stabilization/known-issues.md](docs/stabilization/known-issues.md) and
[docs/stabilization/breaking-changes.md](docs/stabilization/breaking-changes.md);
the `v1.0.x` tags are previews until those gates are green.
The AE-written parser, resolver, typechecker and MIR stages under `selfhost/`
are gated against the `tests/run` and `examples` corpus, with the per-stage
numbers and the `scripts/selfhost_check.py` driver in
[docs/bootstrap.md](docs/bootstrap.md).
It is not yet a
formally proven memory-safe language (no formal safety proof). Exact rules live
in the [language specification](spec/README.md); the intended promise is
[spec/stability.md](spec/stability.md) and
[ADR-0248](docs/adr/0248-1.0-scope-and-compatibility.md). The user-visible
breaking-change inventory is
[docs/stabilization/breaking-changes.md](docs/stabilization/breaking-changes.md).

Basic development level: green on Windows and Linux x86-64 — see
[docs/basic-development.md](docs/basic-development.md) for the capability
contract and its verification commands.

## What works

- **Core language**: functions, `let`/`var`, integers/`f64`/`bool`/`string`,
  checked arithmetic (overflow and division-by-zero trap with source location),
  `if`/`else`, `while`, `for i in a..b`, `break`/`continue`, `assert`.
- **Data**: fixed arrays and dynamic `vec`, both fully bounds-checked; structs;
  enums with exhaustive `match`; slices `&[T]` and `&mut [T]`.
- **Memory**: move semantics with deterministic deallocation; borrow checking for
  `&T`, `&vec`, `&string` and zero-copy string views; local partial field
  moves (including nested paths and return position) and owned vector-element
  moves with per-field release.
- **Abstraction**: modules (`use`/`pub`), monomorphized generics with constraints
  (`Add`/`Eq`/`Ord`/`Copy`), traits and impls with static dispatch, the
  advancing `Iterator` protocol behind `for`, `Option[T]` and `?` propagation,
  plus a family of recoverable `*Result` types.
- **Strings**: `split`/`join`/`lines`/`slice`/`find`/`trim`/`replace`/`repeat`/`contains`/
  `starts_with`/`ends_with`/`count_lines_with`, plus zero-copy `slice_view` and the
  zero-allocation streaming cursor `tokenize`.
- **Containers**: `Vec[T]`/`Map[K, V]` are the 1.0 spellings (types and `Vec[...]` literals);
  `Bytes` provides the byte-buffer surface and `std::fs` has `read_bytes`/`read_to_string`;
  the lowercase `vec[T]`/`map[K, V]` forms stay available in 0.x editions with a migration warning.
- **Concurrency**: `spawn`/`wait`, channels (bounded, rendezvous, `select`),
  `atomic` cells, shared boxes, mutexes with guards, `exec`/`task_spawn`/
  `task_yield`, scoped tasks and a worker pool.
- **Files, process, system**: `read_file`/`write_file` and recoverable `try_*`
  variants, path algebra, directory traversal, file metadata, `run_command`,
  `args`, stdin, `cwd`, environment variables, wall-clock time.
- **Networking**: native TCP (listen/accept/connect/send/recv, exact frames,
  deadlines, non-blocking readiness loops — Linux `epoll` and Windows
  `WSAEventSelect`-free `select` path — half-close, queued-byte query) and UDP
  datagrams, all over loopback with dotted-quad or DNS-v4 hosts.
- **C and Python interop**: `extern "C"` declarations, `#[no_mangle]` exports,
  `#[repr(C)]` layouts with compile-time `c_size_of`/`c_offset_of`, callbacks
  (`fn(..)` values crossing the C ABI), `ae build --shared` libraries callable
  from a C host, a Python `ctypes` strided-buffer bridge, and `ae bindgen` for a
  supported C header subset.
- **Toolchain**: `check`/`build`/`run`/`test`/`fmt`/`vet`/`clean`/`bench`/`publish`/`vendor`/`doc`/`lsp`,
  `emit-*` inspection dumps (including `emit-ast`/`emit-tokens`), editions (`0.1`,
  `0.2`, `2026`), `ae fix --migrate`, local-registry `ae publish`/dependency consumption,
  `ae release manifest/verify`, a query-engine rehearsal (`ae cache query`) and conformance/parity gates in CI.
  `#[stable]`/`#[unstable]` declaration attributes are accepted; unstable calls
  warn once without changing program output.
- **Standard library**: `std/core`, `std/alloc` and hosted `std/std` modules,
  including the `fs`/`path`/`time`/`process`/`io` surfaces, `Bytes`, `Instant`,
  `SystemTime`, `Set[T]`, the vector-backed `Deque[T]` helpers, the extended
  iterator adapters (`iter_enumerate`/`iter_fold`/`iter_collect`/`iter_zip`/
  `iter_chain`), the `Write`/`BufWriter` io surface, `Once`, the `Allocator`
  contract and a UTF-8 validator (`is_utf8`, `utf8_error_offset`);
  the self-hosting compiler records live in `selfhost/compiler` (outside the public std tree).
- **Text helpers**: `std/core/parse.ae` (`parse_float`/`parse_float_or`) and
  `std/core/fmt.ae` (alignment, zero padding, radix, fixed decimals, thousands
  separators, percentages) cover the formatting the language has no format
  string for; `std/core/ini.ae` parses sectioned `key=value` configuration
  with typed accessors and fallbacks.
- **Network application layer**: `std/net/http.ae` speaks HTTP/1.1 over the
  native TCP stack — request/response parsing with a lower-cased header map,
  Content-Length, chunked and connection-close framing, plus `get`/`post`/`request`
  and a server-side `read_request`/`respond` pair.
- **Coding agents**: `examples/agent_cli` is a complete runnable coding-agent
  package — 13-tool workspace toolbox (`read`/`write`/`edit`/`patch`/`grep`/
  `bash`/`list`/`undo` plus memory/plan/skills/TODO/git), approval rules,
  reversible edit checkpoints, resumable JSONL sessions, protocol-neutral
  OpenAI/Anthropic/Gemini streaming, message trimming, retry with
  `Retry-After`, stdio and Streamable HTTP MCP tool discovery, trace/event logs,
  OAuth credential refresh with 401 recovery, a custom system prompt, `/model`
  switching, `/history` session summaries and token/cost accounting. The agent standard library (`std/std/agent_*.ae`) plus the
  course in [docs/agent-sdk-guide.md](docs/agent-sdk-guide.md) build the rest.
- **Other**: JSON path queries, math built-ins (`sqrt`, `abs`, `floor`, `ceil`,
  `round`, `exp`, `log`, `sin`, `cos`, `pow`, `atan2`, `min`, `max`; `abs`,
  `min`, `max` also take `i64` arguments and return `i64`).

## Backends

Two C11 backends emit the same language semantics, alongside a standalone
WebAssembly 1.0 backend:

- the **pure-MIR backend** (the default for `build`/`run`/`test`, or
  `emit-pure-c` / `--pure`): a separate lowering with an independent C runtime.
  It is at output parity on the whole accepted corpus and the examples, and it
  is faster on recursion/index-heavy code (fib 1.7×, fannkuch 2.9×,
  spectralnorm 1.4× on the recorded host; see
  [the backend comparison](bench/reports/2026-11-27-pure-vs-legacy-windows.md));
- the **legacy MIR backend** (`--legacy` or `AE_BACKEND=legacy`): the
  rollback path;
- the **WebAssembly 1.0 backend** (`--target=wasm32` or `emit-wat`): a
  zero-dependency Pure-MIR to `.wasm`/WAT backend (`crates/ae-codegen-wasm`,
  `#![forbid(unsafe_code)]`) requiring no C compiler; see
  [the WebAssembly guide](docs/wasm.md).

## Usage

Exit codes are part of the interface: `0` success, `2` bad command line, `1` the
program or package was rejected (diagnostics, I/O), and a compiled program's own
`exit(n)` is passed through. Requires Rust and a C11 GCC (`AE_CC` to override).
Verified natively on Windows (MinGW) and Linux.

```sh
cargo test
cargo run -- check examples/hello.ae
cargo run -- check --json examples/hello.ae   # stdout is exactly a JSON array
cargo run -- run examples/hello.ae                           # pure-MIR C backend (default)
cargo run -- run examples/hello.ae --legacy                  # legacy MIR rollback
cargo run -- build examples/arithmetic.ae -o arithmetic.exe   # -O3 -s (add --debug for -O0)
cargo run -- build examples/arithmetic.ae -o arithmetic.exe --legacy
cargo run -- run examples/hello.ae --release                  # -O3 -s
cargo run -- test tests_demo/strings_test.ae
cargo run -- emit-c examples/hello.ae
cargo run -- emit-pure-c examples/hello.ae
cargo run -- emit-wat examples/arithmetic.ae
cargo run -- build examples/arithmetic.ae --target=wasm32 -o arithmetic.wasm
cargo run -- fmt examples/hello.ae
```

`build` and `run` default to the pure-MIR backend and share a
content-addressed cache (`AE_CACHE` overrides the location;
`cache dir|clear|stats` manages it). The generated C keeps only the runtime
functions the program reaches, so emitted size varies by program. Entries are
partitioned by backend, so `pure` and `legacy` coexist cleanly, and both
verify `ae.lock`; `--legacy` selects the legacy MIR rollback path, `--pure`
forces pure-MIR, and `AE_BACKEND=legacy` / `AE_BACKEND=pure` does the same
without a flag.

## Limitations

- No formal safety proof yet; the borrow checker is calibrated against the
  accepted corpus but a machine-checked model is future work.
- No async networking/reactor yet; `std/net` is the blocking TCP/UDP surface.
- Trait bounds and concrete calls use static dispatch; `dyn Trait` trait
  objects add checked dynamic dispatch through compiler-generated vtables
  (ADR-0263). Associated types, default bodies and `where` clauses are not
  implemented. Trait methods support `self`, `&self` and `&mut self`
  receivers.
- `Set[T]` and the vector-backed `Deque[T]` helpers are value-threaded: a
  generic struct field cannot yet own `vec[T]`, and `Set` elements ride the
  string-keyed map (i64 and string codecs only). The io writer surface has no
  stderr sink because the runtime exposes no stderr primitive.
- `std/std/sync` covers `Mutex[T]` and `Once`; there is no `RwLock` or
  condition variable because the runtime exposes no reader-count/wakeup
  primitive.
- `f64` has no implicit conversions; `Map` keys are currently string-oriented,
  so the stable map surface carries `i64`/`f64`/`string` values over string
  keys.
- Module interface hashes do not yet participate in cache invalidation.
- Performance is benchmarked, not claimed: `fib` pays for checked arithmetic
  that the comparison languages do not perform. Numbers and caveats live in
  [the backend comparison](bench/reports/2026-11-27-pure-vs-legacy-windows.md).

## Docs

- [Historical Prototype Notes](docs/current-language.md) · [Resource Model](docs/resource-model.md) · [WebAssembly Target](docs/wasm.md) · [Language Server](docs/lsp.md) · [Self-Hosted Bootstrap](docs/bootstrap.md)
- [Language Specification](spec/README.md) · [Compatibility Policy](docs/compatibility.md) · [1.0 Breaking Changes](docs/stabilization/breaking-changes.md) · [Unsafe Audit](docs/security/unsafe-audit.md)
- [Tutorial](docs/tutorial.md) · [Agent Lab](docs/agent-lab/README.md) · [0.x → 1.0 Migration Guide](docs/migration-0x-to-1.0.md) · [Conformance Registry](docs/conformance.md) · [Code Style](docs/code-style.md) · [Architecture Overview](docs/architecture/overview.md)
- [1.0.2 Release Notes](docs/releases/1.0.2.md) · [1.0.1 Release Notes](docs/releases/1.0.1.md) · [1.0.0 Release Notes](docs/releases/1.0.0.md) · [Release Train](docs/release-train.md) · [rc.2 Notes](docs/releases/1.0.0-rc.2.md) · [rc.1 Notes](docs/releases/1.0.0-rc.1.md)

## License

MIT, see [LICENSE](LICENSE).
