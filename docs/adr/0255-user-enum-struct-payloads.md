# ADR-0255: A user enum variant may carry a struct payload

- Status: Implemented (Dual platform)
- Date: 2026-12-01
- Associated Milestone: S1.B (language), unblocks M3.1.05's `Bytes` read results

## Context

Enums declared by a program accepted payloads of scalar type, `string`,
`vec[T]`, a previously declared enum, or a type parameter:

```
enum variant payloads must be i64, bool, f64, string, vec, vec[string], enum, or a type parameter
```

The restriction dates from the pre-ADR-0234 layout model. ADR-0234 then gave
the *prelude* result families struct payloads (`FileInfo`, `CommandOutput`) by
seeding `Result` instantiations with compiler-internal struct arguments, but it
explicitly left "generic struct arguments for user enums" to a later slice.
The front end kept rejecting the spelling for user code, and the C backend
emitted every user enum before every struct typedef, so a struct-typed payload
would have named a type C had not seen yet.

The gap surfaced when `Bytes` needed a read result. `try_read_bytes` should
return "the bytes or the reason", and the natural spelling is

```ae
enum BytesRead { Ok(Bytes), Err(string) }
```

`Result[Bytes, string]` is not spellable either — a generic type argument must
name a primitive shape — so without struct payloads the read side of ADR-0249
had no honest return type.

## Options

| Option | Pros | Cons | Resource Cost |
|---|---|---|---|
| A. Relax the check and let the enum drag the struct's real layout in | One validation arm and one layout-order fix; prelude code and every other program keep byte-identical C | `prelude_enum_pieces` grows a parameter; struct layouts can now be emitted from two places | one shared emit function; no runtime change |
| B. Allow structs as generic arguments instead (`Result[Bytes, string]`) | One spelling for every result | Touches instantiation, mangling, snapshots and every backend's enum typing; far larger than the need | high |
| C. Keep the read result string-shaped (`BytesRead::Ok(string)`) and rebuild `Bytes` at the call site | Zero compiler change | The result type lies about what it carries, and every caller repeats the conversion | zero now, permanent papercut |

## Decision

**Option A.**

1. **Validation.** `variant_payload` accepts `Type::Struct(id)` in addition to
   the existing shapes. A struct payload is stored by value, like the prelude
   payload structs, and must be declared before the enum that names it (the
   type resolver already enforces declaration order, so a by-value cycle
   through an enum cannot be written).
2. **Layout order.** `prelude_enum_pieces` already dragged payload structs into
   the enum's typedef piece, but only for prelude structs, and it re-emitted a
   private copy (`emit_payload_struct`) — correct for the two compiler-owned
   payloads, wrong for a user struct, which the struct block would then declare
   a second time (`redefinition of 'struct ae_t2'`).
   The struct layout emitter is now a shared function (`emit_struct_layout`).
   `emit_program` computes, before emitting anything, which user struct each
   enum drags: the earliest user enum that names the struct in a payload owns
   it, and the struct's by-value struct fields ride along. The owning enum
   emits the dragged layout (typedef, activation macro, release/forfeit, drop
   prototype) inside its own typedef piece, and the struct block skips those
   ids. Enums are still emitted before the struct block, so programs without a
   struct payload keep byte-identical C.
3. **Ownership.** The enum's release/forfeit arms already handled `Type::Struct`
   by calling `ae_t{k}_release`/`_forfeit` (ADR-0234), so a moved-in payload
   releases with the enum once the helper exists at the right place. A match
   binding owns the payload; its fields release with the binding.

## Consequences

- `enum BytesRead { Ok(Bytes), Err(string) }` is spellable, so `std/alloc/bytes.ae`
  can expose `try_read_bytes`/`try_read_text` with honest result types (ADR-0256).
- The prelude path is unchanged: the two compiler-owned payload structs still
  emit through `emit_payload_struct` inside their prelude enum piece, because
  the pruner's reachability walk keeps their symbols.
- Still restricted: a struct payload cannot be pointer-shaped (`&Struct`), a
  variant cannot carry two payload fields beyond the existing arity rules, and
  `Result[Struct, string]` remains unspellable until struct type arguments land.
- Diagnostics: the message keeps listing the accepted shapes; a struct is now
  among them implicitly. A struct declared after the enum that names it reports
  the ordinary unknown-type error.
