# Stability rules frozen by 1.0

Status: **1.0 surface** (S1.A/S1.C). This file states the rules the 1.0 promise
covers that are *not* obvious from the grammar: the places where the current
implementation is narrower than the long-term plan, and the narrowing is now the
promise. ADR-248 is the scope decision; `docs/stabilization/breaking-changes.md`
is the inventory behind it.

## 1. A closure does not escape its frame

A closure literal captures its environment by value into a zero-storage
environment and is called in the frame that created it. Returning a closure from
the function that created it is rejected (`cannot return a closure`), so a
captured local cannot outlive its frame. Function values that outlive a frame are
function references (a named function or a non-capturing closure), not closures.

*Widening later:* storage-carrying closures are a 1.x feature and enter through
an edition, because they accept programs that do not compile today.

## 2. A field or element never moves out of its owner

`cannot move a field out of a struct` is the 1.0 rule. Reading a field copies it
when the field is `Copy`; moving a whole struct moves every field with it. The
same holds for vector elements: `v[i]` reads a copy, and taking an element out is
`remove_at`-shaped (it releases the element, it does not hand it back). Drop is
therefore per binding, in reverse declaration order (ADR-0204); there are no
per-field drop flags because there is no per-field move.

*Widening later:* partial moves plus field-level drop flags are an edition-level
change; the rule above is what 1.x programs may rely on.

## 3. Returned values are owned or `Copy`; borrows do not escape a call

There is no lifetime syntax and no signature that returns a borrow. A `&T` or
`&mut T` parameter is valid for the call, and the callee cannot store it. The
elision rule that a future feature must follow is fixed here so that adding
borrow-returning signatures later cannot change the meaning of an existing one:
**if a signature has exactly one input reference, an output borrow (when that
syntax exists) borrows from it; the receiver counts as an input reference.**

*Widening later:* `fn first(&self) -> &T` is additive syntax. Until it exists,
spell the operation as a copy or as an index.

## 4. No `Send`/`Sync`; thread safety is checked by the move, not by a bound

1.0 has no marker traits. `task_spawn` moves its captures into the task context,
and the compiler checks that move like any other; `shared[T]` and `mutex` are
copy-semantics handles whose payload is process-lifetime. A future `Send`/`Sync`
may only appear as an *explicit* bound on a generic parameter; no existing
signature gains an implied bound, so no existing call site is rejected.

`chan` is the `i64` primitive. `Chan[T]`, `Mutex[T]` and `Arc[T]` are additive
wrappers (1.x); the primitive names keep working until 2.0.

## 5. `string` is a byte container; `Bytes` is the binary type

`string` holds bytes. `len` counts bytes; the character-level operations
(`slice`, `slice_view`, `utf8_len`, `utf8_prefix`, `split`, `lines`, `trim`)
enforce UTF-8 and refuse to split a character (ADR-0017, ADR-0244). File and
process I/O may put arbitrary bytes in a `string`, and 1.x will not tighten that.

`Bytes` (ADR-249) is the nominal binary type: `bytes_new`, `bytes_from_string`,
`bytes_len`, `bytes_get`, `bytes_slice`, `bytes_to_string` (the checked
direction). New code that means "binary" uses `Bytes`; new code that means "text"
uses `string` plus the checked constructor.

## 6. Editions carry syntax breaks

An edition is a per-manifest opt-in (`edition = "0.1" | "0.2"` today, `"2026"`
planned). Within an edition, syntax does not change. A rename lands as: new
spelling in the new edition, old spelling accepted in the old edition with a
deprecation warning, `ae fix --migrate` rewriting the old to the new. The 2026
edition carries the `vec[T]` → `Vec[T]` / `map[K, V]` → `Map[K, V]` rename.

The seven words `async`, `await`, `yield`, `macro`, `where`, `dyn`, `type` are
reserved now, in every edition, at every site that introduces a name (a `fn` or
method name, a parameter, a `let`/`var` binding, a struct field or struct-literal
key); the parser rejects them with
`'<word>' is reserved for a future AE feature and cannot be an identifier`. They
appear nowhere as names in the corpus, so reserving them at 1.0 costs nothing
and a later feature cannot break a program that adopted the word first.

## 7. What is not frozen

Diagnostic wording and the text of error codes; `emit-*` dumps, `--render`
snippets and timing lines; new `std` items and new lints; performance, codegen
shape and the default backend; rejecting a program that checks today but has no
single meaning (a soundness fix); narrowing a call that traps today. See
`docs/stabilization/breaking-changes.md` §5.
