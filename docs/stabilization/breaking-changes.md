# Breaking-change inventory for AE 1.0 (S1.A)

Status: baseline inventory. Every entry names a disposition, an owner line and a target
slice. The list covers all 29 `[1.0-gap: …]` items in `docs/checklist.md` plus the
language work the roadmap lists in §2.2 that has no gap marker yet.

**The scope rule.** A change has to land before 1.0 if and only if doing it after 1.0
would force an existing program to change: syntax, type rules, ownership or borrow rules,
a public `std` signature, the `ae.toml` / `ae.lock` format, or the CLI contract (exit
codes, streams, command names). Everything else moves to 1.x. The three dispositions:

| Disposition | Meaning |
|---|---|
| **LAND** | Must land before the beta freeze. It changes what programs are accepted or what they mean. |
| **FREEZE** | The current limitation *is* the 1.0 rule. Documented and pinned; 1.x may only widen it in an edition, never silently. |
| **DEFER** | Implementation work, verification breadth or additive surface. No existing program changes; 1.x may land it at any time. |

Corpus baseline for the impact column: 601 `.ae` files under `tests/run`, `examples`,
`std` and `selfhost` on `agent/relay` at the commit that added this file.

---

## 1. The 29 gap items

| # | Item | Gap | Disposition | Why (one line) |
|---|---|---|---|---|
| 1 | M1.2.06 | P2.5 | **LAND** | Local annotations exist now; the "rejected, not annotated" note is stale and the empty-constructor default must be a written rule. |
| 2 | M1.4.04 | P2.3 | **FREEZE** | Returning a closure is rejected outright, so the dead-local hazard cannot arise; storage-carrying closures are a 1.x feature. |
| 3 | M2.2.04 | P3.3 | **FREEZE** | "A field or element can never be moved out" is the 1.0 ownership rule; lifting it is an edition-level widening. |
| 4 | M2.2.05 | P3.3 | **FREEZE** | Per-field drop flags are unnecessary while nothing can move out of a field (same rule as #3). |
| 5 | M3.1.02 | P4.1 | **DEFER** | The allocator interface is C-only by ADR-0016 and injection already exists (`AE_ALLOC_LIMIT`); a std `Allocator` trait is additive. |
| 6 | M3.1.05 | P4.3 | **LAND** | `string` must be frozen as a byte container and `Bytes` must exist, or binary-vs-text is a 1.0-shaped hole (D2). |
| 7 | M3.1.07 | P4.4 | **LAND** | `Iterator` + `for` desugaring define what `for` means; that definition has to be fixed before 1.0 (§3.5). |
| 8 | M3.2.01 | P4.3 | **DEFER** | Byte streams are implemented; the gap is Linux re-verification. |
| 9 | M3.2.02 | P4.3 | **DEFER** | Buffered readers are implemented; same verification gap. |
| 10 | M3.2.03 | P4.3 | **DEFER** | NUL-preserving file copy is pinned; partial writes are internal to `try_write_file`. |
| 11 | M3.2.05 | P4.3 | **DEFER** | Controlled clock and timers are implemented; same verification gap. |
| 12 | M3.3.04 | P4.5 | **DEFER** | Path-only graphs have no version choice to backtrack; MVS arrives with the registry (format already admits it). |
| 13 | M3.3.06 | P4.5 | **DEFER** | Offline build is lockfile + cache; there is no registry fetch to disconnect from yet. |
| 14 | M4.1.03 | P5.1 | **DEFER** | Mutex guards are implemented; the gap is Linux re-verification and more adversarial fixtures. |
| 15 | M4.1.05 | P5.1 | **DEFER** | `shared[T]` is implemented; the leak (process-lifetime box) is an implementation debt, not a compatibility break. |
| 16 | M4.2.01 | P5.2 | **DEFER** | FIFO executor is implemented and pinned; single-platform verification. |
| 17 | M4.2.02 | P5.2 | **DEFER** | Stack reclamation is implemented; POSIX half needs the same evidence run. |
| 18 | M4.2.03 | P5.2 | **DEFER** | Cooperative yield is implemented on both families; verification breadth only. |
| 19 | M4.2.04 | P5.2 | **DEFER** | Scope join is implemented; verification breadth only. |
| 20 | M4.2.05 | P5.2 | **DEFER** | Cancellation token has one terminal outcome; verification breadth only. |
| 21 | M4.2.06 | P5.2 | **DEFER** | Timers over the controlled clock are implemented; verification breadth only. |
| 22 | M4.2.07 | P5.2 | **DEFER** | Work stealing completes each task once; verification breadth only. |
| 23 | M4.3.01 | P5.1 | **DEFER** | Rendezvous channels are implemented; verification breadth only. |
| 24 | M4.3.02 | P5.1 | **DEFER** | Bounded buffer is implemented; verification breadth only. |
| 25 | M4.3.03 | P5.1 | **DEFER** | Close/drain semantics are implemented and specified; verification breadth only. |
| 26 | M4.3.04 | P5.1 | **DEFER** | Blocked-sender wakeup is implemented; verification breadth only. |
| 27 | M4.3.05 | P5.1 | **DEFER** | Receiver cancellation is specified in `spec/concurrency.md` §11 and dual-platform verified. |
| 28 | M4.3.06 | P5.1 | **DEFER** | Select ranking and loser cleanup are implemented; verification breadth only. |
| 29 | M5.3.04 | P6.4 | **DEFER** | Query invalidation is an incremental-build property, invisible to programs. |

Twenty-three `DEFER` items share one argument: they are implemented and pinned, and the
gap note asks for evidence the compiler cannot get from a different platform or a
different workload. None of them changes an accepted program, a signature or a format.

---

## 2. `LAND` entries

### 2.1 M1.2.06 — local type annotations and the empty-constructor rule

- **Current behaviour.** `let v: vec[i64] = vec[];` compiles: the annotation supplies the
  element type the empty constructor cannot see. Without an annotation, `var w = vec[];`
  takes the constructor's default (`vec[i64]`) and a later `push(w, "x")` reports
  `vector elements must be i64`. `map_new()` / `f64map_new()` / `strmap_new()` fix their
  key and value kinds by name. The checklist note ("locals carry no type annotations in
  this dialect, so an empty constructor leaving the element type unknown is rejected") is
  stale — it described the compiler before annotations landed.
- **Target behaviour.** The rule is: the annotation wins; without one, the constructor's
  default applies; a case where neither the annotation nor the constructor decides the
  type is rejected with a remedy naming the annotation. No program that compiles today is
  rejected.
- **Corpus impact.** 0 files. The change is the written rule, not the accepted set.
- **Migration.** None. `docs/checklist.md`'s gap note is rewritten by the slice that lands
  this entry; `spec/types.md` gains the defaulting table.
- **Owner / slice.** line A, slice `S1.A-1`.

### 2.2 M3.1.05 — `Bytes` and the frozen meaning of `string` (D2)

- **Current behaviour.** `string` is an owned UTF-8-*checked-at-the-edges* byte container:
  `len` counts bytes, `slice`/`slice_view`/`utf8_len`/`utf8_prefix`/`split`/`lines`/`trim`
  refuse to split a character, and `try_read_file` returns the bytes it read without
  validating them (ADR-0244). Binary data therefore travels in `string`. The nominal
  `Bytes { data: vec[u8] }` now exists in `std/bytes.ae` with the byte bridge in both
  directions (`bytes(s)` and `string_from_bytes(v)`, ADR-0253), so binary no longer has to
  travel in a `string`.
- **Target behaviour.** 1.0 introduces a nominal `Bytes` (an owned byte buffer with
  `len`/`get`/`slice`/`to_string` and a checked `from_string`) and a validating text entry
  point. `string` keeps today's meaning — a byte container whose character-level
  operations enforce UTF-8 — and the 1.0 promise is that this *never* tightens: binary in
  a `string` stays legal in 1.x. New code that wants "text or error" uses the checked
  constructor; new code that wants bytes uses `Bytes`. `try_read_file` keeps its signature
  (deprecated in favour of `try_read_bytes` returning `Bytes`).
- **Where the `Bytes` half stands.** Implemented. `std/alloc/bytes.ae` carries
  `bytes_new`/`bytes_from_string`/`bytes_from_vec`/`bytes_len`/`bytes_is_empty`/`bytes_get`/
  `bytes_append`/`bytes_extend`/`bytes_slice`/`bytes_to_string`/`bytes_equals` plus the file
  side: `try_read_bytes` (`BytesRead::Ok(Bytes)`/`Err(string)`), `try_read_text` (validates
  UTF-8 and reports `TextRead::Err` on a binary file) and `try_write_bytes`. `try_read_file`
  keeps its signature as the unchecked entry point; a call site outside `std/` now reports
  the W0101 deprecation warning (`spec/diagnostics.md`), which is a diagnostic, not a
  behaviour change. D2 is closed.
- **Why the promise is written this way.** The roadmap's D2 wording ("`String` guarantees
  UTF-8") would require a tagged string representation and would reject programs that
  store arbitrary bytes today. Splitting the *types* (D2's intent: binary and text stop
  sharing one type) does not require retagging `string`, and the split is what 1.0 needs;
  tightening `string` itself would be a second, larger break with no user-facing benefit.
  ADR-0248 records this refinement of D2.
- **Corpus impact.** 0 files today; the new type is additive. The `std/alloc/bytes.ae` module and
  `try_read_bytes` add surface, they do not move it.
- **Migration.** None for existing code. New code chooses `Bytes` or `string`. If a future
  edition retags `string`, that edition carries the migration.
- **Owner / slice.** line D (std) with line B (spec `spec/types.md` §Bytes), slice `S4.2-B`.

### 2.3 M3.1.07 — `Iterator` and the meaning of `for`

- **Current behaviour.** `for x in e` is a statement over a place (a `vec`, slice or array
  variable, a vector field) or an integer range (`start..end`); a value that is not a place
  — a call (`keys(m)`), a vector literal — is materialized into a hidden local and iterated
  (ADR-0250), so the four concrete forms cover every vector-shaped expression. A shape that
  is none of these still reports `for-in needs a bare vec, slice or array variable or an int
  range (start..end)`. Trait methods now take `self`, `&self` and `&mut self` (ADR-0251), so
  the former blocker is gone; `std/core/iter.ae` has not yet grown the lazy `Iterator` trait
  and `for` is not yet desugared to `next`.
- **Target behaviour.** One definition: `for x in e` desugars to `Iterator::next` when `e`
  is an iterator, and the concrete-container forms stay as the fast path with identical
  semantics (left-to-right, counter immutable, bounds evaluated once). Trait-method borrows
  and the bounded-generic dispatch they need are in place (ADR-0251); what remains is the
  std trait declaration, the `for` desugaring and the coherence check that a vector value's
  `next` does not shadow the fast path.
- **Fallback (decided now, so beta is not held hostage).** If trait-method borrows are not
  ready at the beta freeze, 1.0 pins `for` over the four concrete forms and `Iterator`
  moves to 1.x. That is compatible: adding a desugaring later only accepts programs that
  do not compile today, and no existing `for` changes meaning. The trigger is the beta
  freeze date, not a hope.
- **Corpus impact.** 54 files contain `for … in`; none needs to change under either branch
  (the concrete forms keep their meaning).
- **Migration.** None. New code gains the trait spelling when it lands.
- **Owner / slice.** line A (trait borrows) / line E (adapters), slice `S1.B-8`.

### 2.4 Keyword reservation (S1.B #9, no gap marker)

- **Current behaviour.** `async`, `await`, `yield`, `macro`, `where`, `dyn` and `type` are
  ordinary identifiers. In the 601-file corpus they appear only inside comments and string
  literals (verified; `type:` appears twice, both in comments or `"Content-Type: "`), so
  reserving them costs the corpus nothing.
- **Target behaviour.** The seven words are reserved now, in every edition, at every site
  that introduces a name: `fn`/method names, parameter names, `let`/`var` bindings, struct
  fields and struct-literal keys. The parser reports
  `'<word>' is reserved for a future AE feature and cannot be an identifier` instead of
  treating them as names. Reserving them only from edition 2026 on would leave the door
  open for a 1.0 program to adopt one as a name and then break; reserving them at 1.0
  costs the corpus nothing (see below), so the reservation is in force from 1.0. Editions
  only differ in *syntax*, and `type` is still reserved even though the 2026 edition is
  where the `vec[T]`/`Vec[T]` rename lands.
- **Corpus impact.** 0 files, because every occurrence is a comment or a string.
- **Migration.** `ae fix --migrate` renames a colliding identifier and reports the rename;
  there is nothing to rename in this repository.
- **Owner / slice.** line A, slice `S1.B-9`.

### 2.5 P1.2 — one type authority (ADR-0231 follow-up)

- **Current behaviour.** Two type spellings coexist (the resolver's `TypeSpelling` and the
  pipeline's `Type`), and they disagree on `f64 % f64` and `bool < bool`: `ae check`
  accepts shapes one backend then rejects or evaluates differently. That is a soundness
  bug, not a feature.
- **Target behaviour.** One `Type`; the divergent shapes get one defined answer, pinned by
  conformance cases. Programs that relied on the accepting half of the divergence are
  rejected or gain the defined answer.
- **Corpus impact.** 0 files: no fixture uses either shape (the divergence surfaced in a
  probe, not in the corpus).
- **Migration.** None. This class — a shape that checks but cannot be given one meaning —
  is a soundness fix, which the 1.0 promise always allows; it is scheduled before beta
  anyway because the roadmap puts it on the critical path.
- **Owner / slice.** line A, slice `S1.B-1`.

### 2.6 P2.4 — container spelling: `Map[K, V]` lands, `Vec[T]` waits on a name collision

- **Current behaviour (after Slice 199).** `Map[K, V]` is accepted wherever a type is
  written — a declaration, a local annotation, a parameter, a return type, a borrowed
  parameter (`&Map[string, i64]`) and a struct field. The compiler folds `Map` onto the
  builtin `map` family and the resolver records the `map` family for both spellings, so
  nothing downstream sees a second type. The lowercase spelling keeps working unchanged.
- **The `Vec` half has a blocker that the corpus found.** `std/alloc/vec.ae` already
  declares `pub struct Vec[T]`, the growable record vector (`let v = Vec[i64]::new()`).
  Folding `Vec` onto the builtin `vec` made that name mean the primitive, and
  `tests/run/alloc_records.ae` failed at `5:13` with
  `this expression is not supported by the resolved route yet`; the alias was reverted for
  the vector half and the failing program is the guard. P2.4 therefore needs a name
  decision before the vector rename: (a) the builtin takes `Vec[T]` and the std struct
  becomes `Buffer[T]`; (b) the std struct keeps `Vec[T]` and the builtin stays lowercase
  past 1.0 (defer the vector rename); (c) both coexist as different types, uppercase
  meaning the std struct. Recommendation: (a) — the primitive is what the language talks
  about in its own diagnostics, and `ae fix --migrate` can rewrite `Vec[` used as a record
  vector to `Buffer[`. That is source-breaking for std users, which is why it belongs to
  the edition that was going to carry the rename anyway.
- **Corpus impact.** 0 of 601 files spell `Map[`; `Vec[` appears in 4 files, all of them
  the record-vector API or its callers.
- **Migration.** `ae fix --migrate`: `Map[` ← `map[` in type positions; the `Vec`
  decision above decides whether `Vec[` is rewritten or left alone.
- **Owner / slice.** line A, slice `S1.B-2` (spelling half; the `TypeSpelling`/`Type`
  unification is §2.5).

### 2.7 ADR-0252 — a method without `->` returns unit; a struct field may hold a vector

- **Current behaviour (before the slice).** An inherent impl method that wrote no return
  type returned `i64`: `fn bump(&mut self) { self.n = self.n + 1; }` registered as
  `fn(&mut T) -> i64`, so calling it as a statement (`s.bump();`) was rejected with
  `a statement that only calls a function must end with '?' to propagate its result`,
  while `-> ()` on the same method compiled. A free function already defaults to unit, so
  the language had two defaults for one question.
- **Target behaviour.** A method that writes no return type returns unit, the same rule as
  a free function; `drop` keeps its special signature check and is unaffected. This is a
  **source-breaking** change for a program that omitted `->` on a method and used its
  result: that program must write the type it meant. No file in the corpus does (the only
  arrow-less methods are the four `drop` impls), and the wrong default was also what made
  statement-position method calls unusable.
- **Second half, additive.** A struct field may hold a vector, and a bound vector moves
  into it (`Buf { data: words }`): the construction's owned-field release already walks a
  `vec` field, so the only missing piece was the body route's field-value gate. Returning,
  passing and mutating such a struct all work; no existing program changes.
- **Corpus impact.** 0 of 601 files break under the new method default; `tests/run/
  method_unit_return.ae` pins the statement form and `tests/run/struct_vec_field.ae` pins
  the container field.
- **Migration.** `ae fix --migrate` will rewrite an arrow-less method that returns a value
  by adding the `-> i64` it used to get implicitly.
- **Owner / slice.** line A, slice `S1.B-3` (inference defaults) with the container field
  on line D (`S4.2`).

---

## 3. `FREEZE` entries

Each rule below is written out in `spec/stability.md`, which is the citable form of
the promise; this section records why the rule, rather than the wider plan, is what
1.0 freezes.

### 3.1 M1.4.04 — closures do not escape their frame

Closures capture by value into a zero-storage environment; a closure returned from the
function that created it is rejected (`cannot return a closure`), so the "returned closure
borrows a dead local" hazard cannot arise. **1.0 rule:** a closure may only be called in
the frame that created it; a function value that outlives its frame is a function
reference, not a closure. 1.x may add storage-carrying closures; that widens the accepted
set and needs an edition. Corpus impact: 0 files.

### 3.2 M2.2.04 / M2.2.05 — no partial moves, so no field drop flags

A field or a vector element can never be moved out of its owner
(`cannot move a field out of a struct`), so every drop is per binding and a moved-from
binding is dead as a whole. Overwrite releases the old value exactly once; early return and
ordinary exit drop in reverse declaration order (ADR-0204). **1.0 rule:** "a field cannot
be moved out" is the ownership rule, and drop is per binding. Lifting either in 1.x is an
edition-level widening. Corpus impact: 0 files (the rule is already what every fixture
does).

### 3.3 S1.B #6 — no borrow-returning signatures in 1.0

There is no lifetime syntax and no function signature that returns a borrow; borrows live
inside one statement or one call. **1.0 rule:** returned values are owned or `Copy`.
Adding `fn first(&self) -> &T` later is additive syntax and accepts programs that do not
compile today, so it does not have to block 1.0. The roadmap's S1.B #6 is re-scoped here:
the *syntax slot* stays empty in 1.0, and the elision rule (a single input reference means
the output borrows it) is written into `spec/types.md` now so the later feature cannot
change meaning. Corpus impact: 0 files.

### 3.4 S1.B #7 — `Send`/`Sync` arrive as opt-in bounds, never implied

1.0 has no marker traits: `task_spawn` moves its captures into the task context and the
compiler checks the move, not a thread-safety bound. **1.0 promise:** if 1.x introduces
`Send`/`Sync`, they may only appear as *explicit bounds* on generic parameters; no existing
signature gains an implied bound, so no existing call is rejected. `chan` stays the i64
primitive; `Chan[T]`, `Mutex[T]` and `Arc[T]` are additive wrappers (DEFER). Corpus impact:
3 files use `chan_`, 4 use `shared_`; none changes.

---

## 4. `DEFER` groups

| Group | Items | Why deferring is safe |
|---|---|---|
| Verification breadth | M3.2.01/02/03/05, M4.1.03/05, M4.2.01–07, M4.3.01–04/06 | The feature exists and is pinned on Windows x86-64; the missing half is a Linux run and more adversarial fixtures. No program changes. |
| Registry-era packaging | M3.3.04, M3.3.06 | Path-only graphs have no version choice; `ae.lock` already carries `archive` records, so a registry can arrive without a format break. `spec/manifest.md` specifies the resolution rules now. |
| Allocator surface | M3.1.02 | `ae_allocator` + `AE_ALLOC_LIMIT` already define failure behaviour; a std `Allocator` trait is new surface. |
| Incremental builds | M5.3.04 | Query invalidation is invisible to programs. |
| Builtin shrink (S1.B #4) | `shared_*`, `exec_*`, `pool_*` (allowlist `migrate`) | Std wrappers are additive; the *removal* of the builtin names would break, so the names stay as deprecated aliases until 2.0. 8 corpus files keep working. |
| Concurrency generics (S1.B #7) | `Chan[T]`, `Mutex[T]`, `Arc[T]` | Additive wrappers over the existing primitives; see §3.4 for the bound promise. |
| Rest of P2.5 | bidirectional inference, nested patterns, declaration-site trait check | AE has no overloading, so a later widening cannot change the meaning of a program that already compiles; ambiguous cases keep the explicit-type-argument remedy. |

---

## 5. What the 1.0 promise does *not* cover

These change freely in 1.x without an edition:

- diagnostic wording, error codes' text, and the order of independent diagnostics;
- `emit-*` dump text, MIR/CFG/tree printing, `--render` snippets, timing lines;
- new `std` items, new lints, new `#[deprecated]` warnings;
- performance, codegen shape, cache layout, and which backend is default;
- rejecting a program that checks today but has no single meaning (soundness fixes), and
  narrowing behaviour of a call that traps today.

## 6. Owners and target slices

| Line (roadmap §7.1) | Work | Slices |
|---|---|---|
| A — type core | P1.2 unification, P2.4 container spelling, P2.5 rules, keyword reservation, trait-method borrows | `S1.B-1`, `S1.B-2`, `S1.B-9`, `S1.B-8a` |
| B — specification | `spec/types.md` (defaulting, elision, Bytes), `spec/manifest.md`, conformance for every `LAND` entry | `S2-*` |
| C — packaging | `ae.toml` v1, `ae.lock` v1, MVS rules written, offline build tests | `S3-*` |
| D — std | `std/bytes.ae`, `try_read_bytes`, `Iterator` adapters, `Allocator` | `S4.2-*` |
| E — runtime | `Chan[T]`/`Mutex[T]`/`Arc[T]` wrappers, shared-box leak, Linux evidence runs | `S4.3-*`, `1.x` |

## 7. Exit criteria for S1.A

1. Every one of the 29 gap items carries one of the three dispositions in
   `docs/checklist.md`'s note (the note is rewritten to point at this file).
2. Every `LAND` entry has a slice that lands before the beta freeze, or an explicit
   fallback like §2.3's.
3. Every `FREEZE` entry has a sentence in `spec/` and at least one fixture that pins the
   rule it freezes.
4. `ae fix --migrate` covers every rename the `LAND` entries introduce (container spelling,
   reserved keywords).
