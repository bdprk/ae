# Methods, Impl Blocks, and Traits Specification (M1.2)

> **Status (ADR-0182 – 0189)**: this document describes the
> M1 target, not the current language. Implemented today: inherent
> `impl Type { fn m(self, ...) -> R }` with the call form `value.m(...)`
> (structs and enums), associated functions `impl Type { fn f(...) -> R }` with
> the call form `Type::f(...)`, `&self` receivers with auto-borrow (ADR-0184),
> `&mut self` receivers over exclusive mutable borrows (ADR-0185), and `Self`
> in impl signatures and expressions (ADR-0186). Generic impl blocks
> landed in ADR-0187. Trait objects (`dyn Trait`, ADR-0263) are implemented
> for user traits, including `self`/`&self`/`&mut self` dispatch. Not
> implemented from this spec: associated types, and the
> orphan rule in its general form (only "same file as the type" is enforced).

## 1. Syntax and Grammar

### 1.1 Inherent `impl` Blocks
Inherent implementations associate methods and functions directly with a nominal type (struct or enum): [R:methods.inherent-impl]

```ae
impl TypeName {
    // Associated function (static method, no receiver)
    pub fn new() -> TypeName { ... }

    // Inherent methods with receiver
    pub fn by_value(self) { ... }
    pub fn by_ref(&self) -> i64 { ... }
    pub fn by_mut(&mut self, val: i64) { ... }
}
```

### 1.2 Trait Definitions
Traits declare capability interfaces with method signatures and optional default implementations:

```ae
pub trait Display {
    fn fmt(&self) -> String;
}

pub trait Clone {
    fn clone(&self) -> Self;
}
```

### 1.3 Trait Implementations
```ae
impl Display for Point {
    fn fmt(&self) -> String {
        return "Point";
    }
}
```

## 2. Receiver Resolution Rules
When resolving `expr.method(args...)`:
1. Check inherent methods on `Type` where receiver matches `Type`, `&Type`, `&mut Type`.
2. Check in-scope trait methods for `Type`.
3. Auto-borrow (`&` or `&mut`) is applied implicitly when calling methods expecting a reference. [R:methods.receiver-resolution]
4. A field chain is a receiver place (ADR-0253): `o.child.finish()` lowers the
   field read and passes the address of that place, so a `&mut self` method
   writes through to the owner's field. The chain's root binding must be a
   `var` local or a `&mut` parameter for a `&mut self` call; a `&T` parameter
   or a `let` binding rejects it, and a by-value receiver on a field is not
   supported (bind the field into a local first).

## 3. Coherence and Orphan Rules
1. An `impl Trait for Type` block is allowed only if:
   - `Trait` is defined in the current crate/module, OR
   - `Type` is defined in the current crate/module.
2. Overlapping implementations for the same type are rejected at compile-time. [R:methods.traits-coherence]

## 4. Native and Std Extension Boundaries

- A `dyn Trait` value is an in-program value. Its vtable layout, drop thunk and
  mangled method names are compiler output, not an external ABI. Another
  compiler version or a native library cannot populate that vtable by
  contract.
- The native plugin host (ADR-0268) crosses a separate C ABI:
  `plugin_open`, `plugin_call` and `plugin_close` around
  `const char *entry(const char *input)`. `plugin_call` selects an exported
  symbol by name. It neither consumes nor produces ae trait objects; the
  exchange is UTF-8 text and the host copies the result before returning.
- Terminal events, MCP Streamable HTTP and cancellable I/O waits are ordinary
  std functions and enums. They do not add trait bounds, receivers or method
  resolution rules: callers invoke named functions such as `term_key_event`,
  `mcp_http_send` and `io_wait_tcp` directly.
