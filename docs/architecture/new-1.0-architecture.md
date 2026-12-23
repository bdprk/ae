# New 1.0 architecture

New 1.0 is a proposed readiness bar for the existing 1.0.2 package line. Keep
published versions monotonic. A release qualifies when an ae application can
inspect a workspace, stream a model response, authorize and run a tool, apply a
bounded edit, run tests and resume after interruption on Windows and Linux.

## Baseline and diagnosis

At f6a97be1 the 13 packages have 37 direct internal edges. The dependency
table in the [constitution](constitution.md) now records that exact baseline.
Reading from consumers to providers, with the ae- prefix omitted below:

- CLI uses compiler, codegen-wasm, hir, query, resolve and syntax. Compiler
  uses codegen-c, layout, mir, query, resolve, span, syntax and ty. HIR is
  therefore outside the compiler's direct dependency chain.
- Both backends use layout, mir, span and ty. Layout uses ty. MIR uses span
  and ty. HIR uses resolve and syntax. Resolve uses span, syntax and ty.
- LSP uses query, span and syntax. Query uses span and syntax. Types use
  syntax, syntax uses span, and span is the leaf.

File budgets pass even though semantic ownership remains split. Under
ae-compiler/src/frontend, typed_tree, mir and mir_pure coexist with movewalk,
borrowscope and codegen_mir. F4 (P0) tracks AST statements surviving into
emission and competing move checks. F1 (P0) tracks specialized Vec, StrVec,
VecF, Map and MapF paths behind generic signatures. F6 (P1) connects this to
missing alloc implementations and disconnected library records. Adding more
type-specific helpers would multiply the lowering and parity work.

The C preamble assembles base.c and core.c with runtime/prune.rs. Compiler
runtime.c and runtime_ex.c also need an ownership inventory before moving
symbols. F5 (P0) remains partial. Exit cleanup for shared objects does not
bound memory during a long session. Measure mutex handle release and polling
under cancellation. F7 and F8 (P1) require reconciling release claims with
runnable evidence and recording the revision of tested binaries.

## Target pipeline and ownership

1. ae-syntax lexes and parses once per source revision. ae-resolve binds
   imports and visibility under a package edition. ae-hir normalizes syntax
   while retaining source spans. Introduce the compiler to HIR edge only
   with its first consumer and a reviewed policy change.
2. The checker uses ae-ty identities and writes one typed body per definition.
   Use typed_tree as the migration point for typed IR. Resolve overloads,
   generic substitutions and effects here. Keep target layout in ae-layout.
3. Lower once to ae-mir blocks with explicit places, moves, drops and exits.
   Validate control flow, then run borrow checking. Only validated, checked
   bodies enter emission. Unsupported instructions produce a span diagnostic.
4. C and Wasm consume those bodies through the same driver boundary. Keep
   the interpreter as a differential oracle during migration. CLI and LSP
   request the same diagnostics keyed by source, dependencies, edition,
   target and options through ae-query. Keep transport outside semantics.

Group C helpers by ownership and lifetime (memory, text, IO, tasks). Give
each exported symbol one owner, declared dependencies and a cleanup test.
Generate preamble selection and pruning from the same inventory. Keep
core allocation-free where feasible, alloc independent of hosted services,
and net and std as peers. Publish small facades over existing modules and
keep old import paths forwarding during migration.

## Forward-compatibility contract

- Patch releases preserve defined behavior. Minor releases add opt-in
  capabilities. Test previous source fixtures, including exhaustive matches,
  inference and import collisions, before calling a change additive.
- Warn for at least two minor releases with a replacement and migration
  fixture. Gate breaking syntax or semantics behind explicit package editions.
  Preserve old editions in the major line. Require a major release for removal.
- Stabilize documented std paths, signatures, error categories and ownership.
  Freeze only documented C entry points and explicit layouts per target ABI
  version. Test size, alignment, calling convention and allocator pairing.
  Negotiate new symbols by capability. Internal MIR and Rust layouts are private.
- Version persistent schemas separately. Ignore unknown optional fields, reject
  unsupported required features before writing, and invalidate incompatible
  caches. Preserve CLI exit codes and machine diagnostic codes. Negotiate LSP
  extensions and retain fixtures for older clients.

## Coding-Agent-Ready 1.0 capability matrix

Paths below are relative to std/. These are acceptance tests to build or
verify. Module presence alone establishes no release guarantee.

| Capability | Existing implementation points | Required evidence |
|---|---|---|
| Types and packages | ae-resolve, ae-hir, ae-ty, ae-mir | Mixed-edition package builds with generic results and identical move diagnostics |
| Workspace edits | std/fs.ae, std/fs_atomic.ae, std/fs_link.ae | Reject symlink escapes and preserve original bytes on failed replacement |
| Commands | std/process.ae | Preserve argv, drain both streams with limits, time out and reap children |
| Model transport | net/http.ae, net/http_stream.ae, net/tls.ae | Local fixture streams fragmented events, handles disconnect and cancellation |
| Structured data | std/json_read.ae, std/json_builder.ae, std/jsonl.ae | Round-trip Unicode and reject malformed tool input before dispatch |
| Policy | std/tool_policy.ae, std/tool_schema.ae, std/agent_approval.ae | Denial has zero side effects and changed arguments require fresh approval |
| Concurrency | std/task/pool.ae, std/sync/chan.ae, std/sync/cancel.ae | Bounded queue under load and stable handles after repeated cancellation |
| Errors and recovery | core/error_chain.ae, std/agent_checkpoint.ae | Preserve cause and resume without repeating completed writes |
| Developer tools | ae CLI, ae-query, ae-lsp | Check and editor agree on locations after dependency edits and cache reload |

## Delivery sequence

**Phase A delivered.** We removed six unused direct dependency permissions.
The gates reject duplicate package identities and missing internal nodes and check
std file targets and cycles even within a layer. The manifest scanner still
recognizes only conventional dependency declarations and the std scanner
reads quoted line imports. Neither substitutes for full language resolution.

**Wave 1 (through `9b82454a`).** Check and compile share in-memory program
construction. The driver shares C generation and splits the runtime on demand.
MIR printing and C emission share validated preparation through `PreparedMir`.
The isolated statement fallback and deferred terminator cleanup still require
parity evidence before F4 can close.

**Wave 2 (`b3010c62`).** C generation passes runtime preamble roots explicitly
and pairs each runtime unit with its dependencies. Independent verification
on InstaBox eva passed both new pruning tests, 68/68 compiler tests, 427/427
execution tests and the Python gates. These results leave F5 open.

**Wave 3 (B3 structural check).** Run `py scripts/check_v1_readiness.py`
or add `--json` for CI. All nine rows have nonempty source files and
representative fixtures. Missing or empty files fail the command. The report
lists open P0/P1 findings separately from the structural exit code.
The check does not execute fixtures or certify the required evidence above.
F1, F4 and F5 remain P0. F6, F7 and F8 remain P1.

**Waves 4–7 (F4).** The default C backend now emits `Frees`, `ResetTokens`,
`AdvanceTokens` and literal `Print(Printed::Text)` from validated `MirStmt`
effects in source order. Only final releases can be deferred across return
or exit evaluation.

**Wave 8 (`8a236f8c`, F4).** Integer, boolean and character literal prints
now use validated MIR. Other expressions still need the statement fallback.
InstaBox eva passed 79 compiler tests, 2 C backend tests, 427 execution
tests and all Python gates.

**Wave 9 (F5, F6).** Shared and mutex registries use size_t counters and
check capacity before doubling and allocating pointer storage (`a6b8e8a8`).
The Windows C smoke test grew both registries to 256 slots using placeholder
mutex entries. Native handle lifetime and long-session growth remain open.
The layering gate checks that the four allocator C declarations stay in
`std/alloc/bridge.ae` (`9d73efa5`). All seven layering tests passed locally.
`Vector[T]` still wraps built-in `Vec[T]`. Wave 9 awaits eva verification.

**Wave 10 (F4, B1).** Scalar `Declare` and `Assign` effects — `let x = <int,
bool, char or float literal / scalar local copy>` and `x = <...>` — now emit
from the validated MIR binding instead of the structured-tree statement, so a
constant the optimizer propagated reaches the C output. `AE_MIR_FALLBACK_REPORT=1`
with `ae emit-mir` prints one `MIR_FALLBACK <Statement>` line per statement that
still uses the fallback. Across the 807 programs in `tests/run` and `examples`
the fallback count fell from 162,834 to 143,463 statements (Declare 103,993 ->
90,630; Assign 29,303 -> 23,295). The default MIR C output and
`AE_CODEGEN=tree` agree on all 807 programs, and the 81 compiler unit tests pass.

**Wave 11 (F4, B1).** String-literal `Declare` and `Assign` effects
(`let s = "..."`, `s = "..."`) now emit from the validated MIR binding with the
same `ae_str_from` + temp shape as the tree emitter; `Assign` keeps the
`release_old` release before the store. The fallback count over the same 807
programs fell from 143,463 to 133,718 statements (Declare:StrLit 9,194 and
Assign:StrLit 551 converted); the 83 compiler unit tests pass.

**Wave 12 (F4, B1).** `assert` effects emit from the validated MIR `assert`
intrinsic when its operand is a folded bool literal or a bool local; an
unfolded expression keeps the tree emitter while still consuming its binding so
later effects stay aligned. 198 of 2,770 asserts in the corpus are now emitted
from MIR (2,572 remain, all on runtime conditions); the 86 compiler unit tests
pass and the 807-program MIR/tree parity run has zero mismatches.

**Wave 13 (F4, B1).** Scalar `push`/`pop` on generic and string vectors emit
from the validated MIR `push`/`pop` intrinsics: a scalar literal or scalar
local element pushes through the same element temporary as the tree emitter,
`pop` emits the moved-vector check and the family call, and a non-scalar push
or string push consumes its binding and keeps the tree emitter. 1,523 more
statements emit from MIR (GVecPush 3,345 -> 1,850; total fallback 133,520 ->
131,997). The 89 compiler unit tests pass and the 807-program MIR/tree parity
run has zero mismatches.

**Wave 14 (F4, B1).** Non-literal `print(expr)` lowers to an explicit
`print_value` MIR intrinsic over its operand instead of an anonymous binding,
so the MIR printer and the C emitter see the print even after constant folding.
Scalar literal/local operands (i64, u64/usize, bool, f64, f32, char) emit
`ae_print_*` from MIR; a string or temporary operand consumes the binding and
keeps the tree emitter. Print fallbacks fell from 4,971 to 4,632 (string and
runtime-value prints remain); the 92 compiler unit tests pass and the
807-program MIR/tree parity run has zero mismatches.

**Wave 15 (F4, B1).** `BindPayload` (match arm payload binding) emits from the
validated MIR `bind_payload` intrinsic; lowering now records the match subject
slot after the destination place so the emitter reproduces the same member path
(`v{subject}.u.v{variant}.p{index}`) through the shared
`codegen::emit_payload_binding` helper. BindPayload fallbacks 3,854 -> 0; total
fallback 131,658 -> 127,804.

**Wave 16 (F4, B1).** A string-literal `push` on a string vector emits from the
MIR `push` intrinsic (moved-vector check, `ae_str_from` temp, `ae_strvec_push`)
when the statement is not a borrowed view; view and owned-string pushes consume
their binding and keep the tree emitter. StrVecPush fallbacks 1,943 -> 1,603;
total fallback 127,804 -> 127,464. The 95 compiler unit tests pass and the
807-program MIR/tree parity run has zero mismatches after both waves.

**Wave 17 (F4, B1).** Scalar `FieldStore` (`s.x = <scalar literal or scalar
local>`) emits from the validated MIR Field-target binding through
`codegen::field_member`; non-scalar field stores and owned field moves consume
their binding and keep the tree emitter. FieldStore fallbacks 9,997 -> 6,785;
total fallback 127,464 -> 124,252. `tests/execution.rs` had two stale
expectations (the pure `ae_str` typedef with its `cap` field, and the MIR print
binding now named `print_value`); both are refreshed and the full 427-test
execution suite passes.

**Wave 18 (F4, B1).** Scalar field reads (`let x = s.f` / `x = s.f`, owned
or borrowed root) emit from the validated MIR field place: the emitter writes
the snapshot temporary and the local from `codegen_mir::field_read_member`,
using `(*v{root}).path` for borrowed roots like the tree emitter. A field read
through a temporary root consumes its binding and keeps the tree emitter.
Total fallback 124,252 -> 121,837 (Declare:Field 2,729 and Assign:Field 221
converted); 99 compiler unit tests pass and the 807-program MIR/tree parity run
has zero mismatches.

**Wave 19 (F4, B1).** `MirRvalue::Binary` now carries its source line and
column, and the C spelling of a scalar binary operation lives in one shared
helper (`codegen::binary_op_text`) used by both the tree emitter and the MIR
effect emitter. Scalar `Declare`/`Assign` with a binary rvalue over literal or
scalar-local operands emit from validated MIR (checked helpers, float
operators and trap positions identical to the tree emitter); a binary over a
temporary operand consumes its binding and keeps the tree emitter. Assign:Binary
fallbacks 19,788 -> 8,341 and Declare:Binary 10,030 -> 8,301; total fallback
121,837 -> 108,661. The 101 compiler unit tests pass and the 807-program
MIR/tree parity run has zero mismatches.

**Wave 20 (F4, B1).** Scalar-returning calls (`let x = f(a, b)` /
`x = f(a, b)`, incl. closure `FnCall`) whose arguments are all literal or
scalar-local operands emit from the validated MIR `Call`/`FnCall` rvalue: the
emitter writes `{ret} t = callee(args)` then the declaration/assignment, using
`ctx.extern_name` for named functions and `v{slot}` for closures. Calls with
owned, borrowed, view, function-pointer or temporary arguments consume their
binding and keep the tree emitter. Declare:Call fallbacks 32,771 -> 27,578;
total fallback 108,661 -> 103,207. The 103 compiler unit tests pass and the
807-program MIR/tree parity run has zero mismatches.

**Wave 21 (F4, B1).** Every `MirBinding` records the index of the statement
that lowered it (`owner`). Lowering assigns it per statement, linear-block
fusion offsets the fused tail's owners, and drop elaboration remaps them when
an emptied `Frees` statement disappears. `BlockEmission::prepare` now groups
bindings per owner instead of matching statements against one filtered effect
stream, so a statement only ever sees its own bindings (no consumption hacks,
no silent misalignment). Behavior is unchanged: 103 compiler unit tests pass,
the 807-program MIR/tree parity run has zero mismatches and the fallback count
stays at 103,207. This unlocks converting statements that lower intermediate
temporaries first (slices, `len`, `neg`, `bytes`, ...).

**Wave 23 (F4, B1).** `let x = slice(s, a, b)` / `x = slice(s, a, b)` over an
owned string local (with scalar literal/local bounds) emits from the statement's
own `slice` intrinsic temporary and destination binding: the moved-string probe
uses the source variable's span, the slice trap uses the slice expression's
span, and an owned `Assign` releases the old value before the store (byte-equal
to the tree emitter). 196 slices converted (Declare:Slice 5,093 -> 4,940;
total fallback 103,207 -> 103,011); 104 compiler unit tests pass and the
807-program MIR/tree parity run has zero mismatches.

**Wave 24 (F4, B1).** `let x = -a` / `x = -a` (i64, narrower signed widths,
f64/f32) emits from the statement's `neg` intrinsic temporary and destination
binding with the negation expression's span: `ae_neg`/`ae_neg_{width}` checked
negation or `-(x)` for floats. Neg fallbacks 4,080 -> 0; total fallback
103,011 -> 98,931.

**Wave 25 (F4, B1).** `let n = len(c)` / `n = len(c)` over a container local
(std::string, strview, `Vec[T]`, `&Vec[T]`, slice, `Map[K,V]`, `&Map[K,V]`)
emits from the statement's `len` intrinsic temporary: the moved-container probe
uses the variable's span and message (`use of moved string/vector/map`), the
length call uses the `len(...)` span and the family helper. Len fallbacks
2,847 -> 767; total fallback 98,931 -> 96,851. 106 compiler unit tests pass and
the 807-program MIR/tree parity run has zero mismatches.

**Wave 26 (F4, B1).** `let b = bytes(s)` / `b = bytes(s)` over an owned
string local emits from the statement's `bytes` intrinsic temporary and
destination binding: the moved-string probe (source variable span), the
`ae_bytes` buffer call (expression span), an owned `Assign` releases the old
vector first. 187 bytes statements converted (total fallback 96,851 ->
96,664); 107 compiler unit tests pass and the 807-program MIR/tree parity run
has zero mismatches.

**Wave 27 (F4, B1).** Temporary value chains: a statement with several
bindings lowers to `MirStmt::Seq` of `Step`s (Copy alias, field read, scalar
binary, scalar call) in source order followed by the final effect, with
`MirValue::Temp` referring to computed temporaries. The C emitter registers
each step's C temporary and reuses it, so `x = g(a) + 1`, `print(x * 2)`,
`print(g(4))`, `x = a.f + g(b)` and similar chains emit from validated MIR;
unit-returning calls stay on the tree emitter. Total fallback 96,664 -> 93,008
(Assign:Binary 8,341 -> 6,803; Declare:Binary 8,301 -> 6,717; print chains
converted too). The 108 compiler unit tests and the 427-test execution suite
pass, and the 807-program MIR/tree parity run has zero mismatches.

**Wave 28 (F4, B1).** Bindings now carry the source span the lowered
expression had (`SourceSpan`: expression position plus the base variable
position for the container readers' moved probes). Chain `Step`s therefore
emit `len`, negation, `bytes` and string-slice temporaries with the tree
emitter's probe and trap positions, and a chain may finish by storing a
computed string/vector temporary. A string slice after an earlier step keeps
the tree emitter because its base probe must precede evaluation of its bounds.
Total fallback 93,008 -> 92,384 (Assign:Binary 6,803 -> 6,707; Declare:Binary
6,717 -> 6,438; `print(len(...))`, `len(s) + 1`, `-g(x)` chains converted). 109
compiler unit tests pass and the 807-program MIR/tree parity run has zero
mismatches.

**Wave 29 (F4, B1).** `assert` over a computed bool condition emits as a
value chain (`Step`s for the condition temporaries + `AssertCond::Temp` read
from the registered temporary). Assert fallbacks 2,572 -> 1,807; total
fallback 92,384 -> 91,619. 109 compiler unit tests pass and the 807-program
MIR/tree parity run has zero mismatches (the chain output is byte-equal to the
tree emitter for `assert(n > 1)` and `assert(1 > 0)`).

**Wave 30 (structure).** The effect extractor and its tests crossed the 750-line
ceiling, so `mir/emission.rs` became `mir/emission/{mod,values,readers,chains,extract}.rs`
(118/207/178/256/589 lines, `mod.rs` under the 250 ceiling) and
`lower/emission_tests.rs` became `lower/emission_tests/{mod,core,chains}.rs`
(37/599/682); `expr_source_span` moved to `lower/spans.rs` so `lower.rs` is back
to 732 lines. Behavior is unchanged (same fallback counts), the 109 compiler
unit tests pass and `arch_lint --check` is PASS again with zero ratcheted files.

**Wave 31 (F4, B1).** Struct and enum literals (`S { x: 1, name: "..." }`,
`E::A(7)`, unit variants) emit from the validated MIR `Aggregate` /
`AdtAggregate` rvalues when every field is a unit slot, a scalar literal or
local, or a string literal (which materialises its own `ae_string` temp in
source order). Declares emit the `AE_T*_ACTIVATE` step, overwrites release the
old value first. StructLit fallbacks 4,063 -> 3,204 and EnumLit 4,200 -> 0
visible in the top list; total fallback 91,619 -> 87,644. The 110 compiler
unit tests, the 427-test execution suite and the 807-program MIR/tree parity
run are green, and `arch_lint --check` passes.

**Wave 32 (F4, B1).** Field stores broaden to string literals and computed
scalar values: `s.name = "text"` emits the literal temporary, snapshot and
`ae_str_release(&member)` before the store; a scalar field written with a
binary/call/negation chain (`s.x = g(3) + 1`) emits the value temporaries, a
snapshot and the store through `FieldStoreExpr`. FieldStore fallbacks 6,785 ->
2,932; total fallback 87,644 -> 83,791. The 111 compiler unit tests pass and
the 807-program MIR/tree parity run has zero mismatches.

**Wave 32b (structure).** `lower/emission_tests/chains.rs` crossed 750 lines
with the new field-store tests; the field/aggregate store tests moved to
`lower/emission_tests/stores.rs` (693 lines) so the test tree stays under the
ceiling. Behavior unchanged; 111 unit tests pass and `arch_lint --check` is
PASS.

**Wave 33 (F4, B1).** Call arguments broaden from scalars to borrows, function
pointers and `&string` views: `MirOperand::Borrow { slot, take_address }`
renders `&v{slot}`/`v{slot}`, `FnPtr(id)` renders the exposed function name,
forwarded `&T`/`&mut T`/`&Vec[T]` locals pass `v{id}`, and a `string_view`
step (from a `&string` argument over an owned string local) emits the
moved-string probe at the variable occurrence and passes `AE_VIEW(v)` inline
without a C temporary. `CallArg` carries these shapes in `Call` effects and
value chains. Declare:Call fallbacks 27,385 -> 22,319; total fallback 83,791 ->
77,197. The 112 compiler unit tests pass and the 807-program MIR/tree parity
run has zero mismatches.

**Wave 34 (F4, B1).** Vector literals and chained scalar pushes: `MirRvalue::VecNew`
now carries the element type and source position, and `vec[1, 2, 3]` /
`vec["a", "b"]` over scalar or string-literal elements emit from validated MIR
(`ae_gvec_new`/`ae_strvec_new` plus per-element snapshot/push, old vector
released on overwrite). A generic push whose value is a computed scalar
(`push(v, g(2))`) emits as a value chain before the push. Declare:VecLit
2,023 -> 0 visible and GVecPush 1,850 -> under 1,312; total fallback 77,197 ->
74,479. The 113 compiler unit tests pass and the 807-program MIR/tree parity
run has zero mismatches.

**Wave 35 (F4, B1).** A string-vector push of an owned string local
(`push(sv, s)`) emits from the MIR `push` binding: lowering records the value
variable position as the binding's probe span, and the emitter writes the
moved-vector check, the moved-string probe, the `ae_string` snapshot, the push
and `ae_str_forfeit(&v{src})`. StrVecPush fallbacks 1,603 -> 1,126; total
fallback 74,479 -> 74,002 (byte-equal to the tree emitter). The 113 compiler
unit tests pass and the 807-program MIR/tree parity run has zero mismatches.

**Wave 36 (F4, B1).** A boolean `not` over a scalar temporary joins value
chains (`TempExpr::Not` writes `bool t = !value;`), so `assert(!(a > 5))` and
`assert(!flag)` after a computed step emit from MIR. Assert fallbacks 1,738 ->
1,613; total fallback 74,002 -> 73,645. The 114 compiler unit tests pass and
the 807-program MIR/tree parity run has zero mismatches.

**Wave 37 (F4, B1).** String concatenation over string literals, borrowed
string views and owned string locals emits from the validated MIR `Binary`
`+` rvalue (`StrConcat`): the result temporary is allocated before the
operands, owned operands probe at the variable occurrence, snapshot and
`ae_str_forfeit` after the call, views go through `ae_str_copy_view(AE_VIEW)`,
and `ae_str_cat_lit_left`/`ae_str_cat_lit_right` handle a literal side; an
owned overwrite releases the old value first. Two-literal concatenation keeps
the tree emitter (its right side materialises an `ae_string` temp).
Assign:Binary fallbacks 6,683 -> 4,846 and Declare:Binary 6,159 -> 4,759;
total fallback 73,645 -> 70,408. The 115 compiler unit tests pass and the
807-program MIR/tree parity run has zero mismatches.

**Wave 38 (F4, B1 + structure).** A by-value `string` argument whose source is
an owned local now emits from validated MIR (`CallArg::MovedString`): the
generator writes the moved-string probe at the variable occurrence, the
`ae_string` snapshot as the argument, and `ae_str_forfeit` after the call, so
`let n = takes(a)` is byte-equal to the tree emitter. `lower.rs` crossed the
750-line ceiling, so statement-level intrinsic lowering moved to
`mir/lower/statements.rs` (350 lines; `lower.rs` back to 413), the fallback
report moved to `mir/emission/report.rs` (114; `extract.rs` back to 646), and
the new value tests split into `lower/emission_tests/values.rs` (323). The 116
compiler unit tests pass, the 807-program MIR/tree parity run has zero
mismatches and `arch_lint --check` is PASS.

**Wave 39 (F4, B1).** A struct/enum literal field that moves an owned string
local (`P { name: s }`, `E::A(s)`) now emits from the validated MIR aggregate:
the generator writes the moved-string probe at the variable occurrence, the
`ae_string` snapshot as the field value, then `ae_str_forfeit(&v{src})` after
the aggregate is built (matching the tree emitter's order). StructLit
fallbacks 3,204 -> 3,109; total fallback 70,408 -> 70,288. The 117 compiler
unit tests and the 427-test execution suite pass, the 807-program MIR/tree
parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 41 (F4, B1).** Two more MIR effect conversions. A generic vector element
read (`let a = xs[i]`, constant or computed index) emits from the validated MIR
`index` intrinsic: the moved-vector probe is a statement and the element read
stays the inline `(*((const T *)ae_gvec_at(...)))` expression, so the
destination declaration keeps the tree emitter's temporary numbering. A field
store that moves an owned string local (`p.name = s`) emits
`FieldStoreMovedString`: probe at the value occurrence, the moved snapshot, the
second snapshot for the store, `ae_str_release(&member)`, the store, then
`ae_str_forfeit(&v{src})`. VecIndex fallbacks 1,236 -> 0 visible and FieldStore
2,813 -> 1,523; total fallback 62,431 -> 61,163. The 118 compiler unit tests
pass, the 807-program MIR/tree parity run has zero mismatches and
`arch_lint --check` is PASS.

**Wave 42 (F4, B1).** A by-value string literal argument (`take("lit")`,
`pair("a", "b")`) now emits from validated MIR: `CallArg::Str` materialises the
`ae_string` buffer in argument order and the callee owns it, matching the tree
emitter byte for byte. Declare:Call fallbacks 17,447 -> 17,394; total fallback
61,163 -> 61,099. The 118 compiler unit tests pass, the 807-program MIR/tree
parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 43 (F4, B1).** String concatenation over a borrowed string field
(`p.name + "!"`, `"@" + p.name`, `q.name = q.name + "z"`) emits from validated
MIR. A string field read lowers to a chain step that aliases the owner's
lvalue (no C statement), and the concatenation copies it through
`ae_str_copy_view(AE_VIEW(member))`; `StrOperand::TempView` lets a
concatenation consume that alias, and the chain's final effect can now be a
`StrConcat`. Assign:Binary fallbacks 4,122 -> 4,121 and Declare:Binary
4,624 -> 3,993; total fallback 61,099 -> 60,467. The 118 compiler unit tests
pass, the 807-program MIR/tree parity run has zero mismatches and
`arch_lint --check` is PASS.

**Wave 44 (F4, B1).** Scalar conversions (`i as f64`, `x as i64`, `u as char`)
emit from validated MIR. The `scalar_cast` intrinsic becomes a chain step that
records the operand type and the cast expression's span, and the C backend
renders it exactly like `emit_scalar_cast_expr`: a plain C cast for int/float
width changes, the trapping `ae_f64_to_<w>_trunc` / `ae_f32_to_<w>_trunc`
helpers for float-to-int, and `ae_u32_to_char` for `u32 as char`. Total
fallback 60,467 -> 60,099. The 118 compiler unit tests pass, the 807-program
MIR/tree parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 45 (F4, B1).** A call argument that is a temporary produced by an
earlier chain step (`take(mk_string())`, `f(g())` for structs, vectors and
maps) emits from validated MIR. `call_arg` now accepts a `MirPlace::Temp`
operand and passes the temporary by value, matching the tree emitter, which
writes no moved probe and no forfeit for that shape. Total fallback
60,099 -> 59,645 (Declare:Call 17,389 -> 17,164, Assert 1,610 -> 1,382).
The 118 compiler unit tests pass, the 807-program MIR/tree parity run has
zero mismatches and `arch_lint --check` is PASS.

**Wave 46 (F4, B1).** `len` over a string an earlier chain step already
aliased (`len(p.s)`, `len(mk())` after a temporary call step) emits from
validated MIR. The chain records an `AliasLength` step that measures the alias
text inline with `ae_str_len(AE_VIEW(alias))` and writes no moved probe, which
is exactly the tree emitter's shape for that operand. Total fallback
59,645 -> 59,364. The 118 compiler unit tests pass, the 807-program MIR/tree
parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 47 (F4, B1).** A struct or enum literal built as a value and handed
straight to a call (`take(O { s: "hi" })`, `take(E::A)`, `take(E::B(9))`)
emits from validated MIR. The chain gained `Aggregate` and `Variant` steps
that write the initializer into a C temporary and (structs only) run the
layout activation, matching the tree emitter's inline aggregate form. Total
fallback 59,364 -> 58,990 (Declare:Call 17,156 -> 16,951, Assert 1,382 ->
1,233). The 118 compiler unit tests pass, the 807-program MIR/tree parity run
has zero mismatches and `arch_lint --check` is PASS.

**Wave 48 (F4, B1).** A correctness fix in the concatenation chain: an owned
temporary (a call result) must not be copied as if it were a borrowed field
view. `chain_str_operand` now accepts a `MirPlace::Temp` only when an earlier
step aliased it from a field place; every owned temporary keeps the tree
emitter, which consumes it with `ae_str_cat` and lets the concatenation take
the buffer. The buggy shape emitted `ae_str_copy_view(AE_VIEW(t0))` and leaked
both call-result buffers. Total fallback 58,990 -> 59,577 (Declare:Binary
3,858 -> 4,444) because the leaked shapes are back on the tree path; behavior
is unchanged. The 118 compiler unit tests pass, the 807-program MIR/tree
parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 49 (F4, B1).** An aggregate literal whose initializer field is a
computed value (a call result, a scalar field read, a nested struct/enum
literal, or a scalar binary) emits from validated MIR. `aggregate_fields`
now records a `FieldValue::Temp(TempExpr)` for such a field, and the C backend
renders it through the same `emit_temp_expr` the chain uses, so the field's
temporary is written in source order before the aggregate, exactly like the
tree emitter's inline form. A borrowed string (a field or local read) and a
negation still keep the tree emitter. Total fallback 59,577 -> 58,787
(Declare:StructLit 3,109 -> 2,629). The 118 compiler unit tests pass, the
807-program MIR/tree parity run has zero mismatches and `arch_lint --check` is
PASS.

**Wave 50 (F4, B1).** Two changes reduce `Declare:Call` fallbacks: (1) a
borrowed string view forwarded straight to another `&string` parameter
(`fn f(y: &string) { g(y) }`) now classifies as `CallArg::View` and renders
`AE_VIEW(v{slot})` like the tree emitter; (2) the effect vocabulary (`MirValue`,
`TempExpr`, `CallArg`, `StrOperand`, `FieldValue`, `MirStmt`, ...) moved into
`mir/emission/types.rs` so `mod.rs` stays inside its 250-line budget. Total
fallback 58,787 -> 55,696 (Declare:Call 16,940 -> 14,152). The 118 compiler
unit tests pass, the 807-program MIR/tree parity run has zero mismatches and
`arch_lint --check` is PASS.

**Wave 51 (F4, B1).** `bytes(s)` emits from validated MIR over each base shape:
an owned `string` local (moved-string probe), a `&string` view (no probe), and
a string field or call-result alias an earlier chain step produced
(`BytesAlias`, measured inline). The tree emitter's `ae_bytes(AE_VIEW(...))`
shape is reproduced byte for byte. Total fallback 55,696 -> 53,872, with
`Declare:Bytes` cleared (1,827 -> 0). The 118 compiler unit tests pass, the
807-program MIR/tree parity run has zero mismatches and `arch_lint --check` is
PASS.

**Wave 52 (F4, B1).** String slices emit from validated MIR when the base is a
`&string` view (no moved probe) or a string field an earlier step aliased
(`StringSliceAlias`), including when the bound is a computed `len(...)`: the
`steps_prefix` guard that kept a slice on the tree emitter now applies only to
an owned `string` local, whose moved probe must precede the bounds. Total
fallback 53,872 -> 50,790 (Declare:Slice 4,570 -> 1,488). The 118 compiler unit
tests pass, the 807-program MIR/tree parity run has zero mismatches and
`arch_lint --check` is PASS.

**Wave 53 (F4, B1).** String concatenation over owned temporaries emits from
validated MIR: when an operand is a call result or a slice an earlier step
produced, a `ReserveTemp` step numbers the concatenation's result before those
steps, matching the tree emitter's allocation order, and the operand is handed
to `ae_str_cat` as an owned temporary (no copy, no forfeit). Total fallback
50,790 -> 50,146 (Declare:Binary 4,397 -> 3,754, Assign:Binary 4,113 ->
4,112). The 118 compiler unit tests pass, the 807-program MIR/tree parity run
has zero mismatches and `arch_lint --check` is PASS.

**Wave 54 (F4, B1).** `to_string(x)` (int, char, bool), float-to-string, and
bool-to-string emit from validated MIR: a `ToString` chain step renders the
tree emitter's per-type helper (`ae_to_string`, `ae_to_string_u64`,
`ae_to_string_char`, `ae_to_string_bool`, `ae_f64_to_string`) from the operand
type. Total fallback 50,146 -> 49,732 (Declare:ToString 395 -> 0). The 118
compiler unit tests pass, the 807-program MIR/tree parity run has zero
mismatches and `arch_lint --check` is PASS.

**Wave 55 (F4, B1).** `trim(s)` emits from validated MIR: a `Trim` chain step
renders `ae_trim(AE_VIEW(v))`, probing an owned string local and skipping the
probe for a `&string` view, exactly like the tree emitter. Total fallback
49,732 -> 49,494. The 118 compiler unit tests pass, the 807-program MIR/tree
parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 56 (F4, B1).** The two-operand string builtins `find`, `split` and
`contains` emit from validated MIR through a `StrBuiltin` chain step: a literal
operand materialises an owned `ae_str_from` temporary and is released after the
call (`find` drops the needle before the haystack; `split`/`contains` drop the
haystack first), a `&string` view is borrowed, a string field is a borrowed
lvalue, and an owned `string` local is probed at the variable occurrence.
`starts_with`/`ends_with` reuse the same step. Total fallback 49,494 -> 48,134.
The 118 compiler unit tests pass, the 807-program MIR/tree parity run has zero
mismatches and `arch_lint --check` is PASS.

**Wave 57 (F4, B1).** `len(obj.field)` over a vector or map field emits from
validated MIR through a `FieldLength` effect: the tree emitter inlines the owner
member into the family `_len` helper with no moved probe and no temporary for the
field read. The lowering pre-reads the field into a step temporary, so the reader
matches the three-binding shape (field read, `len` of it, destination local).
Total fallback 48,134 -> 47,478. The 118 compiler unit tests pass, the
807-program MIR/tree parity run has zero mismatches and `arch_lint --check` is
PASS.

**Wave 58 (F4, B1).** A string-vector `push` of a fully-computed owned
temporary (a call result, a slice, a `to_string`) emits from validated MIR: the
step chain computes the temporary, then `ae_strvec_push` hands it to the vector.
The moved-vector guard stays a separate `PushStrGuard` step so it precedes the
value, matching the tree emitter's statement order. A `String` alias copy between
step temporaries is a no-op now. Total fallback 47,478 -> 47,283 (`StrVecPush`
1,126 -> 932). The 118 compiler unit tests pass, the 807-program MIR/tree parity
run has zero mismatches and `arch_lint --check` is PASS.

**Wave 59 (F4, B1).** A call argument that is a `&string` view of a computed
value now emits from validated MIR. A `string_view` step over a field alias is a
`StringViewAlias` (borrowed member lvalue, no probe); over an owned temporary (a
call result, a slice) it is a `StringViewOwned` whose buffer the call releases
after the call (`view_releases`, mirroring the tree emitter's `view_temps`). The
argument classifier and the call builders compute the release list from the
statement's own bindings. `Declare:Call` 14,152 -> 13,439; total fallback
47,283 -> 46,530. The 118 compiler unit tests pass, the 807-program MIR/tree
parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 60 (F4, B1).** An owned struct local moved into a nested call in a chain
(where the MIR-only argument classifier runs, with no AST to carry a probe) now
moves as a snapshot temporary plus a forfeit, matching the tree emitter (a struct
has no runtime sentinel). `Declare:Call` 13,439 -> 13,369; total fallback
46,530 -> 45,875. The 118 compiler unit tests pass, the 807-program MIR/tree
parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 61 (F4, B1).** An empty vector literal (`vec[]`) as an aggregate field or
standalone value emits from validated MIR through an `EmptyVec` step: the tree
emitter writes a fresh family `_new` temporary (a `ae_gvec_new` with the element
drop function, or an `ae_strvec_new`) before the aggregate that holds it.
`Declare:StructLit` 2,625 -> 1,923; total fallback 45,875 -> 45,151. The 118
compiler unit tests pass, the 807-program MIR/tree parity run has zero mismatches
and `arch_lint --check` is PASS.

**Wave 62 (F4, B1).** `parse_int(s)` emits from validated MIR through a
`ParseInt` step: the owned `IntResult` temporary is rendered by `ae_parse_int`,
reusing the shared read-only string-operand renderer (a literal materialises an
`ae_string` temporary and is released after the call, a view/field borrows its
lvalue, an owned local is probed). Total fallback 45,151 -> 44,902. The 118
compiler unit tests pass, the 807-program MIR/tree parity run has zero mismatches
and `arch_lint --check` is PASS.

**Wave 63 (F4, B1).** The zero-argument system clocks `now_ms()`/`now_s()`
emit from validated MIR through a `ZeroCall` step (`int64_t t = ae_now_ms();`).
The string-operand helpers (call view-release tracking and the two-operand
builtin reader) moved to a new `mir/emission/str_ops.rs`, keeping `chains.rs`
within the file-size budget. Total fallback 44,902 -> 44,412. The 118 compiler
unit tests pass, the 807-program MIR/tree parity run has zero mismatches and
`arch_lint --check` is PASS.

**Wave 64 (F4, B1).** `print(x)` of a string or string-view value emits from
validated MIR through a `PrintStr` effect: the operand uses the shared
read-only string-operand renderer (owned local probed at the variable
occurrence, field/view borrowed, literal or owned temporary materialised and
released after `ae_print_view`), matching the tree emitter's
`ae_strview t = AE_VIEW(...); ae_print_view(t)`. This covers printing an owned
string local, a string field, a call result and a string literal. Total fallback
44,412 -> 43,657 (`Declare:Binary` 3,741 -> 3,553, print fallbacks cleared). The
118 compiler unit tests pass, the 807-program MIR/tree parity run has zero
mismatches and `arch_lint --check` is PASS.

**Wave 65 (F4, B1).** A store of a computed owned string temporary (a slice, a
call result) into a string field emits from validated MIR through a
`FieldStoreStrTemp` effect: snapshot the buffer, release the old field, assign —
matching the tree emitter's `emit_expr(value, moving=true)` shape. `FieldStore`
1,514 -> 794; total fallback 43,657 -> 42,937. The 118 compiler unit tests pass,
the 807-program MIR/tree parity run has zero mismatches and `arch_lint --check`
is PASS.

**Wave 66 (F4, B1).** A generic-vector `push` of an owned struct element (a
call result, or an owned local that is snapshotted then forfeited) emits from
validated MIR through `PushGvecGuard` + `PushGvecOwned` steps: the moved-vector
guard precedes the value, then the element temporary is pushed with
`ae_gvec_push`, and an owned local is forfeited, matching the tree emitter's
`emit_expr(value, moving)` shape. `GVecPush` dropped off the top fallback list
(765 -> ~300); total fallback 42,937 -> 42,484. The 118 compiler unit tests
pass, the 807-program MIR/tree parity run has zero mismatches and
`arch_lint --check` is PASS.

**Wave 67 (F4, B1, correctness).** String equality/inequality (`a == b` / `a != b`)
emits from validated MIR through a `StrEq` step using the shared read-only
string-operand classifier (literal materialised + released, view/field borrowed,
owned local probed). This wave also fixed a real MIR lowering bug: the `str_eq`
intrinsic had dropped the `!=` negation, so `a != b` lowered to a plain equality.
`Expr::StrEq(_, _, negated)` now lowers to `str_ne` when negated and the emitter
prefixes `!`, restoring byte-identical output. `Print:StrEq` cleared and `Assert`
639 -> 518; total fallback 42,484 -> 42,139. The 118 compiler unit tests pass,
the 807-program MIR/tree parity run has zero mismatches and `arch_lint --check`
is PASS.

**Wave 68 (F4, B1).** A string concatenation whose operand is an owned
temporary now classifies correctly: `chain_str_operand` follows the `t = u`
String copy aliases the lowering inserts (the C temporary name is shared) and
keys the operand on the ultimate defining rvalue, so a slice whose result was
copied through an alias is consumed by `ae_str_cat` as an owned temporary with
its result temporary reserved ahead of the operand steps. Total fallback
42,139 -> 41,852. The 118 compiler unit tests pass, the 807-program MIR/tree
parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 69 (F4, B1).** An `atomic` handle passed by value to a call emits from
validated MIR directly (`ae_fn(v{id})`): the handle is copy-semantics and shares
the same cell, so no forfeit or snapshot temporary is needed, matching the tree
emitter. `Declare:Call` 13,330 -> 12,498; total fallback 41,852 -> 40,990. The
118 compiler unit tests pass, the 807-program MIR/tree parity run has zero
mismatches and `arch_lint --check` is PASS.

**Wave 70 (F4, B1).** A struct or enum literal whose fields include values an
earlier step computed (a clock like `now_ms()`, a call result, an empty vector
literal) now emits from validated MIR: the chain builds the field temporaries in
source order, then the aggregate is the final effect. This also fixes the
`own.len() > 1` path so aggregate literals with computed fields are reachable.
`Declare:StructLit` 1,923 -> 1,465 and `Declare:EnumLit` 759 -> 629; total
fallback 40,990 -> 40,478. The 118 compiler unit tests pass, the 807-program
MIR/tree parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 71 (F4, B1).** A string concatenation assignment whose operands include
an owned string local (a probe position only the AST carries) and an earlier
computed temporary now emits from validated MIR through a `concat_reading`
reader: it classifies each operand with a combined AST + MIR classifier and only
converts when the tree emitter's left-to-right evaluation order is preserved (a
computed operand must not follow an owned-local snapshot). The string-operand
helpers moved into `str_ops.rs` to keep `chains.rs` within budget. `Declare:Binary`
3,266 -> 2,777; total fallback 40,478 -> 39,987. The 118 compiler unit tests pass,
the 807-program MIR/tree parity run has zero mismatches and `arch_lint --check`
is PASS.

**Wave 72 (F4, B1).** A `&string` view of a string literal (`take("literal")`)
emits from validated MIR: a `StringViewLit` step materialises an `ae_string`
buffer and borrows it via `AE_VIEW`, and the enclosing call releases it after
(`view_releases`, now recording literal-view temporaries and stripping the
`AE_VIEW` wrapper to name the buffer). This was the single largest remaining
sub-shape. `Declare:Call` 12,498 -> 6,594; total fallback 39,987 -> 32,646. The
118 compiler unit tests pass, the 807-program MIR/tree parity run has zero
mismatches and `arch_lint --check` is PASS.

**Wave 73 (F4, B1).** A unit-returning call written as a statement (its result
discarded) emits from validated MIR through a `CallUnit` effect: the operand
step temporaries run first, then a bare `callee(args);`, then the call's
view-temp releases and forfeits — matching the tree emitter. The statement-level
call helper lives in a new `mir/emission/calls.rs`. This was the largest
remaining `Declare:Call` sub-shape. `Declare:Call` 6,594 -> 2,015; total fallback
32,646 -> 28,053. The 118 compiler unit tests pass, the 807-program MIR/tree
parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 74 (F4, B1).** `slice(s, 0, len(s))` over an owned string local emits
from validated MIR through a `StringSliceLen` effect: the tree emitter probes
the slice base, then the len base, computes `ae_str_len`, then slices — a probe
order the generic chain cannot reproduce (the length is pre-read into a temp
before the slice). The dedicated reader matches the four-binding shape (len, a
length copy, the slice, and the destination). `Declare:Slice` 1,488 -> 1,176;
total fallback 28,053 -> 27,633. The 118 compiler unit tests pass, the
807-program MIR/tree parity run has zero mismatches and `arch_lint --check` is
PASS.

**Wave 75 (F4, B1).** `push(obj.field, value)` into a struct's vector field emits
from validated MIR for the clean value shapes the tree emitter renders directly:
a scalar value into a scalar element (`PushFieldScalar`), a string literal
(`PushFieldStr`), an owned string local move (`PushFieldStrMove`, probe + snapshot
+ forfeit), and a borrowed `&string` view (`PushFieldStrView`, `ae_str_copy_view`).
A computed value arrives as a preceding chain step this reader does not run, so
it stays on the tree emitter. `VecPushField` 1,634 -> 1,126; total fallback
27,633 -> 27,447. The 118 compiler unit tests pass, the 807-program MIR/tree
parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 76 (F4, B1).** `obj.field[i]` (a vector-element read through a struct's
vector field) emits from validated MIR through a `FieldIndexRead` effect: it
guards the field's data, optionally materialises a field-index read into a temp,
then reads through `ae_gvec_at(&(member), idx, ...)` (a string element becomes an
`AE_VIEW`). Handles a scalar or field-read index. An owned `String` destination
needs a copy the tree emitter expresses differently, so it stays on the tree.
`Declare:VecIndexOf` 973 -> 872; total fallback 27,447 -> 26,685. The 118 compiler
unit tests pass, the 807-program MIR/tree parity run has zero mismatches and
`arch_lint --check` is PASS.

**Wave 77 (F4, B1).** A string concatenation as a value-producing step emits
from validated MIR through a new `TempExpr::StrConcat`: the result temporary is
reserved before the operand snapshots, matching the tree emitter. The
concatenation renderer was factored into a shared `render_str_concat` used by
both the statement-level `StrConcat` effect and the new step. This unlockes a
`&string` view of a concatenation whose operands are literals/borrowed views/
fields (the owned-local and owned-temporary operands stay on the tree because a
nested concat has no AST-carrying probe position). `Declare:Call` 2,015 -> 1,995;
total fallback 26,685 -> 26,542. The 118 compiler unit tests pass, the 807-program
MIR/tree parity run has zero mismatches and `arch_lint --check` is PASS.

**Wave 78 (F4, B1).** A struct/enum literal field that is an owned temporary an
earlier step produced (e.g. a slice result) now moves into the aggregate from
validated MIR: `aggregate_fields_with_own` resolves such a `Temp(String)` field
and moves it, while a field that aliases a borrowed string stays on the tree
emitter (moving it would alias the owner's bytes and double-free). `Declare:StructLit`
1,447 -> 1,075; total fallback 26,542 -> 26,088. The 118 compiler unit tests pass,
the 807-program MIR/tree parity run has zero mismatches and `arch_lint --check`
is PASS.

**Wave 79 (F4, B1).** A struct/enum literal field that is a string concatenation
rvalue now emits from validated MIR: `aggregate_field` treats a string `+`
concatenation as an owned computed field and renders it through `TempExpr::StrConcat`
before the aggregate. `Declare:EnumLit` 562 -> 402; total fallback 26,088 ->
25,712. The 118 compiler unit tests pass, the 807-program MIR/tree parity run has
zero mismatches and `arch_lint --check` is PASS.

### Remaining work

**B1.** Capture CLI, interpreter, C and supported Wasm fixtures for generic
collections, branching moves and early returns. Compare old and new lowering
one construct at a time. Remove each AST fallback only after output, trap
location and diagnostic parity. Track F4 by remaining fallback count.

**B2.** Move collection behavior into alloc over minimal allocation intrinsics.
Keep specialized entry points as adapters until old programs pass unchanged
(F1, F6). Split runtime helpers by symbol inventory and compare pruned and
full builds. Gate F5 on repeated long-running task and handle measurements.

**B3.** Run the matrix as one offline mock-provider agent scenario plus
negative fixtures. Record commit, binary digest, target, edition and results
in CI. Reconcile F7/F8 against that evidence before declaring readiness.
