//! Statement/expression emission to C.
mod expr;
mod expr_builtins;
mod expr_containers;
mod expr_io;
mod expr_ops;
mod release;
mod stmt;

use super::*;

pub(super) use expr::emit_expr;
pub(super) use expr_ops::binary_op_text;
pub(super) use release::{drop_owned_temp, forfeit_member, null_moves, release_member, release_var};
pub(super) use stmt::{emit_payload_binding, emit_print_text, emit_statements, emit_value_before_cleanup};

// Expression emission tracks ownership of string values so every buffer is
// released exactly once: moved variables are nulled after hand-off, owned
// temporaries are consumed or freed by their statement, and releases are
// idempotent even if analysis and emission ever disagree.
#[derive(Debug)]
pub(super) struct Emitted {
    pub(super) text: String,
    pub(super) ty: Type,
    pub(super) owned: bool,
    pub(super) moves: Vec<(usize, Type)>,
    pub(super) materialized: bool,
}
impl Emitted {
    pub(super) fn value(text: String, ty: Type) -> Self { Emitted { text, ty, owned: false, moves: Vec::new(), materialized: true } }
    pub(super) fn moved(id: usize, ty: Type, text: String) -> Self { Emitted { text, ty, owned: true, moves: vec![(id, ty)], materialized: true } }
}

/// Whether a lowered string expression observes bytes owned elsewhere: a
/// struct field read, a string-vector element, a slice view, or a view
/// binding. Such a value is *copied* when a container takes it, never moved —
/// `push(v, p.name)` must not hand the vector the struct's bytes.
pub(super) fn string_expr_is_view(expr: &Expr) -> bool {
    match expr {
        Expr::StrVecIndex(..) | Expr::SliceView(..) => true,
        Expr::Variable(_, Type::StrView, ..) => true,
        Expr::Field(_, _, fty) => *fty == Type::String,
        _ => false,
    }
}

/// The C lvalue of a struct's field: `v{id}.field`, or `v{id}->field` when the
/// root is a mutable borrow (ADR-0185's through-pointer access).
pub(super) fn field_member(id: usize, field: &[(String, Type)], base_ty: Type) -> String {
    let dot = if matches!(base_ty, Type::StructMut(_)) { "->" } else { "." };
    let path = field.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(".");
    format!("v{id}{dot}{path}")
}

// Rust's Debug formatting is the shortest decimal that round-trips and always
// carries a '.' or an exponent, so it is a valid C double literal. Non-finite
// values never reach here: the lexer rejects them (ADR-37).
pub(super) fn c_float_literal(value: f64) -> String {
    let text = format!("{value:?}");
    if text.contains(['.', 'e', 'E']) { text } else { format!("{text}.0") }
}

pub(super) struct CodegenCtx<'a> {
    pub(super) ctx: &'a CompileContext,
    pub(super) structs: &'a [StructDef],
    pub(super) enums: &'a [EnumDef],
}
impl<'a> std::ops::Deref for CodegenCtx<'a> {
    type Target = CompileContext;
    fn deref(&self) -> &CompileContext { self.ctx }
}

pub(super) fn slice_type(ctx: &CompileContext, elem: Type) -> Type {
    Type::Slice(ctx.find_slice_elem(elem).expect("pre-interned slice element type"))
}
pub(super) fn vector_type(ctx: &CompileContext, elem: Type) -> Type {
    Type::Vector(ctx.find_vector_elem(elem).expect("pre-interned vector element type"))
}
