# Historical Bug-to-Property-Test Ledger

Generated from 207 historical `fix` commits in git history. Every category maps to deterministic property tests in `tests/bug_properties.rs`.

| Category | Commit Count | Property Test Family |
|---|---:|---|
| CLI / LSP / Package / Infra | 45 | `tests/bug_properties.rs` |
| Concurrency / Runtime | 20 | `tests/bug_properties.rs` |
| Lexer / Parser / Diagnostics | 39 | `tests/bug_properties.rs` |
| MIR / Codegen / Interp Parity | 33 | `tests/bug_properties.rs` |
| Types / Ownership / Borrow | 26 | `tests/bug_properties.rs` |
| UTF-8 / Text / Stdlib | 44 | `tests/bug_properties.rs` |

## CLI / LSP / Package / Infra (45)

- `f119dfc7 fix(resolve): resolve std/ imports like the compiler loader`
- `f8b9136f fix(cli): treat an empty test suite as a green zero-test run`
- `c058c11d fix(ae-lsp): locate the LSP binary when CARGO_BIN_EXE is absent`
- `44563319 fix(cli): vet compile-checks the package test suite`
- `adb3b4b4 fix(cli): treat a single non-path ae test argument as the filter`
- `a7769f50 fix(cli/compiler): raise basic development usability`
- `faa9202f fix(package): make --offline exact and fail closed on network registries`
- `d203e2c1 fix(test): avoid the reserved bytes name in the fs read fixture`
- `775a9926 fix(semantics): trap out-of-range shifts; freeze semantics with C011-C013 (S1.C)`
- `5a631208 fix(checklist): refresh generated checklist to the 590-file corpus (M7.2.01)`
- `62b11836 fix(frontend): reject moving an owned field into an enum payload`
- `56be8be5 fix(net): initialize the deadline base defensively`
- `46b87d92 fix(net): only the target fd's readiness counts in the epoll wait`
- `d6bcd6f9 fix(m4.4): declare the POSIX reentrant resolver under strict C11`
- `08ec8c3b fix(m4.4): include sys/time.h for the POSIX receive timeout`
- `132871d9 fix(p3.4): bare method-call statements enter the body route`
- `305f3c2d fix(p4.2): file_reader_try_read compiles and the cursor advances`
- `b0cec9e0 fix(p32): bind match payloads as views and make to_i64 fallible`
- `8c97cdb3 fix(ci): keep the exe suffix on the windows release asset (#8)`
- `75a756c4 fix(p32): carry array element ids and enum layouts on the body`
- `b9d4f5df fix: the frontend and executable caches key on the route mode`
- `7bf1f885 fix: match payload bindings carry their name range (P1.4 prep)`
- `023af60d fix: '[' continues a postfix chain after a field, not only a name`
- `cd69cb4f fix: cached executables keep their executable bit on Unix`
- `33c3389a feat: chained method-call receivers on the resolved route (P1.1)`
- `69046d87 fix: frontend cache hits refresh the used marker so LRU keeps hot entries`
- `ffff860f fix: read Cargo metadata independently of Windows code page`
- `95a67211 fix: preserve resolver snapshot byte offsets on Windows`
- `2b55c334 fix: stop building the old name inside example programs`
- `026f7b0d fix: render closed module import cycles`
- `1fc74f16 fix: classify environmental fuzz failures separately and retry once`
- `ee5d030b fix: keep shell scripts LF and add campaign supervisor`
- `a056b60f fix: capture scope exit values before destructor calls`
- `d2c0ca45 fix: check public visibility inside callback signatures`
- `9cafb5cd fix: use exported C symbols for safe AE callbacks`
- `61855178 fix: keep C layout structs free of custom destructors`
- `cb1768bc fix: evaluate field replacements before releasing old values`
- `db49afae fix: track both sides of indexed access`
- `f1bf217a fix: track pointer offset operand effects`
- `2dbf0ed7 fix: validate resolved C-layout fields`
- `577b12dc fix: reject empty C-layout structs`
- `0b74a785 fix: permit nested C-layout structs`
- `cfa57641 fix(unsafe): W0702 consults the extern/unsafe-fn registries by id — a call to either is what the block legalizes`
- `5932728f fix(ownership): a field write consumes its right side at every level`
- `259b8266 bench: validate timed run output and harden peak memory measurement`

## Concurrency / Runtime (20)

- `41c8e490 fix(release): run the ae CLI explicitly in the version check`
- `6a99ca24 fix(concurrency): select wakes on a generation handshake, not per-arm waits`
- `fbb54dc2 fix(frontend): resolve package edition from the canonical import path`
- `8ec9b3c3 fix(resolve): classify Chan/Arc/Mutex spellings (S1.B/B7)`
- `1cf7a8e7 fix(net): per-thread epoll instance and deadline-aware fd filtering`
- `29388345 fix(runtime): drive-letter path parents are platform-independent`
- `bef4901f fix(win32): parse the dllimport attribute in the runtime audit`
- `76de79c3 fix(win32): match the dllimport declarations the argv runtime redeclares`
- `18f6e839 docs: finalize the scalar-cast verification evidence (P2.1)`
- `8afb19f9 docs: record the dual-platform width-migration verification (P2.1)`
- `8ed158e1 fix: reset per-compilation registries between programs (P0.2)`
- `13170e46 fix: verify ledger changes at the claimed revision`
- `67202179 fix: refresh the generated-C expectations for the shorter literals`
- `72d65600 fix: cell_* builtin calls participate in infix expressions`
- `c9dbb105 fix: align missing declaration body delimiters`
- `d004e8c9 fix: recover declarations after malformed import headers`
- `caa86fb6 fix: keep token cursor position local to each loop`
- `09e8c6fb fix: track compound expression source operands`
- `0a73e7ba fix(fuzz): per-seed temp cleanup + OSError resilience in run_seed — duration mode accumulated ~10G of seed dirs per hour and a 16G root disk died mid-drain (evaluate-2 seeds 274651-274660, Errno 28); ENOSPC now fails one seed instead of the whole segment`
- `c16f390d fix(fuzz): a runtime trap is agreement — all four modes must trap identically (seed 1762)`

## Lexer / Parser / Diagnostics (39)

- `e2a910bf fix(compiler): write_file failure carries the call site span`
- `d9ebaca3 fix(pure-mir): read_file traps carry the call site span`
- `b25b00cc fix(parser): reject infinitely sized recursive types (E0303)`
- `10d2c943 fix(diagnostics): finish stable-code coverage for semantic errors`
- `e9db65e6 fix(diagnostics): assign E0106 to borrow-form and field-move restrictions`
- `2a72874a fix(diagnostics): assign E0702 to pointer and C-ABI contract errors`
- `1f9f9f02 fix(diagnostics): assign E0209 to binding type and form errors`
- `028d9900 fix(diagnostics): assign E0208 to cast and literal range errors`
- `536cf5d2 fix(diagnostics): assign E0501 to closure and function-value errors`
- `3bd9c500 fix(diagnostics): assign E0401 to match and pattern errors`
- `4d0d1cb1 fix(diagnostics): assign E0302 to Copy and Drop contract errors`
- `5d4870e6 fix(diagnostics): assign E0301 to method and trait resolution errors`
- `d090bcae fix(diagnostics): assign E0601 to concurrency handle misuse`
- `5a579b05 fix(diagnostics): code the remaining borrow and partial-move rejections`
- `d5691686 fix(diagnostics): assign E0105 to view-conflict rejections`
- `8ca101eb fix(parser): accept struct type arguments in generic enum constructors`
- `e066bc30 fix(parser): resolve recursive enum names and tag the enum layout`
- `d789f5b1 fix(parser): route enum-typed struct fields and field matches`
- `50525ab4 fix(codegen-wasm): name unsupported intrinsics in call diagnostics`
- `0edfe6d5 fix(ownership): initialize the partial-move set in the generic impl parsers`
- `c73494ec fix(selfhost): keep the first function-body error in the AE parser`
- `e5f9e213 fix(frontend): argument diagnostics name user structs`
- `9d5b4f5f fix(fmt): the formatter lexes the pointer, attribute and compound surface`
- `5ea2c71a fix: the resolved lowering reports diagnostics for shapes a permissive scan admits`
- `1d48a2bf fix: a field read on an unmarked base is a diagnostic, not a panic`
- `f0ad76a4 fix: turn two lowering panics into diagnostics found by the 50k gate (P0.4)`
- `002a10a4 fix: diagnose invalid resolved struct field values`
- `f3affb2e fix: bound shared statement parser recursion`
- `97478a5b fix(lsp): publish compiler diagnostics with stable codes and exact spans`
- `fad79fa3 fix: align declaration identifier diagnostics`
- `1dbdf323 fix: align typed binding diagnostics during declaration recovery`
- `9a61b241 fix: align extern terminator diagnostics`
- `65eb189c fix: align missing return arrow diagnostics`
- `de7f2f83 fix: require matching diagnostics before declaration recovery`
- `97ab488d fix: align function delimiter recovery diagnostics`
- `334504cc fix: recover declarations after lexical errors`
- `2864900a fix: enforce return annotations in declaration syntax`
- `0a515de9 fix(syntax): raise unary prefix precedence above binary operators`
- `f2b01db6 fix(parser): Self::associated-call resolves plain enums through their impl block again`

## MIR / Codegen / Interp Parity (33)

- `6af562d0 fix(pure-mir): match legacy layout and drop semantics for repr(C) structs`
- `a98ee8aa fix(codegen-c): retain ae_task_entry_fn typedef when pruning pool runtime units`
- `d7bc879c fix(pure-mir): support --shared without main wrapper and archive post-opt benchmark`
- `d707390c fix(codegen): keep the embedded C runtime LF on every host`
- `8f85506f fix(interp): the program's own command line, and signed-zero min/max`
- `b22e305e fix(interp): answer every runnable fixture the way the compiled backend does`
- `96c2dc86 fix(p4.1): a map borrow types as MapRef — emit-mir no longer panics on &field borrows`
- `bf4dac28 fix(p4.1): pub #[repr(C)] attribute order parses again`
- `0268b0d2 fix(p4.1): attribute ordering — #[repr(C)] pub struct parses`
- `546d9fc5 fix(pure): close the runtime-contract gap with the legacy backend`
- `d5254b5e feat(p32): name extern callees in the pure pipeline`
- `4ed43cd8 feat(p33): calibrate the pure MIR borrow checker on the accepted corpus`
- `b18c97d8 fix: drop a leftover probe loop and an unused test binding`
- `e3f6b94d fix: validate MIR return and exit operand types`
- `52888659 fix: preserve function pointers and borrow operands in MIR calls`
- `ec8a215a fix: sequence pointer write and drop effects before calls`
- `a6e8b9f7 fix: represent short-circuit right operands as lazy in MIR`
- `509c13be fix: preserve trapping conditions during MIR edge simplification`
- `d297c030 fix: invalidate MIR local constants at potential writes`
- `04aa7e96 fix: preserve receiver types in MIR field stores`
- `98003150 fix: make MIR expression typing exhaustive`
- `6bcad04d fix: reject undefined and duplicate MIR temporaries`
- `49e52e14 fix: validate optimized MIR before native code generation`
- `3a00f3e3 fix: preserve call result and enum layout types in MIR`
- `18aa6f9c fix: check nested blocks for unsupported MIR lowering`
- `3856a77c fix: distinguish unvisited drop predecessors`
- `76b0189c fix: preserve releases when drop analysis is incomplete`
- `30b859fe fix: merge missing drop states symmetrically`
- `90d45826 fix(fuzz): bound the shared content cache at 512M (checked every 120s) — evaluate-2's /tmp is a 3.9G tmpfs and the unbounded cache filled it, gcc scratch writes failed, and every seed failed instantly (~170/s hot loop, seeds 682594+); dropping the accelerator only costs recompiles`
- `acf65beb fix(interp): runtime traps print the exact runtime format, prefix included`
- `dfafd084 fix(interp): try_create_dir creates every missing path level`
- `0b8ce9f3 fix(interp): the MIR interpreter runs &mut receivers through reference chains`
- `e9b6459f fix(mir): dedicated while head, variant-ordered switch targets, statement-aware trampolines; interp supports counted for`

## Types / Ownership / Borrow (26)

- `2dc32ffd fix(compiler): count only visible parameters against the closure cap`
- `4d94b5aa fix(compiler): storing through a moved map reports the variable`
- `c8c05941 fix(frontend): accept leading attributes before pub fn and pub trait`
- `9718dc77 fix(ownership): merge partial-move state at if joins`
- `c26685d7 fix(types): restrict Chan/Mutex generic payloads to i64 (S1.B/B7)`
- `43875536 fix(patterns): forbid moving directly-bound non-Copy enum payloads`
- `3412ef17 fix: keep the type-snapshot fixtures LF in every checkout`
- `a9510b66 fix: a returned owned field is the typed field-move rejection (P1.4 prep)`
- `6d707410 fix: keep pointer intrinsics and generic-enum names off the unknown-call path (P1.1)`
- `127fb9e8 fix: resolve closure parameter shadowing within its scope`
- `b4df2d40 fix: stabilize extern prototypes and closure captures`
- `eaae7cbf fix: move the timer capture locally so fake_clock compiles; re-pin timer_non_handle`
- `3a93f4ac fix(ci): count the spawn job block by type in the thread harness`
- `8e933463 fix: hoist platform-neutral thread typedefs above the ifdef`
- `0be8bcf2 fix: require extern prototype return types and terminators`
- `68da0db8 fix: report bounded generic instantiation traces`
- `2212e2e9 fix: enforce exclusive reborrows for forwarded method receivers`
- `d859da05 fix: check overlapping reborrows of mutable parameters`
- `b573480b fix: track token cursor reads through closure capture and borrows`
- `37a45694 fix: skip destructors for moved native structs`
- `5b50b1fc fix(adr-0210): treat ptr_write value operand as moved in movewalk`
- `0b52bce5 fix: distinguish map reads from mutations in closures`
- `0782fc9b fix: capture function values used by closures`
- `ab4fce5b fix: capture pointer offset count in closures`
- `e2ba6cd2 fix(movewalk): the propagate binding revives even on a clean walk — error-path releases survive (ASan leak); resolve test paths for Windows emit stubs`
- `10b8c244 fix(movewalk): a plain read must not abandon the move walk`

## UTF-8 / Text / Stdlib (44)

- `74e7e4a4 fix(std): share UTF-8 boundaries across text helpers`
- `9a454ec5 fix(std): keep UTF-8 CSV fields intact`
- `45c56869 fix: treat CRLF as one line break and add ae help`
- `e07cfe97 feat(std): add split_once to string_utils`
- `9276cc7c fix(compiler): pop from empty vector reports the call site`
- `57acd615 fix(compiler): utf8_prefix negative count reports the call site`
- `0a0bc2e1 fix(interp): slice OOB reports the same message as the C backends`
- `beae2a2e fix(compiler): split empty-separator trap carries the call site span`
- `0199f5de fix(concurrency): keep the current task set across every ucontext swap`
- `ef7d3407 fix(scripts): read git output as UTF-8 in agent-worktree.ps1`
- `69972ba3 fix(std): make box_get Copy-only`
- `c3ff990a fix(std): restore interval_start/interval_end/interval_length compatibility in std/core/interval.ae`
- `837ef120 fix(std): make AtomicI64 actually atomic`
- `fa209bf7 fix(std): close the allocator, path and Instant audit gaps`
- `04f0b663 fix(selfhost): parse Vec[...] literals and trait self receivers`
- `d063b874 fix(std): read HTTP status elements as views after ADR-0250 moves`
- `ea9e6022 fix(std): drop Rc pointees in place before freeing the slot`
- `2122f603 fix(route): admit a call borrowing the target in a compound string append`
- `679ec1d0 fix(frontend): to_string copies an owned string; probes stay prunable`
- `ad427a35 fix(std): replace the bitwise placeholder with the real operators`
- `f9e9aa2f fix(layout): c_size_of[vec[...]]() follows the arena field`
- `04011f3e fix(interp): join over a borrowed string vector`
- `5487f889 fix(pure): release string temps after network calls; trap error paths`
- `50207900 fix(p4.1): field and slice string element reads are views`
- `97e8a146 fix(p4.1): strvec loop elements are views — second double-owner closed; Counter::merge lands`
- `dc60e99b fix(p0): gvec zero-cap growth, a self-contained reader fixture, and the three check pins`
- `a35625f9 fix(p4.1): pure vec string-element reads are views — no double free; join takes &vec params`
- `8344f031 fix(p4.2): std/alloc vec and string stubs compile again`
- `6dc1212e fix(p4.1): &mut self map fields go through ->; methods accept &string arguments`
- `80f964e2 fix(pure): UTF-8 paths, ptr_write ownership, assert position, fn-value spawn`
- `be861a25 fix(tests): make vector_element_types JSON offsets LF-based`
- `1b36f507 fix(runtime): keep an empty slice out of ae_slice_sub pointer math`
- `f9ea6e29 fix: preserve the ledger's CRLF endings after the docs correction`
- `b4552830 fix: harden slot lookups and lower spawn handles (P1.4 slice 4)`
- `eb031f30 wip: unresolved names on the resolved route (P1.1 ui corpus, first slice)`
- `c2903e1c fix: emit float vector return types in C`
- `c112299c fix: represent string views explicitly in MIR call arguments`
- `3ed89f89 fix: preserve element and container types for MIR vector indexing`
- `aa56f632 fix: release string operands when MIR is dropped`
- `2203926e fix: preserve borrowed string vector replacement`
- `bdaa786a fix(corpus): extern_alloc_oom's expected stdout was left out of the slice-1 commits — the tree carried 'before' while HEAD carried an empty file`
- `812bc672 fix(corpus): unsafe_block.ae dereferences a real pointer — a decorative block made the run snapshot's stderr depend on the frontend cache state (W0702 on cold parse, silent on warm hit), which kept CI red since slice 9; warning-text expectations belong in execution.rs over fresh temp sources`
- `78442796 fix(runtime): re-derive argv from the UTF-16 command line — UTF-8 args on every code page (CI green)`
- `b6e246f1 fix(borrow): views bind once — reject mutable view bindings and view reassignment (M2.5 slice 4)`

