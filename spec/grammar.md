# Grammar Specification (S2, first draft)

Status: first draft, 2026-12-01. This chapter describes the grammar the compiler
actually accepts at revision `8ca3e999`: the shared syntax layer in
`crates/ae-syntax/src/{lib,declaration,statement,expression,pattern}.rs`, whose
statement and expression trees are the ones the resolved compiler route lowers.
The older grammar inventory in `docs/architecture/grammar-inventory.md` remains
useful as a witness map, but it predates several accepted forms (typed `let`
bindings, `char` literals, nested/wildcard match patterns, value subjects for
`match`); where the two disagree, the parser source and this chapter win.

The grammar below is written in ISO-style EBNF:

- `= ` defines a production; `;` ends it.
- `{ x }` means zero or more repetitions of `x`.
- `[ x ]` means `x` is optional.
- `x | y` is alternation; terminals are quoted.
- `(* ... *)` is a comment.

The lexical and syntax dumps are executable evidence:

- `ae emit-tokens <file.ae>` prints one token per line as
  `Kind value @ line:column byte_start..byte_end` and ends with the `Eof` token.
- `ae emit-ast <file.ae>` prints the normalized shared syntax tree, one node per
  line with byte spans; function bodies appear as parsed statements.
- Both commands are unstable inspection surfaces (see `spec/cli.md`); they are
  evidence, not a compatibility promise.

## 1. Lexical grammar

### 1.1 Source, whitespace, comments

Source files are UTF-8. Whitespace is any Unicode whitespace character.
Comments start with `//` and extend to the end of the line. There are no block
comments and no doc-comment token: `///` is lexed as `//`, and the one place
where a doc comment matters (`unsafe fn`, E0704) re-scans the raw source lines
above the declaration.

```
Source      = { Token } ;
Whitespace  = (* any Unicode whitespace *) ;
Comment     = "//" { (* any character except newline *) } ;
```

### 1.2 Identifiers and keywords

```ebnf
Ident = Letter { Letter | Digit | "_" } ;
Letter = "A" | ... | "Z" | "a" | ... | "z" | "_" ;
Digit  = "0" | ... | "9" ;
```

The following spellings are reserved keywords and cannot be identifiers:

```
fn  let  var  mut  print  if  else  while  loop  for  in  return  break  continue
assert  true  false  use  struct  enum  match  trait  impl  unsafe  const  as
extern
```

`pub`, `Self`, `self`, `T`, and every builtin name (`len`, `push`, `spawn`,
`cell_new`, ...) are **not** keyword tokens. They are ordinary `Ident` tokens
dispatched by the parser; the `RESERVED` table in
`crates/ae-compiler/src/frontend/mod.rs` makes the builtin names unavailable as
user declarations. `print` is the one real statement-only keyword.

### 1.3 Literals

```ebnf
Literal      = Integer | Float | Text | CharLit | "true" | "false" | "()" ;
Integer      = Digit { Digit } ;                      (* decimal only *)
Float        = Digit { Digit } "." Digit { Digit } [ Exponent ]
             | Digit { Digit } Exponent ;
Exponent     = ( "e" | "E" ) [ "+" | "-" ] Digit { Digit } ;
Text         = '"' { TextChar | Escape } '"' ;
CharLit      = "'" ( Char | CharEscape ) "'" ;
Escape       = "\\" ( "n" | "t" | "r" | "\\" | '"' ) ;
CharEscape   = "\\" ( "n" | "r" | "t" | "\\" | "'" | '"' | "0" | "u{" Hex "}" ) ;
Hex          = (* 1 to 6 ASCII hex digits *) ;
```

- Integer literals are decimal, fit `i64`, and have no sign, underscore, base
  prefix, or suffix. Negative values are formed with unary `-`.
- A float literal must contain either a fractional part (a digit is required
  after `.`, so `1..2` is a range and `1.field` is a field access) or an
  exponent. The value must be finite and must not round a nonzero literal down
  to zero.
- String escapes are exactly `\n`, `\t`, `\r`, `\\`, and `\"`. A raw newline or
  NUL byte is rejected; `\u{...}` is not a string escape.
- Character literals accept one Unicode scalar value, with the escapes listed
  above. `'\0'` and `'\u{4E2D}'` are valid; an empty or multi-character literal
  is rejected. [R:grammar.lexical-literals]

### 1.4 Tokens and punctuation

```ebnf
Token = Ident | Integer | Float | Text | CharLit | Keyword | Punct | EOF ;
Punct = "==" | "!=" | "<=" | ">=" | "->" | "&&" | "||" | ".." | "=>" | "::"
      | "+" | "-" | "*" | "/" | "%" | "<" | ">" | "=" | "!" | "&" | "|"
      | "^" | "<<" | ">>" | "+=" | "-=" | "*=" | "/=" | "%="
      | "(" | ")" | "{" | "}" | "[" | "]" | "," | ":" | ";" | "." | "?" | "#" ;
```

Two-character tokens are matched before single-character tokens. There is no
`&=`/`|=`/`^=`/`<<=`/`>>=`, no ternary `?:`, and no block-comment opener. The
token dump (`ae emit-tokens`) is the reference spelling of this surface.

## 2. Items

```ebnf
Program     = { UseHeader } { Item } EOF ;
UseHeader   = "use" Text ";" ;                          (* file-leading only *)
Item        = { Attribute } [ "pub" ] ItemKind ;
Attribute   = "#[" AttrBody "]" ;
AttrBody    = "repr" "(" "C" ")"
            | "no_mangle"
            | "derive" "(" "Copy" ")"
            | "deprecated"
            | "stable"
            | "unstable" ;

ItemKind    = Function | ExternDecl | StructDecl | EnumDecl
            | TraitDecl | ImplDecl ;

TypeParams  = "[" TypeParam { "," TypeParam } "]" ;
TypeParam   = Ident [ ":" Bound { "+" Bound } ] ;
Bound       = "Add" | "Eq" | "Ord" | "Copy"
            | "Fn" "(" ParamTypes ")" [ "->" Type ]
            | "FnMut" "(" ParamTypes ")" [ "->" Type ]
            | "FnOnce" "(" ParamTypes ")" [ "->" Type ]
            | Ident ;                                   (* user trait *)

Function    = [ "unsafe" ] "fn" Ident [ TypeParams ]
              "(" [ Params ] ")" [ "->" Type ] Block ;
ExternDecl  = "extern" Text "fn" Ident "(" [ Params ] ")" "->" Type ";"
            | "#[no_mangle]" "extern" Text "fn" Ident "(" [ Params ] ")"
              "->" Type Block ;
Params      = Param { "," Param } ;
Param       = [ "var" ] Ident ":" ParamType ;          (* receiver forms below *)
ParamTypes  = ParamType { "," ParamType } ;

StructDecl  = "struct" Ident [ TypeParams ]
              "{" [ Field { [ "," ] Field } [ "," ] ] "}" ;
Field       = Ident ":" FieldType ;

EnumDecl    = "enum" Ident [ TypeParams ]
              "{" [ Variant { [ "," ] Variant } [ "," ] ] "}" ;
Variant     = Ident [ "(" [ VariantPayload { "," VariantPayload } ] ")" ] ;
VariantPayload = ValueType ;

TraitDecl   = "trait" Ident [ TypeParams ] "{" { TraitMethod } "}" ;
TraitMethod = "fn" Ident "(" [ TraitParams ] ")" "->" Type ";" ;
TraitParams = TraitParam { "," TraitParam } ;
TraitParam  = Ident ":" Type ;

ImplDecl    = "impl" Ident [ TypeParams ] [ "for" Type ]
              "{" { ImplMethod } "}" ;
ImplMethod  = [ "pub" ] "fn" Ident "(" [ Receiver [ "," ] ] [ Params ] ")"
              [ "->" Type ] Block ;
Receiver    = "self" | "&" "self" | "&" "mut" "self" ;
```

Notes and restrictions that belong to the grammar boundary:

- `use` headers precede all items; only comments may precede a header. Paths
  are resolved relative to the importing file and may use a package alias
  (`use "@std/io";`); there is no `as` clause.
- Attribute order is flexible: `#[repr(C)] pub struct ...` and
  `pub #[repr(C)] struct ...` both parse. `#[repr(C)]` applies to structs,
  `#[no_mangle]` to `extern "C"` definitions, `#[derive(Copy)]` to structs and
  enums; the other three attributes can decorate any item.
- `main` is special: no parameters, no return annotation, no type parameters.
  `fn main() -> i64` is a parse error.
- A function declaration without `->` has unit return type. An `extern "C"`
  declaration must spell its return type and ends in `;`; a `#[no_mangle]`
  `extern "C"` definition takes a body.
- Parameter limits: 64 per function, 16 per closure, 8 per trait method and per
  function type. Type parameters: at most 8, single uppercase letters, no
  duplicates. Constraints are legal on generic functions only; a struct or enum
  type parameter list may not carry bounds.
- Struct and enum declarations accept a trailing comma; function, trait,
  closure, and call argument lists do not.
- Type parameters of generic structs/enums are single uppercase letters; a
  concrete instantiation always spells its arguments (`Pair[string, i64]`).
- The parser does not accept: `const` items, `mod` blocks, nested items,
  tuples, `where` clauses, default trait method bodies, associated types, or
  generic trait declarations beyond the parameter list. `const` is a keyword
  only for pointer types (`*const T`). [R:grammar.declarations]

## 3. Types

Types occur in four positions with different surfaces: parameter annotations
(the widest), `let`/`var` annotations, return annotations (no borrows), and
struct/enum/type-argument positions (value types).

```ebnf
Type        = ValueType | PointerType ;                 (* return annotations *)
FieldType   = ValueType | PointerType ;                 (* struct fields *)
LetType     = ValueType ;                               (* let/var annotations *)
ValueType   = ScalarType | "string" | "String" | "Bytes" | "atomic"
            | "shared" "[" Type "]"
            | ( "vec" | "Vec" ) [ "[" Type "]" ]
            | ( "map" | "Map" ) "[" "string" "," MapValue "]"
            | "Chan" "[" Type "]" | "Arc" "[" Type "]" | "Mutex" "[" Type "]"
            | Ident [ "[" Type { "," Type } "]" ]
            | "fn" "(" [ ParamTypes ] ")" [ "->" Type ]
            | "Self" ;
PointerType = "*" ( "const" | "mut" ) Type ;
ScalarType  = "i8" | "i16" | "i32" | "i64" | "isize"
            | "u8" | "u16" | "u32" | "u64" | "usize"
            | "f32" | "f64" | "bool" | "char" | "()" ;
MapValue    = "i64" | "f64" | "string" ;
```

Parameter annotations additionally accept borrows and fixed arrays:

```ebnf
ParamType   = Type
            | "&" "string"
            | "&" ( "vec" | "Vec" ) [ "[" Type "]" ]
            | "&" ( "map" | "Map" ) "[" "string" "," MapValue "]"
            | "&" Ident [ "[" Type { "," Type } "]" ]     (* &Struct / &Pair[..] *)
            | "&" "mut" Ident [ "[" Type { "," Type } "]" ] (* &mut Struct *)
            | "&" "mut" "[" Type "]"                       (* &mut [T] *)
            | "&" "[" Type "]"                             (* &[T] slice *)
            | "&" "[" Type ";" Integer "]" ;               (* &[i64; N], N = 1..4096 *)
```

Rules:

- `i128`/`u128` are listed in `spec/types.md` as long-term width names but are
  **not** implemented in the current compiler; the implemented scalar set is the
  one above. `f32` and `char` are implemented (see
  `tests/run/f32_char_unit_ptr_usize.ae`, `tests/run/i8_u8_primitives.ae`).
- `vec` alone means `Vec[i64]`; `map` is only legal with a `string` key and an
  `i64`, `f64`, or `string` value. In `edition = "2026"` the canonical
  spellings are `Vec[T]`/`Map[K, V]`; the lowercase forms are accepted in 0.x
  editions with a migration warning.
- `shared[T]`, `Arc[T]`, `Mutex[T]`, `Chan[T]` are the 1.0 spellings over the
  implemented runtime families: `shared`/`Arc` admit copy-semantics elements
  (`i64`, `bool`, `f64`, `atomic`), `Mutex` and `Chan` admit `i64` in this rung.
- `fn(T, U) -> R` is a function-pointer type. Parameter and return types must be
  C-ABI-shaped only when the signature crosses `extern "C"`; the language type
  itself accepts the callable parameter forms above.
- Borrows are parameter-only. A return annotation cannot be a borrow; a
  `let`/`var` annotation is a named value type only (no borrow and no pointer);
  struct fields may be pointers (`next: *mut Node`) but no borrows; enum
  payloads are value types and cannot be pointers or borrows. `&mut` is limited
  to user structs and slices. [R:grammar.types-and-borrows]
- A raw pointer carries no ownership and no lifetime; `*const T` and `*mut T`
  may appear in parameter and return annotations and in `extern "C"` signatures.
- Array types exist only as parameter annotations (`&[T; N]`); an array value is
  born from a `let`/`var` array literal and cannot be passed by value or
  returned.

## 4. Statements

```ebnf
Block       = "{" { Statement } "}" ;
Statement   = Binding | Assignment | PointerStore | PrintStmt | AssertStmt
            | ReturnStmt | IfStmt | WhileStmt | ForStmt | MatchStmt
            | BreakStmt | ContinueStmt | UnsafeStmt | DeferStmt | ExprStmt ;

Binding     = ( "let" | "var" ) Ident [ ":" Type ] "=" Expression ";" ;
Assignment  = Expression AssignOp Expression ";" ;
AssignOp    = "=" | "+=" | "-=" | "*=" | "/=" | "%=" ;
PointerStore= "*" Ident "=" Expression ";" ;
PrintStmt   = "print" "(" Expression ")" ";" ;
AssertStmt  = "assert" "(" Expression ")" ";" ;
ReturnStmt  = "return" [ Expression ] ";" ;
IfStmt      = "if" Expression Block
              [ "else" ( IfStmt | Block ) ] ;
WhileStmt   = "while" Expression Block ;
LoopStmt    = "loop" Block ;
ForStmt     = "for" Ident "in" Expression [ ".." Expression ] Block ;
MatchStmt   = "match" Expression "{" { MatchArm } "}" ;
MatchArm    = Pattern "=>" Block ;
BreakStmt   = "break" ";" ;
ContinueStmt= "continue" ";" ;
UnsafeStmt  = "unsafe" Block ;
DeferStmt   = "defer" Block ;
ExprStmt    = Expression ";" ;
```

Notes:

- The initializer of a binding may end in `?`; the parser folds it into a
  propagation node. `return;` is a unit-valued return.
- `for x in a..b` is the range form; `for x in e` is the container/cursor form.
  The two are distinguished by the top-level `..` after the first expression.
- `if` conditions and `while` conditions are expressions parsed with the
  "no struct literal" restriction: `if flag { ... }` never parses `flag { ... }`
  as a struct literal.
- `match` arms are `pattern => block`; the body is always a block. `match` is a
  statement, not an expression.
- The parser recognizes `defer` at the start of a statement when followed by
  `{`. Other uses remain identifiers. A deferred block takes no trailing
  semicolon. See [scope exit](semantics.md#4-drop-order).
- `unsafe { ... }` is a statement-position scope. The body is checked with the
  unsafe gate; `unsafe` cannot appear in expression position.
- An expression statement is syntactically any expression followed by `;`. The
  semantic layer accepts a bare call only when it is a statement builtin
  (`push`, `pop`, `sort`, `reverse`, `exit`, `cell_store`, `shared_set`,
  `chan_close`, `task_spawn`, `task_yield`, `scope_spawn`, `pool_spawn`) or a
  unit-returning call; every other result must be discarded with `call()?;`.
  There is no syntax for silently discarding a non-unit result.
- `print` and `assert` are statement-only. `print` accepts scalars, strings,
  and string views; containers must be formatted element by element.
- No free-standing block is a statement (`{ let x = 2; }` is rejected), no
  labeled loops, no `while let`, no `do`. `loop` is the unconditional form of
  `while`. [R:grammar.statements]
- Nesting limits: statements 64 deep. These are parser limits, not language
  promises.

## 5. Patterns

```ebnf
Pattern     = "_" | Ident | VariantPattern ;
VariantPattern = Ident "::" Ident [ "(" [ Pattern { "," Pattern } ] ")" ] ;
```

- `_` is a wildcard arm or a payload placeholder.
- A bare `Ident` in an arm bound position is a binding (read-only in the arm).
- Variant patterns are qualified by the enum's declaration name; generic
  instantiations are matched with the declaration name (`Option::Some(v)` for
  both `Option[i64]` and `Option[string]`).
- Payload patterns nest (`Outer::Wrap(Inner::Val(n))`) and `_` can ignore a
  payload. Exhaustiveness, reachability, and redundancy are semantic checks
  (`spec/patterns.md`).
- Not accepted: guards (`if` after a pattern), `@` bindings, literal patterns,
  range patterns, `|` alternation, `if let`, `let else`, `while let`.

## 6. Expressions

Expressions are parsed with a Pratt parser. The binding powers live in
`crates/ae-syntax/src/operator.rs` and are reproduced in §6.2.

### 6.1 Forms

```ebnf
Expression   = BinaryExpression [ "?" ] ;      (* "?" only at statement tail *)
BinaryExpression = UnaryExpression { InfixOp UnaryExpression } ;
UnaryExpression  = ( "-" | "!" ) UnaryExpression | PostfixExpression ;
PostfixExpression= Primary { Postfix } ;
Postfix      = "(" [ Arguments ] ")"
             | "[" Expression "]"                 (* index or type-arg list *)
             | "." Ident                          (* field or method *)
             | "::" Ident                         (* qualified variant / assoc *)
             | "as" Type                          (* scalar or pointer cast *)
             | "{" [ FieldInit { "," FieldInit } [ "," ] ] "}" ; (* struct literal *)

Primary      = Literal | Ident | "(" ")" | "(" Expression ")"
             | "[" Expression { "," Expression } "]"      (* array literal *)
             | ( "vec" | "Vec" ) "[" [ Expression { "," Expression } ] "]"
             | Closure ;
FieldInit    = Ident ":" Expression ;
Arguments    = Expression { "," Expression } ;
Closure      = "|" [ ClosureParam { "," ClosureParam } ] "|" "->" Type Block
             | "||" "->" Type Block ;
ClosureParam = Ident ":" Type ;
InfixOp      = "||" | "&&" | "|" | "^" | "&" | "==" | "!=" | "<" | "<="
             | ">" | ">=" | "<<" | ">>" | "+" | "-" | "*" | "/" | "%" ;
```

Additional expression forms that are easiest to state separately:

```ebnf
BorrowArgument = "&" [ "mut" ] Ident { "." Ident }
                 [ "[" Expression [ ".." Expression ] "]" ] ;
AddressCast    = "&" [ "mut" ] Ident "as" PointerType ;
PointerCast    = Expression "as" PointerType ;
Propagation    = Expression "?" ;                  (* statement tail only *)
```

- A **borrow argument** is recognized only in a call argument position
  (`f(&v)`, `f(&mut v)`, `f(&v.field)`, `f(&v[i])`, `f(&v[a..b])`). `&x` outside
  a call argument is parsed as the prefix of an address-of cast, which must be
  followed by `as *const T` / `as *mut T`.
- An **index** is written `v[i]` where `v` is a name, a field of a name, a
  qualified path, or a call result; the compiler restricts the base to a
  readable place. Map index reads (`m[k]`) are not supported; use `map_get`.
- A **field access** is `e.f`; method call is `e.m(args)`. `::` on an enum is a
  variant path; on a type it is an associated function (`Point::new(2, 3)`).
- A **struct literal** is `Name { field: expr, ... }` or
  `Name[args] { ... }` / `Self { ... }`. Fields may be written in any order but
  each must appear exactly once; the compiler evaluates them in declaration
  order.
- **Vector literals** are `vec[...]` / `Vec[...]`; an empty literal defaults to
  `Vec[i64]` unless the expected type supplies the element type. Mixed element
  types are rejected.
- **Array literals** `[e, ...]` are accepted only as `let`/`var` initializers;
  elements are Copy values of one type and the length is 1..4096.
- **Closure literals** require parameter and return annotations. `||` is the
  empty parameter list; `||` otherwise remains logical-or.
- `?` is folded into the expression only at the tail of a statement binding or
  call statement; it cannot appear inside a larger expression or in `main`.
  The grammar adds no conversion production: semantic lowering propagates a
  matching result type directly, or converts `Result[T, string]` to
  `Result[T, ErrorContext]` when the enclosing function returns the latter.
  That conversion fills `code = 0`, `message` from the source error, and
  `context` from the current function name (`Type::method` for an inherent
  impl method, `Trait::method` for a trait impl).
- `c_size_of[T]()`, `c_align_of[T]()`, and `c_offset_of[T]("field")` are
  bracketed call targets: an identifier followed by a type-argument list and
  `(`. The same bracket syntax also spells generic calls (`identity[i64](41)`)
  and generic literals (`Option[i64]::None`); the resolver decides.
- Not accepted as expressions: `if`, `match`, `unsafe`, blocks, `return`,
  assignment, ranges (`a..b` outside a `for` header), ternary `?:`, `await`,
  `yield`, tuple literals, map literals, and `?` in operand position.

### 6.2 Pratt / operator precedence table

Binding is loosest (1) to tightest (10), then postfix. All binary operators are
left-associative: the parser gives the right operand a binding power one higher
than the left (`(left, left + 1)`), so an equal-precedence operator stays in the
outer loop. Unary operators parse their operand at power 10; a postfix chain
binds tighter than any prefix. [R:grammar.precedence]

| Tier | Operators | Associativity | Operand rules |
|---|---|---|---|
| 1 | `\|\|` | left | two `bool`; short-circuit |
| 2 | `&&` | left | two `bool`; short-circuit |
| 3 | `\|` | left | two integers of the same width |
| 4 | `^` | left | two integers of the same width |
| 5 | `&` | left | two integers of the same width; `&` is also borrow syntax in call arguments |
| 6 | `==` `!=` `<` `<=` `>` `>=` | left | same-width integers, same-width floats, `char`/`char`; `==`/`!=` also `bool`/`bool` and string/view equality; comparisons do not chain |
| 7 | `<<` `>>` | left | two integers of the same width; count must be in range |
| 8 | `+` `-` | left | same-width integers or same-width floats; `+` also string concatenation (owned string or view) |
| 9 | `*` `/` `%` | left | same-width integers; `*` `/` also same-width floats; `%` is integer-only |
| 10 | unary `-` `!` | right (prefix) | `-` on signed integers / floats, `!` on `bool`; `-` on unsigned is rejected |
| postfix | `()` `[]` `.` `::` `as` `{...}` | left | call, index, field/method, qualified name, cast, struct literal |

Examples pinned by the language: `-a * b` parses as `(-a) * b`;
`a + b * c` as `a + (b * c)`; `a || b && c` as `a || (b && c)`. The source uses
the same table as `crates/ae-syntax/src/operator.rs`, and `ae emit-ast` shows
the resulting tree shape.

### 6.3 Limits

- Expression nodes: 128 per expression (complexity limit).
- Statement nesting: 64.
- Pattern nodes: 128.
- Function parameters: 64; closure parameters: 16; trait/function-type
  parameters: 8.
- Type parameters: 8 per declaration; type-argument lists follow the same
  arity rules as the generic declaration.
- Enum variants: 256 per enum; payloads: 16 per variant.
- Array length: 1..4096; vector literal length: at most 65536.

## 7. Evidence map

| Surface | Evidence command or fixture |
|---|---|
| Token surface | `ae emit-tokens tests/run/f32_char_unit_ptr_usize.ae` |
| Item and statement tree | `ae emit-ast examples/methods.ae`, `ae emit-ast examples/enums.ae` |
| Precedence / associativity | `tests/execution.rs` bitwise/precedence tests; `ae emit-ast` on an expression corpus |
| `let` type annotations | `tests/run/empty_vec_return.ae`, `tests/run/option_prelude.ae` |
| Wildcards and nested patterns | `tests/run/pattern_matching_p25.ae`, `tests/pattern_matching_p25.rs` |
| Rejection shapes | `tests/ui-json/`, `tests/ui/` |
| Historical production inventory | `docs/architecture/grammar-inventory.md` |

## 8. Known gaps

The grammar deliberately does not include features the implementation does not
have: tuples, `const` items, module blocks, `where` clauses, associated types,
default trait bodies, `if let`/`let else`/`while let`, match guards,
or-patterns, range patterns, free-standing block expressions, `if`/`match`
expressions, `?` in expression position, map literals, or map index reads.
`i128`/`u128` remain aspirational in `spec/types.md` and are rejected by the
current parser. `dyn Trait` trait objects are implemented for user traits
(ADR-0263); `dyn Iterator` as a `for`-loop source is not part of the iterator
protocol, and a nominal `String` type is not implemented. A concrete user
struct implementing `Iterator` is a valid `for` source, and `Bytes` is a
nominal standard-library struct over `Vec[u8]`, not a compiler type name (see
`spec/iterators.md` and `spec/bytes.md`).

## 9. Library and native boundaries

The following surfaces use the existing grammar and add no productions:

- Terminal events are parsed by `std/std/term_event.ae` from ordinary `string`
  reads; raw mode and terminal mode-control sequences remain runtime calls.
- MCP Streamable HTTP is a standard-library client over the existing network
  and JSON surfaces.
- Cancellable waits pass an `atomic` token and return the `CancelWait` enum;
  there is no cancellation syntax.
- The native plugin host uses the C ABI entry
  `const char *entry(const char *input)` behind `plugin_open`,
  `plugin_call` and `plugin_close`. `plugin_call` selects the exported symbol
  and exchanges one UTF-8 string in and one out. The language boundary is the
  existing `extern "C"` pointer surface, not a new grammar form.
