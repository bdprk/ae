use std::collections::HashMap;
use std::rc::Rc;
use crate::frontend::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::frontend) enum CallableKind { Fn, FnMut, FnOnce }
impl CallableKind {
    pub(in crate::frontend) fn name(self) -> &'static str {
        match self { CallableKind::Fn => "Fn", CallableKind::FnMut => "FnMut", CallableKind::FnOnce => "FnOnce" }
    }
    pub(in crate::frontend) fn satisfies(self, required: CallableKind) -> bool {
        matches!(
            (self, required),
            (CallableKind::Fn, _)
                | (CallableKind::FnMut, CallableKind::FnMut | CallableKind::FnOnce)
                | (CallableKind::FnOnce, CallableKind::FnOnce)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::frontend) enum Bound { Add, Eq, Ord, Copy, Callable(CallableKind, usize) }
impl Bound {
    pub(in crate::frontend) fn name(self) -> &'static str {
        match self {
            Bound::Add => "Add", Bound::Eq => "Eq", Bound::Ord => "Ord", Bound::Copy => "Copy",
            Bound::Callable(kind, _) => kind.name(),
        }
    }
    pub(in crate::frontend) fn allows(self, ty: Type, structs: &[StructDef], enums: &[EnumDef]) -> bool {
        match self {
            Bound::Copy => is_copy_type(ty, structs, enums),
            Bound::Eq => matches!(ty, Type::Int(IntTy::I64) | Type::Bool | Type::String | Type::Float(FloatTy::F64)),
            Bound::Ord => matches!(ty, Type::Int(IntTy::I64) | Type::Float(FloatTy::F64)),
            Bound::Add => matches!(ty, Type::Int(IntTy::I64) | Type::String | Type::Float(FloatTy::F64)),
            Bound::Callable(kind, sig) => matches!(kind, CallableKind::Fn | CallableKind::FnMut | CallableKind::FnOnce) && match ty {
                Type::Fn(ty_sig) => ty_sig == sig,
                _ => false,
            },
        }
    }
    pub(in crate::frontend) fn allows_with_generics(self, ty: Type, structs: &[StructDef], enums: &[EnumDef], generics: &Generics) -> bool {
        match self {
            Bound::Callable(kind, sig) => match ty {
                Type::Fn(ty_sig) => ty_sig == sig,
                Type::Struct(sid) => generics.closure_envs.get(&sid)
                    .is_some_and(|env| env.sig == sig && env.kind.satisfies(kind)),
                _ => false,
            },
            other => other.allows(ty, structs, enums),
        }
    }
    pub(in crate::frontend) fn allowed_types(self) -> &'static str {
        match self {
            Bound::Copy => "a Copy type (primitive scalar, raw pointer, shared reference, fn, atomic, shared, or #[derive(Copy)] struct/enum)",
            Bound::Eq => "i64, bool, string, f64",
            Bound::Ord => "i64, f64",
            Bound::Add => "i64, string, f64",
            Bound::Callable(CallableKind::Fn, _) => "a function pointer or non-mutating, non-consuming closure",
            Bound::Callable(CallableKind::FnMut, _) => "a function pointer or non-consuming closure",
            Bound::Callable(CallableKind::FnOnce, _) => "a function pointer or closure with matching signature",
        }
    }
}

// ADR-40. A generic declaration that writes constraints must not admit a type
// that its body cannot use. This is a diagnostic, not a proof: every
// instantiation is still parsed and fully type-checked (ADR-33). The audit can
// only reject a declaration; it never lets unchecked code through.
pub(in crate::frontend) const AUDIT_TYPES: &[Type] = &[
    Type::Int(IntTy::I64), Type::Bool, Type::Float(FloatTy::F64), Type::String, Type::StrView,
    Type::Vector(PRELUDE_I64_VEC_ELEM_ID), Type::Vector(PRELUDE_STR_VEC_ELEM_ID), Type::Vector(PRELUDE_F64_VEC_ELEM_ID),
    Type::VectorRef(PRELUDE_I64_VEC_ELEM_ID), Type::VectorRef(PRELUDE_STR_VEC_ELEM_ID), Type::VectorRef(PRELUDE_F64_VEC_ELEM_ID),
    Type::MapOf(PRELUDE_I64_MAP_ID), Type::MapOf(PRELUDE_F64_MAP_ID),
    Type::ArrayOf(PRELUDE_I64_ARRAY_ELEM_ID, 0), Type::Struct(0), Type::StructRef(0), Type::StructMut(0), Type::Enum("audit", 0),
];

// Capabilities mirror the binary-operator rules in `expression`. They live
// next to `Bound::allows` so adding a scalar type cannot silently desync the
// constraint whitelist and the real type checker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::frontend) enum Capability { Add, Arith, Modulo, Ord, Eq, Logic }
impl Capability {
    pub(in crate::frontend) fn from_op(op: &Kind) -> Option<Capability> {
        match op {
            Kind::Plus => Some(Capability::Add),
            Kind::Minus | Kind::Star | Kind::Slash => Some(Capability::Arith),
            Kind::Percent => Some(Capability::Modulo),
            Kind::Less | Kind::LessEq | Kind::Greater | Kind::GreaterEq => Some(Capability::Ord),
            Kind::EqEq | Kind::NotEq => Some(Capability::Eq),
            Kind::And | Kind::Or => Some(Capability::Logic),
            _ => None,
        }
    }
    pub(in crate::frontend) fn symbol(self) -> &'static str {
        match self {
            Capability::Add => "'+'", Capability::Arith => "arithmetic",
            Capability::Modulo => "'%'", Capability::Ord => "ordering comparison",
            Capability::Eq => "equality comparison", Capability::Logic => "'&&' / '||'",
        }
    }
    pub(in crate::frontend) fn supports(self, ty: Type) -> bool {
        match self {
            Capability::Add => matches!(ty, Type::Int(IntTy::I64) | Type::Float(FloatTy::F64) | Type::String | Type::StrView),
            Capability::Arith => matches!(ty, Type::Int(IntTy::I64) | Type::Float(FloatTy::F64)),
            Capability::Modulo => matches!(ty, Type::Int(IntTy::I64)),
            Capability::Ord => matches!(ty, Type::Int(IntTy::I64) | Type::Float(FloatTy::F64)),
            Capability::Eq => matches!(ty, Type::Int(IntTy::I64) | Type::Float(FloatTy::F64) | Type::Bool | Type::String | Type::StrView),
            Capability::Logic => matches!(ty, Type::Bool),
        }
    }
    pub(in crate::frontend) fn supported_types(self) -> &'static str {
        match self {
            Capability::Add => "i64, f64, string",
            Capability::Arith => "i64, f64",
            Capability::Modulo => "i64",
            Capability::Ord => "i64, f64",
            Capability::Eq => "i64, f64, bool, string",
            Capability::Logic => "bool",
        }
    }
}

pub(in crate::frontend) static AUDIT_EOF: Kind = Kind::Eof;
// Borrow instead of cloning: the audit walks every token of a declaration, and
// cloning `Kind::Ident(String)` on each visit would add a heap allocation per
// identifier for a check that must stay cheap on the front-end path.
#[derive(Debug, Clone)]
pub(in crate::frontend) struct GenericFn { pub(in crate::frontend) name: String, pub(in crate::frontend) bindings: Option<Rc<[ae_syntax::declaration::TypedName]>>, pub(in crate::frontend) returns: Option<std::ops::Range<usize>>, pub(in crate::frontend) params: Vec<String>, pub(in crate::frontend) bounds: Vec<Vec<Bound>>, pub(in crate::frontend) trait_bounds: Vec<Vec<usize>>, pub(in crate::frontend) start: usize, pub(in crate::frontend) tokens: Rc<Vec<Token>>, pub(in crate::frontend) source: Rc<str>, pub(in crate::frontend) file: String, pub(in crate::frontend) public: bool}
// An instantiated generic function: its id, parameter types and return type.
pub(in crate::frontend) type Instance = (usize, Vec<Type>, Type);
// Instantiated generic enums, structs and functions, keyed by declaration and
// arguments (ADR-21, ADR-30, ADR-31). `next_fn_id` is the one id space shared
// by ordinary and instantiated functions, so C names never collide.
#[derive(Default, Clone)]
pub(in crate::frontend) struct Generics { pub(in crate::frontend) defs: Vec<GenericEnum>, pub(in crate::frontend) names: HashMap<String, usize>, pub(in crate::frontend) done: HashMap<String, usize>, pub(in crate::frontend) struct_defs: Vec<GenericStruct>, pub(in crate::frontend) struct_names: HashMap<String, usize>, pub(in crate::frontend) struct_done: HashMap<String, usize>, pub(in crate::frontend) struct_origin: HashMap<usize, (usize, Vec<Type>)>, pub(in crate::frontend) enum_origin: HashMap<usize, (usize, Vec<Type>)>, pub(in crate::frontend) fn_defs: Vec<GenericFn>, pub(in crate::frontend) fn_names: HashMap<String, usize>, pub(in crate::frontend) fn_done: HashMap<String, Instance>, pub(in crate::frontend) fn_in_progress: std::collections::HashSet<String>, pub(in crate::frontend) next_fn_id: usize, pub(in crate::frontend) traits: Vec<TraitDef>, pub(in crate::frontend) trait_names: HashMap<String, usize>, pub(in crate::frontend) impls: std::collections::HashSet<(usize, String)>, pub(in crate::frontend) inherent: HashMap<String, MethodDef>, pub(in crate::frontend) generic_impls: HashMap<String, GenericImplDef>, pub(in crate::frontend) generic_impl_done: HashMap<String, Instance>, pub(in crate::frontend) impl_in_progress: std::collections::HashSet<String>, pub(in crate::frontend) closures: Vec<ClosureDef>, pub(in crate::frontend) closure_envs: HashMap<usize, ClosureEnvInfo>, pub(in crate::frontend) impl_fns: HashMap<usize, ImplFnInfo>, pub(in crate::frontend) threads: Vec<Type>, pub(in crate::frontend) nested_shapes: Vec<NestedShape>, pub(in crate::frontend) instantiation_trace: Vec<(&'static str, String, String)>}
#[derive(Debug, Clone)]
pub(in crate::frontend) enum CompiledPattern {
    Wildcard,
    Binding,
    Variant {
        eid: usize,
        variant: usize,
        fields: Vec<(usize, Type, CompiledPattern)>,
    },
}
pub(in crate::frontend) type MatchPath = Vec<(usize, usize)>;
pub(in crate::frontend) type MatchBinding = (usize, Type, MatchPath);
#[derive(Debug, Clone)]
pub(in crate::frontend) struct MatchArm {
    pub(in crate::frontend) pattern: CompiledPattern,
    pub(in crate::frontend) bindings: Vec<MatchBinding>,
    pub(in crate::frontend) body: Vec<Statement>,
}

// A function signature as seen by importers. `file` and `public` let a call
// site reject a name that exists but was not exported (ADR-18).
#[derive(Debug, Clone)]
pub(in crate::frontend) struct Signature { pub(in crate::frontend) id: usize, pub(in crate::frontend) params: Vec<Type>, pub(in crate::frontend) ret: Type, pub(in crate::frontend) file: String, pub(in crate::frontend) public: bool, pub(in crate::frontend) extern_c: bool}

// The type an inherent impl block targets (ADR-0186). Both forms resolve
// methods through the same (type, method) name space, and `Self` inside the
// block stands for exactly this type. Enum receivers are by value only.
#[derive(Debug, Clone, Copy)]
pub(in crate::frontend) enum ImplTarget { Struct(usize), Enum(usize) }
pub(in crate::frontend) fn sid_of(target: &ImplTarget) -> usize {
    match target { ImplTarget::Struct(sid) => *sid, ImplTarget::Enum(_) => unreachable!("enum receivers are by value only") }
}

// A method declared inside a generic impl block (ADR-0187). Only the shape
// the call site needs is stored: the name, how the receiver was spelled, and
// where the signature starts. The signature and body are parsed once per
// (method, argument list) pair with the impl's parameters substituted —
// exactly how a generic function instantiates — so signatures may use the
// parameters anywhere a type can appear.
#[derive(Debug, Clone)]
pub(in crate::frontend) struct GenericImplMethod { pub(in crate::frontend) name: String, pub(in crate::frontend) receiver: Option<ReceiverKind>, pub(in crate::frontend) body_start: usize, pub(in crate::frontend) tokens: Rc<Vec<Token>>, pub(in crate::frontend) source: Rc<str>}
// How a generic impl method receives its receiver; the receiver's concrete
// type is built from the instantiation, never spelled in the signature.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::frontend) enum ReceiverKind { ByValue, Shared, Mutable }
// One generic impl block: `impl Pair[K, V] { ... }`. Coherence keeps it in
// the file that declares the struct, one per generic struct.
#[derive(Debug, Clone)]
pub(in crate::frontend) struct GenericImplDef { pub(in crate::frontend) params: Vec<String>, pub(in crate::frontend) methods: Vec<GenericImplMethod>, pub(in crate::frontend) file: String}

// A closure literal's contract (ADR-0188). The generated function takes the
// captured variables as hidden leading parameters, then the visible ones:
// a value capture moves its outer variable at each call (the callee owns the
// copy), a borrow capture forwards a read-only borrow of storage that stays
// with the enclosing scope. A closure value itself has no storage — it is a
// name for the function id — so it cannot be stored, returned, or moved.
#[derive(Debug, Clone)]
pub(in crate::frontend) struct ClosureEnvInfo {
    pub(in crate::frontend) env_sid: usize,
    pub(in crate::frontend) wrapper_fn_id: usize,
    pub(in crate::frontend) kind: CallableKind,
    pub(in crate::frontend) sig: usize,
}

#[derive(Debug, Clone)]
pub(in crate::frontend) struct ImplFnInfo {
    pub(in crate::frontend) env_sid: usize,
    pub(in crate::frontend) wrapper_fn_id: usize,
    pub(in crate::frontend) kind: CallableKind,
    pub(in crate::frontend) sig: usize,
}

#[derive(Debug, Clone)]
pub(in crate::frontend) struct ClosureDef {
    pub(in crate::frontend) fn_id: usize,
    pub(in crate::frontend) params: Vec<Type>,
    pub(in crate::frontend) ret: Type,
    pub(in crate::frontend) value_captures: Vec<(usize, Type)>,
    pub(in crate::frontend) borrow_captures: Vec<(usize, Type)>,
    pub(in crate::frontend) mut_captures: Vec<(usize, Type)>,
    pub(in crate::frontend) kind: CallableKind,
    pub(in crate::frontend) env: Option<ClosureEnvInfo>,
    pub(in crate::frontend) file: String,
}

// One entry of an inherent `impl` block. `receiver` records the type the first
// parameter was bound to — the struct by value for `self`, a read-only borrow
// for `&self` — and `None` marks an associated function. The call form follows
// from it: a method is reached through a value, an associated function through
// the type name, and a borrowed receiver is auto-borrowed at the call site.
#[derive(Debug, Clone)]
pub(in crate::frontend) struct MethodDef { pub(in crate::frontend) signature: Signature, pub(in crate::frontend) receiver: Option<Type>}

pub(in crate::frontend) type SharedFunctions = HashMap<String, Signature>;

// The kind of a persistent borrow the parser registers. A **View** borrow
// hangs off a view binding (`slice_view`/`tokenize`) whose NLL region dies
// after the view's last use, so a write conflict on it can be deferred to
// the graph's adjudication. A **Container** borrow is the whole-statement
// shape — a for's container, a match's subject, a strvec element read, a
// closure capture — whose region runs to the scope's end and whose
// rejections stay with the parser.
#[derive(Clone, Copy, PartialEq)]
pub(in crate::frontend) enum BorrowKind { View, Container }

/// A source-spelled type argument of a generic instance, kept for the
/// stateless field walk: a value type, or a nested generic struct instance
/// (`Pair[string, Pair[string, string]]`). No layout is instantiated here.
#[derive(Clone, Debug)]
pub(in crate::frontend) enum ShapeArg { Value(Type), StructInstance { gid: usize, args: Vec<ShapeArg> } }

#[derive(Default)]
pub(in crate::frontend) struct ResolvedExpressions {
    pub(in crate::frontend) local_bindings: HashMap<usize, std::ops::Range<usize>>,
    pub(in crate::frontend) direct_calls: HashSet<usize>,
    pub(in crate::frontend) unresolved_calls: HashSet<usize>,
    /// Calls whose spelling no declaration answers (not a function, generic
    /// function, trait method or reserved builtin). The scan admits them so
    /// the lowering can report the typed route's `unknown function 'name'`
    /// (E0207) at the callee, before any argument or return-type question.
    pub(in crate::frontend) unknown_calls: HashSet<usize>,
    pub(in crate::frontend) specialization_arguments: HashMap<usize, std::sync::Arc<[std::ops::Range<usize>]>>,
    pub(in crate::frontend) specialized_call_arguments: HashMap<usize, Rc<[ae_syntax::expression::Expression]>>,
    pub(in crate::frontend) specialized_struct_fields: HashMap<usize, (usize, Rc<[ae_syntax::expression::FieldInitializer]>)>,
    pub(in crate::frontend) struct_constructors: HashSet<usize>,
    pub(in crate::frontend) enum_variants: HashSet<usize>,
    pub(in crate::frontend) pointer_cast_targets: HashMap<usize, bool>,
    pub(in crate::frontend) closure_headers: HashMap<usize, std::sync::Arc<ae_syntax::expression::Expression>>,
    pub(in crate::frontend) values: HashMap<usize, Rc<ae_syntax::expression::Expression>>,
    pub(in crate::frontend) pointer_store_names: HashMap<usize, String>,
    pub(in crate::frontend) match_patterns: HashMap<usize, ae_syntax::pattern::Pattern>,
    pub(in crate::frontend) scalar_bodies: HashMap<usize, std::sync::Arc<[ae_syntax::statement::Statement]>>,
    pub(in crate::frontend) scalar_definitions: HashMap<usize, ae_resolve::DefId>,
    pub(in crate::frontend) scalar_reads: HashMap<usize, ae_resolve::DefId>,
    pub(in crate::frontend) scalar_pointer_receivers: HashSet<usize>,
    pub(in crate::frontend) scalar_address_casts: HashSet<usize>,
    pub(in crate::frontend) vector_definitions: HashSet<ae_resolve::DefId>,
    pub(in crate::frontend) owned_vectors: HashSet<ae_resolve::DefId>,
    /// A local bound from a generic struct literal or constructor, kept as
    /// its template and source-spelled type arguments: the field walk types
    /// one field's payload from them without instantiating a layout
    /// (stateless, so the index does not depend on parse order).
    pub(in crate::frontend) generic_struct_bindings: HashMap<ae_resolve::DefId, (usize, Vec<ShapeArg>)>,
    pub(in crate::frontend) owned_text_bindings: HashSet<ae_resolve::DefId>,
    pub(in crate::frontend) enum_bindings: HashSet<ae_resolve::DefId>,
    pub(in crate::frontend) enum_constructors: HashSet<usize>,
    pub(in crate::frontend) token_cursor_definitions: HashSet<ae_resolve::DefId>,
    pub(in crate::frontend) scalar_expression_types: HashMap<std::ops::Range<usize>, ae_resolve::resolve::ExpressionType>,
    pub(in crate::frontend) scalar_writes: HashMap<usize, ae_resolve::DefId>,
    /// Reads of an owned string through a closure capture slot.
    pub(in crate::frontend) closure_capture_reads: HashSet<usize>,
    pub(in crate::frontend) array_definitions: HashSet<ae_resolve::DefId>,
    // A `&[T]` slice parameter (ADR-0236): a view, so a bare name is not a
    // value, but it may be forwarded to a slice parameter by name.
    pub(in crate::frontend) slice_definitions: HashSet<ae_resolve::DefId>,
    pub(in crate::frontend) struct_definitions: HashSet<ae_resolve::DefId>,
    /// The struct name each struct-typed local or parameter spells, resolved
    /// through the registry: a `Named` spelling reaches this module's def
    /// table, while an imported type (`Unknown`) names the struct directly.
    pub(in crate::frontend) struct_definition_names: HashMap<ae_resolve::DefId, String>,
    /// Struct-typed bindings that hold the struct by value (spelled `Named`,
    /// not borrowed). `return binding;` moves one out of the body.
    pub(in crate::frontend) owned_struct_bindings: HashSet<ae_resolve::DefId>,
    /// Locals bound to a struct *borrow* (`r: &Rect`): a value-position read
    /// is the typed route's "cannot store a borrowed struct in a variable"
    /// error, so the scan admits the read for the binding arm to answer.
    pub(in crate::frontend) struct_borrow_reads: HashSet<ae_resolve::DefId>,
    /// Statement-level errors the shared module parse recovered from, keyed
    /// by the body's opening brace (the same key a collected body uses). The
    /// deny switch reports the shared diagnostic for that body; the default
    /// route still falls back to the typed parser, whose message matches.
    pub(in crate::frontend) shared_body_errors: HashMap<usize, ae_span::Diagnostic>,
    pub(in crate::frontend) struct_field_reads: HashSet<usize>,
    pub(in crate::frontend) struct_field_chains: HashSet<usize>,
    /// String-typed field reads: a view, never a move. Lowered in concat
    /// operands, print arguments, and call arguments (a builtin or a
    /// `&string` parameter only borrows it).
    pub(in crate::frontend) struct_field_views: HashSet<usize>,
    /// Field reads of a copy-semantics handle (`atomic`/`shared`/`mutex`):
    /// admissible where a handle is consumed (`cell_load(t.cancelled)`).
    pub(in crate::frontend) struct_field_handles: HashSet<usize>,
    /// Field store targets on a mutable struct receiver (`r.n = v`): the
    /// base is a `&mut` view, so the write joins the body route exactly as
    /// an impl method's `self.n = v` does.
    pub(in crate::frontend) struct_field_writes: HashSet<usize>,
    pub(in crate::frontend) drop_free_constructions: HashSet<usize>,
    /// Constructions of a file-local struct that declares `fn drop(&mut
    /// self)` and whose fields are all plain: the generated `ae_tN_release`
    /// calls the user's drop (then clears the handle), so the body route owns
    /// the value exactly as the typed route does.
    pub(in crate::frontend) drop_constructions: HashSet<usize>,
    /// Constructions of a file-local struct whose fields are scalar or
    /// `string`: the literal itself is pure, and every owned field value
    /// moves into it (the generated `ae_tN_release` releases them later).
    pub(in crate::frontend) owned_constructions: HashSet<usize>,
    /// Locals that own a string by value: a `string` parameter or a binding
    /// initialized from a text literal. A construction may move one into an
    /// owned field.
    pub(in crate::frontend) owned_string_bindings: HashSet<ae_resolve::DefId>,
    /// Local bindings and parameters whose spelling is a map (`Composite`
    /// family "map"): map builtins and `m[key] = v` stores borrow them.
    pub(in crate::frontend) map_definitions: HashSet<ae_resolve::DefId>,
    /// Locals whose spelling is `fn(T, …) -> R`: a call through the value
    /// lowers as `Expr::FnCall` on the binding's slot.
    pub(in crate::frontend) fn_value_bindings: HashSet<ae_resolve::DefId>,
    /// Bindings initialized by a closure literal: a call on such a name is a
    /// closure call (captures read at the call site), not a plain function.
    pub(in crate::frontend) closure_bindings: HashSet<ae_resolve::DefId>,
    /// Bindings initialized by an explicit generic call (`let x = f[T](..)`) or
    /// a method call (`let x = r.shifted(..)`): the concrete return type exists
    /// only at lowering time, so field and method use of such a local is
    /// admitted permissively there.
    pub(in crate::frontend) generic_call_bindings: HashSet<ae_resolve::DefId>,
    /// Call sites whose callee is a local binding (a function value): the
    /// callee offset names the def.
    pub(in crate::frontend) call_definitions: HashMap<usize, ae_resolve::DefId>,
    /// Stores of an owned value into a `string` field through a `&mut`
    /// receiver (`p.buf = ...`): the codegen releases the old value first
    /// and consumes the right-hand side.
    pub(in crate::frontend) owned_field_writes: HashSet<usize>,
}

