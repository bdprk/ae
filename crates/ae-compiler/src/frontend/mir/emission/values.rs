//! Binding and operand classifiers shared by the effect extractors.
use super::*;
use super::chains::temp_step;
use super::super::{MirOperand, MirPlace, MirRvalue, SourceSpan};
use crate::frontend::{Argument, Expr, FloatTy, IntTy};

pub(super) fn scalar_copy_type(ty: Type) -> bool {
    matches!(ty, Type::Int(_) | Type::Float(_) | Type::Bool | Type::Char)
}

// A scalar local binding is the MIR face of `let x = <scalar>` and
// `x = <scalar>`: the target is a scalar local and the rvalue is a literal or
// a scalar local copy. Type agreement is checked when the effect is built, so
// a malformed binding is an internal error rather than a silent fallback.
pub(super) fn scalar_local_binding(target: &MirPlace, rvalue: &MirRvalue) -> bool {
    let MirPlace::Local(_, ty) = target else {
        return false;
    };
    if !scalar_copy_type(*ty) {
        return false;
    }
    matches!(
        rvalue,
        MirRvalue::Use(
            MirOperand::Int(_) | MirOperand::Bool(_) | MirOperand::Char(_) | MirOperand::Float(_)
        ) | MirRvalue::Use(MirOperand::Place(MirPlace::Local(..)))
    )
}

// The source shapes that must lower to a scalar local binding. A statement
// carrying one of these with no matching MIR effect is an internal error, not
// a fallback.
pub(super) fn scalar_shaped_expr(expr: &Expr) -> bool {
    match expr {
        Expr::Number(_) | Expr::BoolLit(_) | Expr::CharLit(_) | Expr::FloatLit(_) => true,
        Expr::Variable(_, ty, ..) => scalar_copy_type(*ty),
        _ => false,
    }
}

pub(super) fn string_literal_value(
    id: usize,
    expected: &str,
    line: usize,
    col: usize,
    target: &MirPlace,
    rvalue: &MirRvalue,
) -> Option<(Rc<str>, usize, usize)> {
    let (MirPlace::Local(place_id, Type::String), MirRvalue::Use(MirOperand::Str(text, tline, tcol))) =
        (target, rvalue)
    else {
        return None;
    };
    if *place_id != id || text.as_ref() != expected || *tline != line || *tcol != col {
        return None;
    }
    Some((Rc::clone(text), *tline, *tcol))
}

// A scalar operand of a vector push: the same literal/local forms as a
// scalar binding, checked against the vector's element type.
pub(super) fn scalar_operand_value(operand: &MirOperand, elem_ty: Type) -> Option<MirValue> {
    match (operand, elem_ty) {
        (MirOperand::Int(n), Type::Int(IntTy::I64)) => Some(MirValue::Int(*n)),
        (MirOperand::Bool(b), Type::Bool) => Some(MirValue::Bool(*b)),
        (MirOperand::Char(c), Type::Char) => Some(MirValue::Char(*c)),
        (MirOperand::Float(x), Type::Float(FloatTy::F64)) => Some(MirValue::Float(*x)),
        (MirOperand::Place(MirPlace::Local(id, ty)), target)
            if *ty == target && scalar_copy_type(target) => Some(MirValue::Local(*id, *ty)),
        _ => None,
    }
}

// A field-store binding target is the root local plus one Field step per
// path entry. Only `FieldStore` statements produce a Field-target binding, so
// the effect sequence stays aligned with the statement sequence.
pub(super) fn field_target_matches(target: &MirPlace, id: usize, path: &[(String, Type)]) -> bool {
    match (target, path.split_last()) {
        (MirPlace::Local(root, _), None) => *root == id,
        (MirPlace::Field(base, name, _), Some(((want, _), rest))) => {
            *name == *want && field_target_matches(base, id, rest)
        }
        _ => false,
    }
}

// A scalar field read (`let x = s.f` / `x = s.f`): the binding target is a
// scalar local and the rvalue is a field place rooted at a local.
pub(super) fn field_read_binding(target: &MirPlace, rvalue: &MirRvalue) -> bool {
    matches!(
        (target, rvalue),
        (MirPlace::Local(_, ty), MirRvalue::Use(MirOperand::Place(MirPlace::Field(..))))
            if scalar_copy_type(*ty)
    )
}

// Split a field place into its root local, the root's type, the (name, type)
// steps in source order, and the leaf field type.
pub(super) fn field_place_chain(place: &MirPlace) -> Option<(usize, Type, Vec<(String, Type)>, Type)> {
    let mut steps = Vec::new();
    let mut cursor = place;
    loop {
        match cursor {
            MirPlace::Field(base, name, ty) => {
                steps.push((name.clone(), *ty));
                cursor = base;
            }
            MirPlace::Local(root, base_ty) => {
                steps.reverse();
                let leaf_ty = steps.last().map(|(_, ty)| *ty)?;
                return Some((*root, *base_ty, steps, leaf_ty));
            }
            _ => return None,
        }
    }
}

// Field path whose root is a temporary an earlier step produced
// (`xs[i].name`). The leaf type is the last path entry.
pub(super) fn temp_field_chain(place: &MirPlace) -> Option<(usize, Vec<(String, Type)>, Type)> {
    let mut steps = Vec::new();
    let mut cursor = place;
    loop {
        match cursor {
            MirPlace::Field(base, name, ty) => {
                steps.push((name.clone(), *ty));
                cursor = base;
            }
            MirPlace::Temp(src, _) => {
                steps.reverse();
                let leaf_ty = steps.last().map(|(_, ty)| *ty)?;
                return Some((*src, steps, leaf_ty));
            }
            _ => return None,
        }
    }
}

// A scalar binary binding: `let x = a <op> b` / `x = a <op> b` whose binding
// target is the scalar local itself (the optimizer folded the temporary into
// the local). Result type and operand type are checked when the effect is
// built.
pub(super) fn binary_binding(target: &MirPlace, rvalue: &MirRvalue) -> bool {
    matches!(
        (target, rvalue),
        (MirPlace::Local(_, ty), MirRvalue::Binary(..)) if scalar_copy_type(*ty)
    )
}

// The scalar type an operand renders as, when it is a literal or a scalar
// local (the operand forms the MIR effect emitter can write directly).
pub(super) fn operand_scalar_type(operand: &MirOperand) -> Option<Type> {
    match operand {
        MirOperand::Int(_) => Some(Type::Int(IntTy::I64)),
        MirOperand::Float(_) => Some(Type::Float(FloatTy::F64)),
        MirOperand::Bool(_) => Some(Type::Bool),
        MirOperand::Char(_) => Some(Type::Char),
        MirOperand::Place(MirPlace::Local(_, ty)) if scalar_copy_type(*ty) => Some(*ty),
        MirOperand::Place(MirPlace::Temp(_, ty)) if scalar_copy_type(*ty) => Some(*ty),
        _ => None,
    }
}

// A scalar-returning call binding: `let x = f(...)` / `x = f(...)`. The
// operands must all be literal or scalar-local values so the emitter can
// write the call without materialising temporary arguments.
pub(super) fn call_binding(target: &MirPlace, rvalue: &MirRvalue) -> bool {
    matches!(
        (target, rvalue),
        (MirPlace::Local(_, ty), MirRvalue::Call(..) | MirRvalue::FnCall(..))
            if *ty != Type::Unit
    )
}

pub(super) fn operand_scalar_value(operand: &MirOperand) -> Option<MirValue> {
    match operand {
        MirOperand::Int(n) => Some(MirValue::Int(*n)),
        MirOperand::Float(x) => Some(MirValue::Float(*x)),
        MirOperand::Bool(b) => Some(MirValue::Bool(*b)),
        MirOperand::Char(c) => Some(MirValue::Char(*c)),
        MirOperand::Place(MirPlace::Local(id, ty)) if scalar_copy_type(*ty) => Some(MirValue::Local(*id, *ty)),
        MirOperand::Place(MirPlace::Temp(id, ty)) if scalar_copy_type(*ty) => Some(MirValue::Temp(*id, *ty)),
        _ => None,
    }
}

// The scalar type of a rendered value, including a value a `Step` computed.
pub(super) fn mir_value_type(value: &MirValue) -> Type {
    match value {
        MirValue::Int(_) => Type::Int(IntTy::I64),
        MirValue::Bool(_) => Type::Bool,
        MirValue::Char(_) => Type::Char,
        MirValue::Float(_) => Type::Float(FloatTy::F64),
        MirValue::Local(_, ty) | MirValue::Temp(_, ty) => *ty,
    }
}

pub(super) fn scalar_local_value(ty: Type, rvalue: &MirRvalue) -> Option<MirValue> {
    match (ty, rvalue) {
        (Type::Int(IntTy::I64), MirRvalue::Use(MirOperand::Int(n))) => Some(MirValue::Int(*n)),
        (Type::Bool, MirRvalue::Use(MirOperand::Bool(b))) => Some(MirValue::Bool(*b)),
        (Type::Char, MirRvalue::Use(MirOperand::Char(c))) => Some(MirValue::Char(*c)),
        (Type::Float(FloatTy::F64), MirRvalue::Use(MirOperand::Float(x))) => Some(MirValue::Float(*x)),
        (ty, MirRvalue::Use(MirOperand::Place(MirPlace::Local(src, src_ty))))
            if *src_ty == ty && scalar_copy_type(ty) => Some(MirValue::Local(*src, *src_ty)),
        _ => None,
    }
}

// Element type of a container whose `len` the emitter supports, or `None`.
pub(super) fn len_base_supported(ty: Type) -> bool {
    matches!(
        ty,
        Type::String
            | Type::StrView
            | Type::Vector(_)
            | Type::VectorRef(_)
            | Type::Slice(_)
            | Type::SliceMut(_)
            | Type::MapOf(_)
            | Type::MapRef(_)
    )
}

// Whether a `len` base type probes its moved sentinel before the call.
pub(super) fn len_base_probes(ty: Type) -> bool {
    matches!(ty, Type::String | Type::Vector(_) | Type::MapOf(_) | Type::VectorRef(_))
}

// One initializer field of a struct or enum literal whose value can be
// written without moving an owned local: a unit slot, a scalar literal or
// local, or a string literal (materialised into its own temporary).
pub(super) fn aggregate_field(rvalue: &MirRvalue) -> Option<FieldValue> {
    match rvalue {
        MirRvalue::Use(MirOperand::Unit) => return Some(FieldValue::Unit),
        MirRvalue::Use(MirOperand::Str(text, line, col)) => {
            return Some(FieldValue::Str(Rc::clone(text), *line, *col));
        }
        MirRvalue::Use(operand) => {
            if let Some(value) = operand_scalar_value(operand) {
                return Some(FieldValue::Value(value));
            }
        }
        _ => {}
    }
    // A computed field: a call result, a scalar field read, a nested aggregate
    // literal, or a scalar binary. The chain writes its temporary in source
    // order before the aggregate. A borrowed string (a field or local read)
    // and a negation (which needs the field's own span) keep the tree emitter.
    let ty = field_rvalue_type(rvalue)?;
    // A computed owned string: a call result or a string concatenation. Both
    // materialise an owned temporary the tree emitter writes before the
    // aggregate.
    let owned = matches!(
        rvalue,
        MirRvalue::Call(..) | MirRvalue::FnCall(..)
            | MirRvalue::Binary(_, Kind::Plus, _, Type::String, ..)
    );
    let field_read = matches!(rvalue, MirRvalue::Use(MirOperand::Place(MirPlace::Field(..))));
    if (!owned && ty == Type::String) || (field_read && !scalar_copy_type(ty)) {
        return None;
    }
    temp_step(&[], ty, rvalue, SourceSpan::default()).map(FieldValue::Temp)
}

// The declared type of an aggregate initializer rvalue the chain can own.
fn field_rvalue_type(rvalue: &MirRvalue) -> Option<Type> {
    match rvalue {
        MirRvalue::Use(MirOperand::Place(place @ MirPlace::Field(..))) => {
            field_place_chain(place).map(|(_, _, _, leaf)| leaf)
        }
        MirRvalue::Call(_, _, ret) | MirRvalue::FnCall(_, _, ret) => Some(*ret),
        MirRvalue::Binary(_, _, _, ty, _, _) => Some(*ty),
        MirRvalue::Aggregate(sid, _) => Some(Type::Struct(*sid)),
        MirRvalue::AdtAggregate(name, eid, _, _) => Some(Type::Enum(name, *eid)),
        MirRvalue::VecNew(_, vec_ty, _, _, _) => Some(*vec_ty),
        // A computed scalar field: a negation, a zero-arg clock, or another
        // scalar intrinsic the chain's `temp_step` already renders.
        MirRvalue::Intrinsic("now_ms" | "now_s", _, ty) => Some(*ty),
        _ => None,
    }
}

// Like `aggregate_fields`, but resolving a field that is an owned *temporary*
// an earlier step produced (e.g. a slice result) by moving it into the
// aggregate. A field that aliases a borrowed string (a field read) stays on the
// tree emitter (moving it would alias owner bytes and double-free).
pub(super) fn aggregate_fields_with_own(
    own: &[(&MirPlace, &MirRvalue)],
    fields: &[MirRvalue],
) -> Option<Vec<FieldValue>> {
    fields
        .iter()
        .map(|rvalue| {
            if let MirRvalue::Use(MirOperand::Place(MirPlace::Temp(id, Type::String))) = rvalue {
                let defining = own.iter().find_map(|(t, r)| {
                    matches!(t, MirPlace::Temp(a, Type::String) if *a == *id).then_some(*r)
                })?;
                if matches!(defining, MirRvalue::Use(MirOperand::Place(MirPlace::Field(..)))) {
                    return None;
                }
                return Some(FieldValue::Value(MirValue::Temp(*id, Type::String)));
            }
            aggregate_field(rvalue)
        })
        .collect()
}

pub(super) fn aggregate_fields(fields: &[MirRvalue]) -> Option<Vec<FieldValue>> {
    fields.iter().map(aggregate_field).collect()
}

// One call argument from a MIR operand: a scalar literal/local/temporary, a
// forwarded borrow of a `&T`/`&mut T`/`&Vec[T]` local, a borrow slot, a
// function pointer, or a `string_view` temporary produced by a Step.
pub(super) fn call_arg(operand: &MirOperand) -> Option<CallArg> {
    match operand {
        MirOperand::Borrow { slot, take_address } => Some(CallArg::Borrow {
            slot: *slot,
            take_address: *take_address,
        }),
        MirOperand::FnPtr(id) => Some(CallArg::FnPtr(*id)),
        MirOperand::Place(MirPlace::Local(id, ty))
            if matches!(ty, Type::StructRef(_) | Type::StructMut(_) | Type::VectorRef(_)) =>
        {
            Some(CallArg::Value(MirValue::Local(*id, *ty)))
        }
        // An `atomic` handle is copy-semantics: the callee shares the same cell
        // and no forfeit is needed, so pass the local by value directly.
        MirOperand::Place(MirPlace::Local(id, Type::Atomic)) => {
            Some(CallArg::Value(MirValue::Local(*id, Type::Atomic)))
        }
        // An owned struct local moved into the call (a nested call in a chain
        // has no AST to carry the probe): a struct has no runtime sentinel, so
        // the move is a snapshot temporary plus a forfeit.
        MirOperand::Place(MirPlace::Local(id, Type::Struct(_))) => Some(CallArg::MovedOwned {
            id: *id,
            ty: Type::Struct(match operand {
                MirOperand::Place(MirPlace::Local(_, Type::Struct(sid))) => *sid,
                _ => unreachable!(),
            }),
            probe_line: 0,
            probe_col: 0,
        }),
        MirOperand::Place(MirPlace::Temp(id, Type::StrView)) => {
            Some(CallArg::Value(MirValue::Temp(*id, Type::StrView)))
        }
        // A borrowed string-view local forwarded straight to a `&string`
        // parameter (`f(y)` inside `fn f(y: &string)`): the tree emitter hands
        // the callee `AE_VIEW(v{slot})`.
        MirOperand::Place(MirPlace::Local(id, Type::StrView)) => Some(CallArg::View(*id)),
        // A by-value string literal arrives as a string operand; the tree
        // emitter materialises `ae_str_from` and hands the buffer over.
        MirOperand::Str(text, line, col) => Some(CallArg::Str(Rc::clone(text), *line, *col)),
        // A temporary an earlier chain step produced (a call result fed
        // straight into another call, `f(g())`): the tree emitter passes the
        // temporary by value with no moved probe and no forfeit.
        MirOperand::Place(MirPlace::Temp(id, ty)) => Some(CallArg::Value(MirValue::Temp(*id, *ty))),
        other => operand_scalar_value(other).map(CallArg::Value),
    }
}

// One vector literal element from a lowered element rvalue: a scalar
// literal/local for a generic vector, or a string literal for a string
// vector. Every other element shape keeps the tree emitter for the literal.
pub(super) fn vec_lit_item(rvalue: &MirRvalue, elem_ty: Type) -> Option<VecElem> {
    match rvalue {
        MirRvalue::Use(MirOperand::Str(text, line, col)) if elem_ty == Type::String => {
            Some(VecElem::Str(Rc::clone(text), *line, *col))
        }
        MirRvalue::Use(operand) if scalar_copy_type(elem_ty) => {
            let value = operand_scalar_value(operand)?;
            if mir_value_type(&value) != elem_ty {
                return None;
            }
            Some(VecElem::Value(value))
        }
        _ => None,
    }
}

// One string-concatenation operand: the AST operand supplies the source
// position and the MIR operand supplies the identity the emitter needs; both
// must agree on the shape.
pub(super) fn str_concat_operand(expr: &Expr, operand: &MirOperand) -> Option<StrOperand> {
    match (expr, operand) {
        (Expr::StrLit(text, ..), MirOperand::Str(mir_text, ..)) if text == mir_text.as_ref() => {
            Some(StrOperand::Lit(Rc::clone(mir_text)))
        }
        (Expr::Variable(slot, Type::StrView, ..), MirOperand::Place(MirPlace::Local(operand_slot, Type::StrView)))
            if slot == operand_slot =>
        {
            Some(StrOperand::View(*slot))
        }
        (
            Expr::Variable(slot, Type::String, probe_line, probe_col),
            MirOperand::Place(MirPlace::Local(operand_slot, Type::String)),
        ) if slot == operand_slot => Some(StrOperand::Owned {
            id: *slot,
            probe_line: *probe_line,
            probe_col: *probe_col,
        }),
        (Expr::Field(..), MirOperand::Place(place @ MirPlace::Field(..))) => {
            let (root, base_ty, path, leaf_ty) = field_place_chain(place)?;
            if leaf_ty != Type::String {
                return None;
            }
            Some(StrOperand::FieldView { root, base_ty, path })
        }
        _ => None,
    }
}

// One call argument with the AST argument available for source positions: a
// by-value string local move carries the probe position of the variable
// occurrence; every other shape falls back to the MIR-only classifier.
pub(super) fn call_arg_with_ast(ast: &Argument, operand: &MirOperand) -> Option<CallArg> {
    if let (
        Argument::Value(Expr::Variable(slot, ty, probe_line, probe_col)),
        MirOperand::Place(MirPlace::Local(id, operand_ty)),
    ) = (ast, operand)
        && slot == id
        && ty == operand_ty
    {
        match ty {
            Type::String => {
                return Some(CallArg::MovedString {
                    id: *id,
                    probe_line: *probe_line,
                    probe_col: *probe_col,
                });
            }
            // A struct has no runtime sentinel; its move only hands over the
            // bytes. An enum keeps the tree emitter: its forfeit helper is
            // only emitted when the enum's layout is retained, so a generated
            // call here can name a pruned static function.
            Type::Struct(_) => {
                return Some(CallArg::MovedOwned {
                    id: *id,
                    ty: *ty,
                    probe_line: 0,
                    probe_col: 0,
                });
            }
            Type::Vector(_) | Type::MapOf(_) => {
                return Some(CallArg::MovedOwned {
                    id: *id,
                    ty: *ty,
                    probe_line: *probe_line,
                    probe_col: *probe_col,
                });
            }
            _ => {}
        }
    }
    call_arg(operand)
}

// One aggregate field with the AST field expression available: a by-value
// owned string local carries the probe position of its occurrence.
pub(super) fn aggregate_field_with_ast(value: &Expr, rvalue: &MirRvalue) -> Option<FieldValue> {
    if let (
        Expr::Variable(slot, Type::String, probe_line, probe_col),
        MirRvalue::Use(MirOperand::Place(MirPlace::Local(id, Type::String))),
    ) = (value, rvalue)
        && slot == id
    {
        return Some(FieldValue::MovedString {
            id: *id,
            probe_line: *probe_line,
            probe_col: *probe_col,
        });
    }
    aggregate_field(rvalue)
}

pub(super) fn aggregate_fields_with_ast(values: &[Expr], fields: &[MirRvalue]) -> Option<Vec<FieldValue>> {
    if values.len() != fields.len() {
        return None;
    }
    values
        .iter()
        .zip(fields)
        .map(|(value, rvalue)| aggregate_field_with_ast(value, rvalue))
        .collect()
}
