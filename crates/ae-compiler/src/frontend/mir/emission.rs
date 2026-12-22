//! Extract ordered statement effects after CFG fusion and drop elaboration.
use super::{CfgTerminator, MirBlock, MirOperand, MirPlace, MirRvalue, SourceSpan, Statement, Type};

use crate::frontend::{Expr, FloatTy, IntTy, Kind, Printed};
use std::rc::Rc;

type Slots = Vec<(usize, Type)>;

// Statement shapes that still reach the C backend through the structured
// tree fallback. `AE_MIR_FALLBACK_REPORT=1` prints one line per occurrence so
// the pure-MIR convergence (constitution section 4) can be tracked by count.
fn statement_kind(stmt: &Statement) -> &'static str {
    match stmt {
        Statement::Return(..) => "Return",
        Statement::ReturnField { .. } => "ReturnField",
        Statement::Declare(..) => "Declare",
        Statement::DeclareFromField { .. } => "DeclareFromField",
        Statement::DeclareFromElement { .. } => "DeclareFromElement",
        Statement::Array(..) => "Array",
        Statement::Assign(..) => "Assign",
        Statement::AssignFromField { .. } => "AssignFromField",
        Statement::Store(..) => "Store",
        Statement::Sort(..) => "Sort",
        Statement::Reverse(..) => "Reverse",
        Statement::VecSwap(..) => "VecSwap",
        Statement::VecInsert(..) => "VecInsert",
        Statement::VecRemoveAt(..) => "VecRemoveAt",
        Statement::StrVecPush(..) => "StrVecPush",
        Statement::StrVecPop(..) => "StrVecPop",
        Statement::StrVecStore(..) => "StrVecStore",
        Statement::GVecPush(..) => "GVecPush",
        Statement::GVecPop(..) => "GVecPop",
        Statement::GVecStore(..) => "GVecStore",
        Statement::SliceStore(..) => "SliceStore",
        Statement::FieldStore(..) => "FieldStore",
        Statement::Print(..) => "Print",
        Statement::Assert(..) => "Assert",
        Statement::If(..) => "If",
        Statement::While(..) => "While",
        Statement::For(..) => "For",
        Statement::ForTokens(..) => "ForTokens",
        Statement::ResetTokens(..) => "ResetTokens",
        Statement::AdvanceTokens(..) => "AdvanceTokens",
        Statement::Match(..) => "Match",
        Statement::BindPayload(..) => "BindPayload",
        Statement::TakePropagationPayload(..) => "TakePropagationPayload",
        Statement::MapPut(..) => "MapPut",
        Statement::Propagate(..) => "Propagate",
        Statement::Break => "Break",
        Statement::Continue(..) => "Continue",
        Statement::Exit(..) => "Exit",
        Statement::Frees(..) => "Frees",
        Statement::Unsafe(..) => "Unsafe",
        Statement::PtrStore(..) => "PtrStore",
        Statement::AtomicStore(..) => "AtomicStore",
        Statement::SharedSet(..) => "SharedSet",
        Statement::ChanClose(..) => "ChanClose",
        Statement::TaskSpawn(..) => "TaskSpawn",
        Statement::TaskYield => "TaskYield",
        Statement::ScopeSpawn(..) => "ScopeSpawn",
        Statement::PoolSpawn(..) => "PoolSpawn",
        Statement::VecPushField(..) => "VecPushField",
        Statement::VecPopField(..) => "VecPopField",
        Statement::VecStoreField(..) => "VecStoreField",
        Statement::VecSortField(..) => "VecSortField",
    }
}

// Coarse source shape of a value-producing statement, so the fallback report
// says which construct still needs a MIR effect.
fn expr_kind(expr: &Expr) -> &'static str {
    match expr {
        Expr::Number(_) => "Number",
        Expr::FloatLit(_) => "FloatLit",
        Expr::BoolLit(_) => "BoolLit",
        Expr::CharLit(_) => "CharLit",
        Expr::StrLit(..) => "StrLit",
        Expr::Variable(..) => "Variable",
        Expr::Binary(..) => "Binary",
        Expr::Call(..) => "Call",
        Expr::FnCall(..) => "FnCall",
        Expr::Field(..) => "Field",
        Expr::StructLit(..) => "StructLit",
        Expr::EnumLit(..) => "EnumLit",
        Expr::VecLit(..) => "VecLit",
        Expr::Index(..) => "Index",
        Expr::VecIndex(..) => "VecIndex",
        _ => "Other",
    }
}

fn report_fallback(stmt: &Statement) {
    if std::env::var_os("AE_MIR_FALLBACK_REPORT").is_none() {
        return;
    }
    let detail = match stmt {
        Statement::Declare(_, expr) | Statement::Assign(_, expr, _) | Statement::Print(Printed::Expr(expr)) => {
            let kind = expr_kind(expr);
            if kind == "Other" {
                // Name the concrete expression variant for the remaining bulk.
                let text = format!("{expr:?}");
                text.split(|c| c == '(' || c == ' ' || c == '{').next().unwrap_or("Other").to_owned()
            } else {
                kind.to_owned()
            }
        }
        _ => String::new(),
    };
    if detail.is_empty() {
        eprintln!("MIR_FALLBACK {}", statement_kind(stmt));
    } else {
        eprintln!("MIR_FALLBACK {}:{}", statement_kind(stmt), detail);
    }
}

/// A scalar value carried by a `Declare`/`Assign` effect. Every variant is
/// self-contained: the C emitter writes it without consulting the statement.
#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum MirValue {
    Int(i64),
    Bool(bool),
    Char(char),
    Float(f64),
    Local(usize, Type),
    // A value computed by an earlier `Step` in the same statement.
    Temp(usize, Type),
}

fn scalar_copy_type(ty: Type) -> bool {
    matches!(ty, Type::Int(_) | Type::Float(_) | Type::Bool | Type::Char)
}

// A scalar local binding is the MIR face of `let x = <scalar>` and
// `x = <scalar>`: the target is a scalar local and the rvalue is a literal or
// a scalar local copy. Type agreement is checked when the effect is built, so
// a malformed binding is an internal error rather than a silent fallback.
fn scalar_local_binding(target: &MirPlace, rvalue: &MirRvalue) -> bool {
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
fn scalar_shaped_expr(expr: &Expr) -> bool {
    match expr {
        Expr::Number(_) | Expr::BoolLit(_) | Expr::CharLit(_) | Expr::FloatLit(_) => true,
        Expr::Variable(_, ty, ..) => scalar_copy_type(*ty),
        _ => false,
    }
}

fn string_literal_value(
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
fn scalar_operand_value(operand: &MirOperand, elem_ty: Type) -> Option<MirValue> {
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
fn field_target_matches(target: &MirPlace, id: usize, path: &[(String, Type)]) -> bool {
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
fn field_read_binding(target: &MirPlace, rvalue: &MirRvalue) -> bool {
    matches!(
        (target, rvalue),
        (MirPlace::Local(_, ty), MirRvalue::Use(MirOperand::Place(MirPlace::Field(..))))
            if scalar_copy_type(*ty)
    )
}

// Split a field place into its root local, the root's type, the (name, type)
// steps in source order, and the leaf field type.
fn field_place_chain(place: &MirPlace) -> Option<(usize, Type, Vec<(String, Type)>, Type)> {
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

// A scalar binary binding: `let x = a <op> b` / `x = a <op> b` whose binding
// target is the scalar local itself (the optimizer folded the temporary into
// the local). Result type and operand type are checked when the effect is
// built.
fn binary_binding(target: &MirPlace, rvalue: &MirRvalue) -> bool {
    matches!(
        (target, rvalue),
        (MirPlace::Local(_, ty), MirRvalue::Binary(..)) if scalar_copy_type(*ty)
    )
}

// The scalar type an operand renders as, when it is a literal or a scalar
// local (the operand forms the MIR effect emitter can write directly).
fn operand_scalar_type(operand: &MirOperand) -> Option<Type> {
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
fn call_binding(target: &MirPlace, rvalue: &MirRvalue) -> bool {
    matches!(
        (target, rvalue),
        (MirPlace::Local(_, ty), MirRvalue::Call(..) | MirRvalue::FnCall(..))
            if scalar_copy_type(*ty)
    )
}

fn operand_scalar_value(operand: &MirOperand) -> Option<MirValue> {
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
fn mir_value_type(value: &MirValue) -> Type {
    match value {
        MirValue::Int(_) => Type::Int(IntTy::I64),
        MirValue::Bool(_) => Type::Bool,
        MirValue::Char(_) => Type::Char,
        MirValue::Float(_) => Type::Float(FloatTy::F64),
        MirValue::Local(_, ty) | MirValue::Temp(_, ty) => *ty,
    }
}

// One temporary computation inside a statement's effect chain. `Copy` needs
// no C temporary; the others write one in source evaluation order.
#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum TempExpr {
    Copy(MirValue),
    FieldRead { ty: Type, root: usize, base_ty: Type, path: Vec<(String, Type)> },
    Binary { ty: Type, lhs: MirValue, op: Kind, rhs: MirValue, line: usize, col: usize },
    Call { ty: Type, callee: CallCallee, args: Vec<MirValue> },
    Negate { ty: Type, value: MirValue, line: usize, col: usize },
    Length { src: usize, base_ty: Type, probe_line: usize, probe_col: usize, line: usize, col: usize },
    Bytes { src: usize, elem: usize, probe_line: usize, probe_col: usize, line: usize, col: usize },
    StringSlice {
        src: usize,
        probe_line: usize,
        probe_col: usize,
        start: MirValue,
        end: MirValue,
        line: usize,
        col: usize,
    },
}

// `slice(src, start, end)` over an owned string local lowers to a `slice`
// intrinsic temporary followed by the destination local. The probe position
// comes from the source variable occurrence, the slice trap position from the
// slice expression itself (both recorded on the binding at lowering).
fn slice_reading(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    release_old: bool,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    let [(MirPlace::Temp(_, _), MirRvalue::Intrinsic("slice", args, slice_ty)), (MirPlace::Local(dest, dest_ty), MirRvalue::Use(MirOperand::Place(MirPlace::Temp(_temp, temp_ty))))] =
        own
    else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty || *temp_ty != ty || *slice_ty != ty || ty != Type::String {
        return Ok(None);
    }
    let span = spans.first().copied().unwrap_or_default();
    if span.line == 0 || span.base_line == 0 {
        return Ok(None);
    }
    let [MirOperand::Place(MirPlace::Local(src, Type::String)), start_op, end_op] = args.as_slice() else {
        return Ok(None);
    };
    let (Some(start), Some(end)) = (operand_scalar_value(start_op), operand_scalar_value(end_op)) else {
        return Ok(None);
    };
    if !matches!(mir_value_type(&start), Type::Int(_)) || !matches!(mir_value_type(&end), Type::Int(_)) {
        return Ok(None);
    }
    Ok(Some(MirStmt::StringSlice {
        id,
        declare,
        release_old,
        src: *src,
        probe_line: span.base_line,
        probe_col: span.base_col,
        start,
        end,
        line: span.line,
        col: span.col,
    }))
}

// `let n = len(s)` / `n = len(s)` over a container local lowers to a `len`
// intrinsic temporary followed by the destination local. The C emitter
// reproduces the moved-container probe (at the variable's span) and the
// length call (at the `len(...)` span).
fn len_reading(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    let [(MirPlace::Temp(_, _), MirRvalue::Intrinsic("len", args, len_ty)), (MirPlace::Local(dest, dest_ty), MirRvalue::Use(MirOperand::Place(MirPlace::Temp(_temp, temp_ty))))] =
        own
    else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty || *temp_ty != ty || *len_ty != ty || ty != Type::Int(IntTy::I64) {
        return Ok(None);
    }
    let span = spans.first().copied().unwrap_or_default();
    if span.line == 0 {
        return Ok(None);
    }
    let [MirOperand::Place(MirPlace::Local(src, base_ty))] = args.as_slice() else {
        return Ok(None);
    };
    if !len_base_supported(*base_ty) || (len_base_probes(*base_ty) && span.base_line == 0) {
        return Ok(None);
    }
    Ok(Some(MirStmt::Length {
        id,
        declare,
        src: *src,
        base_ty: *base_ty,
        probe_line: span.base_line,
        probe_col: span.base_col,
        line: span.line,
        col: span.col,
    }))
}

// `let b = bytes(s)` / `b = bytes(s)` over an owned string local lowers to a
// `bytes` intrinsic temporary (a `Vec[i64]` byte buffer) followed by the
// destination local. The probe uses the source variable's span.
fn bytes_reading(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    release_old: bool,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    let [(MirPlace::Temp(_, _), MirRvalue::Intrinsic("bytes", args, bytes_ty)), (MirPlace::Local(dest, dest_ty), MirRvalue::Use(MirOperand::Place(MirPlace::Temp(_temp, temp_ty))))] =
        own
    else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty || *temp_ty != ty || *bytes_ty != ty {
        return Ok(None);
    }
    let Type::Vector(elem) = ty else {
        return Ok(None);
    };
    let span = spans.first().copied().unwrap_or_default();
    if span.line == 0 || span.base_line == 0 {
        return Ok(None);
    }
    let [MirOperand::Place(MirPlace::Local(src, Type::String))] = args.as_slice() else {
        return Ok(None);
    };
    Ok(Some(MirStmt::Bytes {
        id,
        declare,
        release_old,
        src: *src,
        elem,
        probe_line: span.base_line,
        probe_col: span.base_col,
        line: span.line,
        col: span.col,
    }))
}

// `let x = -a` / `x = -a` lowers to a `neg` intrinsic temporary followed by
// the destination local. Scalar literal or local operands emit the checked
// negation (or float sign flip) with the negation expression's span.
fn negate_reading(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    _block: usize,
) -> Result<Option<MirStmt>, String> {
    let [(MirPlace::Temp(_, _), MirRvalue::Intrinsic("neg", args, neg_ty)), (MirPlace::Local(dest, dest_ty), MirRvalue::Use(MirOperand::Place(MirPlace::Temp(_temp, temp_ty))))] =
        own
    else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty || *temp_ty != ty || *neg_ty != ty {
        return Ok(None);
    }
    if !matches!(ty, Type::Int(_) | Type::Float(_)) {
        return Ok(None);
    }
    let span = spans.first().copied().unwrap_or_default();
    if span.line == 0 {
        return Ok(None);
    }
    let [operand] = args.as_slice() else {
        return Ok(None);
    };
    let Some(value) = operand_scalar_value(operand) else {
        return Ok(None);
    };
    if mir_value_type(&value) != ty {
        return Err("internal: inconsistent MIR negation".to_owned());
    }
    Ok(Some(MirStmt::Negate { id, declare, ty, value, line: span.line, col: span.col }))
}

// Element type of a container whose `len` the emitter supports, or `None`.
fn len_base_supported(ty: Type) -> bool {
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
fn len_base_probes(ty: Type) -> bool {
    matches!(ty, Type::String | Type::Vector(_) | Type::MapOf(_) | Type::VectorRef(_))
}

// Convert every binding into a `Step` in source order; `None` when any
// binding is not a scalar computation the chain emitter owns.
fn steps_prefix(bindings: &[(&MirPlace, &MirRvalue)], spans: &[SourceSpan]) -> Option<Vec<MirStmt>> {
    let mut steps = Vec::with_capacity(bindings.len());
    for (index, (target, rvalue)) in bindings.iter().enumerate() {
        let MirPlace::Temp(temp, ty) = target else {
            return None;
        };
        // A string slice probes its base variable before evaluating its
        // bounds; when an earlier step computed a bound, emitting the probe
        // with the slice would report in the wrong order, so keep the tree
        // emitter for that shape.
        if index > 0 && matches!(rvalue, MirRvalue::Intrinsic("slice", ..)) {
            return None;
        }
        let span = spans.get(index).copied().unwrap_or_default();
        let expr = temp_step(*ty, rvalue, span)?;
        steps.push(MirStmt::Step { temp: *temp, ty: *ty, expr });
    }
    Some(steps)
}

fn temp_step(ty: Type, rvalue: &MirRvalue, span: SourceSpan) -> Option<TempExpr> {
    match rvalue {
        MirRvalue::Use(operand) => {
            if let MirOperand::Place(place @ MirPlace::Field(..)) = operand {
                let (root, base_ty, path, leaf_ty) = field_place_chain(place)?;
                if leaf_ty != ty {
                    return None;
                }
                return Some(TempExpr::FieldRead { ty, root, base_ty, path });
            }
            let value = operand_scalar_value(operand)?;
            if mir_value_type(&value) != ty {
                return None;
            }
            Some(TempExpr::Copy(value))
        }
        MirRvalue::Binary(lhs_op, op, rhs_op, result_ty, line, col) => {
            if *result_ty != ty {
                return None;
            }
            let (Some(operand_ty), Some(lhs), Some(rhs)) = (
                operand_scalar_type(lhs_op),
                operand_scalar_value(lhs_op),
                operand_scalar_value(rhs_op),
            ) else {
                return None;
            };
            if operand_scalar_type(rhs_op) != Some(operand_ty) {
                return None;
            }
            Some(TempExpr::Binary { ty, lhs, op: op.clone(), rhs, line: *line, col: *col })
        }
        // A unit-returning call produces no C value; the tree emitter writes
        // it as a bare statement, so it stays on the fallback.
        MirRvalue::Call(fn_id, args, ret) => {
            if *ret != ty || ty == Type::Unit {
                return None;
            }
            let args = args.iter().map(operand_scalar_value).collect::<Option<Vec<_>>>()?;
            Some(TempExpr::Call { ty, callee: CallCallee::Function(*fn_id), args })
        }
        MirRvalue::FnCall(fn_id, args, ret) => {
            if *ret != ty || ty == Type::Unit {
                return None;
            }
            let args = args.iter().map(operand_scalar_value).collect::<Option<Vec<_>>>()?;
            Some(TempExpr::Call { ty, callee: CallCallee::Closure(*fn_id), args })
        }
        MirRvalue::Intrinsic("neg", args, ret) => {
            let [operand] = args.as_slice() else {
                return None;
            };
            if *ret != ty || !matches!(ty, Type::Int(_) | Type::Float(_)) || span.line == 0 {
                return None;
            }
            let value = operand_scalar_value(operand)?;
            if mir_value_type(&value) != ty {
                return None;
            }
            Some(TempExpr::Negate { ty, value, line: span.line, col: span.col })
        }
        MirRvalue::Intrinsic("len", args, ret) => {
            let [MirOperand::Place(MirPlace::Local(src, base_ty))] = args.as_slice() else {
                return None;
            };
            if *ret != ty || ty != Type::Int(IntTy::I64) || !len_base_supported(*base_ty) || span.line == 0 {
                return None;
            }
            if len_base_probes(*base_ty) && span.base_line == 0 {
                return None;
            }
            Some(TempExpr::Length {
                src: *src,
                base_ty: *base_ty,
                probe_line: span.base_line,
                probe_col: span.base_col,
                line: span.line,
                col: span.col,
            })
        }
        MirRvalue::Intrinsic("bytes", args, ret) => {
            let [MirOperand::Place(MirPlace::Local(src, Type::String))] = args.as_slice() else {
                return None;
            };
            let Type::Vector(elem) = ty else {
                return None;
            };
            if *ret != ty || span.line == 0 || span.base_line == 0 {
                return None;
            }
            Some(TempExpr::Bytes {
                src: *src,
                elem,
                probe_line: span.base_line,
                probe_col: span.base_col,
                line: span.line,
                col: span.col,
            })
        }
        MirRvalue::Intrinsic("slice", args, ret) => {
            let [MirOperand::Place(MirPlace::Local(src, Type::String)), start_op, end_op] = args.as_slice() else {
                return None;
            };
            if *ret != ty || ty != Type::String || span.line == 0 || span.base_line == 0 {
                return None;
            }
            let start = operand_scalar_value(start_op)?;
            let end = operand_scalar_value(end_op)?;
            if !matches!(mir_value_type(&start), Type::Int(_)) || !matches!(mir_value_type(&end), Type::Int(_)) {
                return None;
            }
            Some(TempExpr::StringSlice {
                src: *src,
                probe_line: span.base_line,
                probe_col: span.base_col,
                start,
                end,
                line: span.line,
                col: span.col,
            })
        }
        _ => None,
    }
}

// A statement with several bindings: emit each temporary in source order and
// then the destination's final effect over locals and computed temporaries.
// Span-carrying forms (`len`, negation, slices, bytes) are handled by their
// own readers before this runs.
fn chain_effect(
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    id: usize,
    ty: Type,
    declare: bool,
    release_old: bool,
    block: usize,
) -> Result<Option<MirStmt>, String> {
    let Some((MirPlace::Local(dest, dest_ty), last)) = own.last() else {
        return Ok(None);
    };
    if *dest != id || *dest_ty != ty {
        return Err(format!("internal: inconsistent MIR chain destination in block {block}"));
    }
    let Some(mut steps) = steps_prefix(&own[..own.len() - 1], &spans[..spans.len() - 1]) else {
        return Ok(None);
    };
    let final_effect = match last {
        MirRvalue::Use(operand) => {
            if let MirOperand::Place(place @ MirPlace::Field(..)) = operand {
                let Some((root, base_ty, path, leaf_ty)) = field_place_chain(place) else {
                    return Ok(None);
                };
                if leaf_ty != ty {
                    return Err(format!("internal: inconsistent MIR field read in block {block}"));
                }
                MirStmt::FieldRead { id, declare, ty, root, base_ty, path }
            } else {
                // A computed temporary of the destination's type (e.g. a
                // string slice or bytes buffer) stores directly; an owned
                // overwrite must release the old value first, which this
                // effect does not carry, so that shape stays on the fallback.
                let value = match operand {
                    MirOperand::Place(MirPlace::Temp(k, k_ty)) if *k_ty == ty => MirValue::Temp(*k, *k_ty),
                    _ => {
                        let Some(value) = operand_scalar_value(operand) else {
                            return Ok(None);
                        };
                        if !scalar_copy_type(ty) {
                            return Ok(None);
                        }
                        value
                    }
                };
                if mir_value_type(&value) != ty {
                    return Err(format!("internal: inconsistent MIR value in block {block}"));
                }
                if !declare && release_old && !scalar_copy_type(ty) {
                    return Ok(None);
                }
                if declare {
                    MirStmt::Declare { id, ty, value }
                } else {
                    MirStmt::Assign { id, value }
                }
            }
        }
        MirRvalue::Binary(lhs_op, op, rhs_op, result_ty, line, col) => {
            if *result_ty != ty {
                return Err(format!("internal: inconsistent MIR binary in block {block}"));
            }
            let (Some(operand_ty), Some(lhs), Some(rhs)) = (
                operand_scalar_type(lhs_op),
                operand_scalar_value(lhs_op),
                operand_scalar_value(rhs_op),
            ) else {
                return Ok(None);
            };
            if operand_scalar_type(rhs_op) != Some(operand_ty) {
                return Err(format!("internal: inconsistent MIR binary in block {block}"));
            }
            MirStmt::Binary { id, declare, ty, lhs, op: op.clone(), rhs, line: *line, col: *col }
        }
        MirRvalue::Call(fn_id, args, ret) | MirRvalue::FnCall(fn_id, args, ret) => {
            if *ret != ty {
                return Err(format!("internal: inconsistent MIR call in block {block}"));
            }
            if ty == Type::Unit {
                return Ok(None);
            }
            let callee = if matches!(last, MirRvalue::Call(..)) {
                CallCallee::Function(*fn_id)
            } else {
                CallCallee::Closure(*fn_id)
            };
            let Some(args) = args.iter().map(operand_scalar_value).collect::<Option<Vec<_>>>() else {
                return Ok(None);
            };
            MirStmt::Call { id, declare, ty, callee, args }
        }
        _ => return Ok(None),
    };
    steps.push(final_effect);
    Ok(Some(MirStmt::Seq(steps)))
}

fn scalar_local_value(ty: Type, rvalue: &MirRvalue) -> Option<MirValue> {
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

/// Which callee a `Call` effect invokes: a named function (`ae_fn_*` or an
/// extern C name) or a closure value held in a local.
#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum CallCallee {
    Function(usize),
    Closure(usize),
}

/// Condition of an `assert` effect: a folded literal or a bool local.
#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum AssertCond {
    Bool(bool),
    Local(usize),
    Temp(usize),
}

#[derive(Debug, PartialEq)]
pub(in crate::frontend) enum MirStmt {
    Releases(Slots),
    PrintInt(i64),
    PrintBool(bool),
    PrintChar(char),
    PrintText(Rc<str>),
    PrintScalar { ty: Type, value: MirValue },
    Declare { id: usize, ty: Type, value: MirValue },
    Assign { id: usize, value: MirValue },
    DeclareStr { id: usize, text: Rc<str>, line: usize, col: usize },
    AssignStr { id: usize, text: Rc<str>, line: usize, col: usize, release_old: bool },
    Assert { value: AssertCond, line: usize, col: usize },
    PushScalar { id: usize, elem_ty: Type, value: MirValue, line: usize, col: usize },
    PushStr { id: usize, text: Rc<str>, text_line: usize, text_col: usize, line: usize, col: usize },
    VecPop { id: usize, elem_ty: Type, line: usize, col: usize },
    BindPayload { id: usize, subject: usize, path: Vec<(usize, usize)>, ty: Type },
    FieldStoreScalar { id: usize, path: Vec<(String, Type)>, base_ty: Type, fty: Type, value: MirValue },
    FieldRead { id: usize, declare: bool, ty: Type, root: usize, base_ty: Type, path: Vec<(String, Type)> },
    Binary { id: usize, declare: bool, ty: Type, lhs: MirValue, op: Kind, rhs: MirValue, line: usize, col: usize },
    Call { id: usize, declare: bool, ty: Type, callee: CallCallee, args: Vec<MirValue> },
    Negate { id: usize, declare: bool, ty: Type, value: MirValue, line: usize, col: usize },
    Length { id: usize, declare: bool, src: usize, base_ty: Type, probe_line: usize, probe_col: usize, line: usize, col: usize },
    Bytes { id: usize, declare: bool, release_old: bool, src: usize, elem: usize, probe_line: usize, probe_col: usize, line: usize, col: usize },
    StringSlice {
        id: usize,
        declare: bool,
        release_old: bool,
        src: usize,
        probe_line: usize,
        probe_col: usize,
        start: MirValue,
        end: MirValue,
        line: usize,
        col: usize,
    },
    // A temporary computation feeding the statement's final effect.
    Step { temp: usize, ty: Type, expr: TempExpr },
    // A chain of `Step`s followed by the statement's final effect.
    Seq(Vec<MirStmt>),
    ResetTokens { cursor: usize, iteration: usize },
    AdvanceTokens { cursor: usize, element: usize, advanced: usize },
}

#[derive(Default)]
pub(in crate::frontend) struct BlockEmission {
    // Each offset counts preceding fallback statements. Equal offsets preserve
    // the order of consecutive effects.
    pub(in crate::frontend) effects: Vec<(usize, MirStmt)>,
    pub(in crate::frontend) deferred: Slots,
}

// Build the MIR effect of one statement from that statement's own bindings
// only. `Ok(None)` keeps the statement on the structured-tree fallback; a
// binding shape that contradicts the statement is an internal inconsistency.
fn extract_effect(
    stmt: &Statement,
    own: &[(&MirPlace, &MirRvalue)],
    spans: &[SourceSpan],
    block: usize,
) -> Result<Option<MirStmt>, String> {
    match stmt {
        Statement::Print(Printed::Text(expected)) => {
            let mismatch = || format!("internal: inconsistent MIR print in block {block}");
            let [(MirPlace::Temp(_, _), MirRvalue::Intrinsic("print", operands, Type::Int(IntTy::I64)))] = own else {
                return Err(mismatch());
            };
            let [MirOperand::Str(text, 0, 0)] = operands.as_slice() else {
                return Err(mismatch());
            };
            if text.as_ref() != expected.as_str() {
                return Err(mismatch());
            }
            Ok(Some(MirStmt::PrintText(Rc::clone(text))))
        }
        Statement::Print(Printed::Expr(expr @ (Expr::Number(_) | Expr::BoolLit(_) | Expr::CharLit(_)))) => {
            let mismatch = || format!("internal: inconsistent MIR print_scalar in block {block}");
            let [(MirPlace::Temp(_, target), MirRvalue::Intrinsic("print_scalar", args, ty))] = own else {
                return Err(mismatch());
            };
            if target != ty {
                return Err(mismatch());
            }
            let effect = match (expr, args.as_slice(), ty) {
                (Expr::Number(n), [MirOperand::Int(v)], Type::Int(IntTy::I64)) if n == v => MirStmt::PrintInt(*v),
                (Expr::BoolLit(b), [MirOperand::Bool(v)], Type::Bool) if b == v => MirStmt::PrintBool(*v),
                (Expr::CharLit(c), [MirOperand::Char(v)], Type::Char) if c == v => MirStmt::PrintChar(*v),
                _ => return Err(mismatch()),
            };
            Ok(Some(effect))
        }
        // A non-literal print: the last binding is the `print_value` effect
        // over its operand. A scalar literal or scalar local with no
        // preceding temporaries emits the print from MIR; everything else
        // keeps the tree emitter.
        Statement::Print(Printed::Expr(_)) => {
            let Some((MirPlace::Temp(_, target), MirRvalue::Intrinsic("print_value", args, ty)))
                = own.last() else {
                return Err(format!("internal: inconsistent MIR print_value in block {block}"));
            };
            let [operand] = args.as_slice() else {
                return Err(format!("internal: inconsistent MIR print_value in block {block}"));
            };
            if target != ty {
                return Err(format!("internal: inconsistent MIR print_value in block {block}"));
            }
            if own.len() > 1 {
                let Some(value) = operand_scalar_value(operand) else {
                    return Ok(None);
                };
                if mir_value_type(&value) != *ty {
                    return Err(format!("internal: inconsistent MIR print_value in block {block}"));
                }
                let Some(mut steps) = steps_prefix(&own[..own.len() - 1], &spans[..spans.len() - 1]) else {
                    return Ok(None);
                };
                steps.push(MirStmt::PrintScalar { ty: *ty, value });
                return Ok(Some(MirStmt::Seq(steps)));
            }
            Ok(scalar_operand_value(operand, *ty).map(|value| MirStmt::PrintScalar { ty: *ty, value }))
        }
        // `let x = <value>` / `x = <value>`: the statement's last binding is
        // the destination local. A single-binding statement converts; a
        // statement that lowered sub-expression temporaries first keeps the
        // tree emitter.
        Statement::Declare(id, expr) | Statement::Assign(id, expr, _) => {
            let declare = matches!(stmt, Statement::Declare(..));
            let release_old = matches!(stmt, Statement::Assign(_, _, true));
            let Some((MirPlace::Local(target, ty), rvalue)) = own.last() else {
                if scalar_shaped_expr(expr) || matches!(expr, Expr::StrLit(..)) {
                    return Err(format!("internal: inconsistent MIR binding in block {block}"));
                }
                return Ok(None);
            };
            if target != id {
                return Err(format!("internal: inconsistent MIR binding in block {block}"));
            }
            if own.len() > 1 {
                if let Some(effect) = negate_reading(own, spans, *id, *ty, declare, block)? {
                    return Ok(Some(effect));
                }
                if let Some(effect) = len_reading(own, spans, *id, *ty, declare, block)? {
                    return Ok(Some(effect));
                }
                if let Some(effect) = bytes_reading(own, spans, *id, *ty, declare, release_old, block)? {
                    return Ok(Some(effect));
                }
                if let Some(effect) = slice_reading(own, spans, *id, *ty, declare, release_old, block)? {
                    return Ok(Some(effect));
                }
                return chain_effect(own, spans, *id, *ty, declare, release_old, block);
            }
            let place = MirPlace::Local(*target, *ty);
            if scalar_local_binding(&place, rvalue) {
                let Some(value) = scalar_local_value(*ty, rvalue) else {
                    return Err(format!("internal: inconsistent MIR scalar binding in block {block}"));
                };
                let effect = if declare {
                    MirStmt::Declare { id: *id, ty: *ty, value }
                } else {
                    MirStmt::Assign { id: *id, value }
                };
                return Ok(Some(effect));
            }
            if field_read_binding(&place, rvalue) {
                let MirRvalue::Use(MirOperand::Place(field_place)) = rvalue else {
                    unreachable!("field_read_binding admits only place reads");
                };
                let Some((root, base_ty, path, leaf_ty)) = field_place_chain(field_place) else {
                    return Ok(None);
                };
                if leaf_ty != *ty {
                    return Err(format!("internal: inconsistent MIR field read in block {block}"));
                }
                return Ok(Some(MirStmt::FieldRead {
                    id: *id,
                    declare,
                    ty: *ty,
                    root,
                    base_ty,
                    path,
                }));
            }
            if binary_binding(&place, rvalue) {
                let MirRvalue::Binary(lhs_op, op, rhs_op, result_ty, line, col) = rvalue else {
                    unreachable!("binary_binding admits only binary rvalues");
                };
                if result_ty != ty {
                    return Err(format!("internal: inconsistent MIR binary in block {block}"));
                }
                let (Some(operand_ty), Some(lhs), Some(rhs)) = (
                    operand_scalar_type(lhs_op),
                    operand_scalar_value(lhs_op),
                    operand_scalar_value(rhs_op),
                ) else {
                    return Ok(None);
                };
                if operand_scalar_type(rhs_op) != Some(operand_ty) {
                    return Err(format!("internal: inconsistent MIR binary in block {block}"));
                }
                return Ok(Some(MirStmt::Binary {
                    id: *id,
                    declare,
                    ty: *ty,
                    lhs,
                    op: op.clone(),
                    rhs,
                    line: *line,
                    col: *col,
                }));
            }
            if call_binding(&place, rvalue) {
                let (callee, call_args, ret_ty) = match rvalue {
                    MirRvalue::Call(fn_id, args, ret) => (CallCallee::Function(*fn_id), args, ret),
                    MirRvalue::FnCall(fn_id, args, ret) => (CallCallee::Closure(*fn_id), args, ret),
                    _ => unreachable!("call_binding admits only call rvalues"),
                };
                if ret_ty != ty {
                    return Err(format!("internal: inconsistent MIR call in block {block}"));
                }
                let mut args = Vec::with_capacity(call_args.len());
                for operand in call_args {
                    let Some(value) = operand_scalar_value(operand) else {
                        return Ok(None);
                    };
                    args.push(value);
                }
                return Ok(Some(MirStmt::Call {
                    id: *id,
                    declare,
                    ty: *ty,
                    callee,
                    args,
                }));
            }
            if let Expr::StrLit(expected, line, col) = expr {
                let Some((text, tline, tcol)) = string_literal_value(*id, expected, *line, *col, &place, rvalue)
                else {
                    return Err(format!("internal: inconsistent MIR string binding in block {block}"));
                };
                let effect = if declare {
                    MirStmt::DeclareStr { id: *id, text, line: tline, col: tcol }
                } else {
                    MirStmt::AssignStr { id: *id, text, line: tline, col: tcol, release_old }
                };
                return Ok(Some(effect));
            }
            if scalar_shaped_expr(expr) || matches!(expr, Expr::StrLit(..)) {
                return Err(format!("internal: inconsistent MIR binding in block {block}"));
            }
            Ok(None)
        }
        // A scalar field written with a scalar literal or scalar local emits
        // from MIR; every other field store keeps the tree emitter.
        Statement::FieldStore(id, path, fty, _, base_ty, _) => {
            let Some((target, rvalue)) = own.last() else {
                return Err(format!("internal: inconsistent MIR field store in block {block}"));
            };
            if !field_target_matches(target, *id, path) {
                return Err(format!("internal: inconsistent MIR field store in block {block}"));
            }
            if own.len() > 1 || !scalar_copy_type(*fty) {
                return Ok(None);
            }
            let Some(value) = scalar_local_value(*fty, rvalue) else {
                return Ok(None);
            };
            Ok(Some(MirStmt::FieldStoreScalar {
                id: *id,
                path: path.clone(),
                base_ty: *base_ty,
                fty: *fty,
                value,
            }))
        }
        // `BindPayload` lowers to exactly one `bind_payload` binding: the
        // destination slot, the match subject, then (variant, index) pairs.
        Statement::BindPayload(bid, subject, path, ty) => {
            let mismatch = || format!("internal: inconsistent MIR bind_payload in block {block}");
            let [(_, MirRvalue::Intrinsic("bind_payload", args, _))] = own else {
                return Err(mismatch());
            };
            if args.len() != 2 + 2 * path.len() {
                return Err(mismatch());
            }
            let matches_slot = matches!(
                &args[0],
                MirOperand::Place(MirPlace::Local(id, place_ty)) if id == bid && place_ty == ty
            );
            let matches_subject = matches!(&args[1], MirOperand::Int(v) if *v == *subject as i64);
            if !matches_slot || !matches_subject {
                return Err(mismatch());
            }
            for (step, (variant, index)) in path.iter().enumerate() {
                let pair = (&args[2 + step * 2], &args[3 + step * 2]);
                let ok = matches!(pair.0, MirOperand::Int(v) if *v == *variant as i64)
                    && matches!(pair.1, MirOperand::Int(v) if *v == *index as i64);
                if !ok {
                    return Err(mismatch());
                }
            }
            Ok(Some(MirStmt::BindPayload { id: *bid, subject: *subject, path: path.clone(), ty: *ty }))
        }
        // A string-literal push on a string vector emits from the MIR `push`
        // binding; view, owned-string, complex and non-scalar pushes keep the
        // tree emitter.
        Statement::StrVecPush(id, value, line, col, borrowed) => {
            let mismatch = || format!("internal: inconsistent MIR push in block {block}");
            let Some((_, MirRvalue::Intrinsic("push", args, _))) = own.last() else {
                return Err(mismatch());
            };
            let [MirOperand::Place(MirPlace::Local(vid, _)), operand] = args.as_slice() else {
                return Err(mismatch());
            };
            if vid != id {
                return Err(mismatch());
            }
            if own.len() > 1 {
                return Ok(None);
            }
            let (Expr::StrLit(expected, text_line, text_col), MirOperand::Str(text, tline, tcol), false) =
                (value, operand, borrowed)
            else {
                return Ok(None);
            };
            if text.as_ref() != expected.as_str() || tline != text_line || tcol != text_col {
                return Ok(None);
            }
            Ok(Some(MirStmt::PushStr {
                id: *id,
                text: Rc::clone(text),
                text_line: *tline,
                text_col: *tcol,
                line: *line,
                col: *col,
            }))
        }
        Statement::GVecPush(id, _, elem_ty, line, col) => {
            let mismatch = || format!("internal: inconsistent MIR push in block {block}");
            let Some((_, MirRvalue::Intrinsic("push", args, _))) = own.last() else {
                return Err(mismatch());
            };
            let [MirOperand::Place(MirPlace::Local(vid, _)), value] = args.as_slice() else {
                return Err(mismatch());
            };
            if vid != id {
                return Err(mismatch());
            }
            if own.len() > 1 {
                return Ok(None);
            }
            let Some(value) = scalar_operand_value(value, *elem_ty) else {
                return Ok(None);
            };
            Ok(Some(MirStmt::PushScalar { id: *id, elem_ty: *elem_ty, value, line: *line, col: *col }))
        }
        Statement::StrVecPop(id, line, col) => {
            let mismatch = || format!("internal: inconsistent MIR pop in block {block}");
            let [(_, MirRvalue::Intrinsic("pop", args, _))] = own else {
                return Err(mismatch());
            };
            let [MirOperand::Place(MirPlace::Local(vid, _))] = args.as_slice() else {
                return Err(mismatch());
            };
            if vid != id {
                return Err(mismatch());
            }
            Ok(Some(MirStmt::VecPop { id: *id, elem_ty: Type::String, line: *line, col: *col }))
        }
        Statement::GVecPop(id, elem_ty, line, col) => {
            let mismatch = || format!("internal: inconsistent MIR pop in block {block}");
            let [(_, MirRvalue::Intrinsic("pop", args, _))] = own else {
                return Err(mismatch());
            };
            let [MirOperand::Place(MirPlace::Local(vid, _))] = args.as_slice() else {
                return Err(mismatch());
            };
            if vid != id {
                return Err(mismatch());
            }
            Ok(Some(MirStmt::VecPop { id: *id, elem_ty: *elem_ty, line: *line, col: *col }))
        }
        // A bool `assert` over a folded literal or bool local emits from MIR;
        // an unfolded condition lowers a temporary chain first, whose computed
        // bool the assertion tests.
        Statement::Assert(condition, line, col) => {
            let mismatch = || format!("internal: inconsistent MIR assert in block {block}");
            let Some((_, MirRvalue::Intrinsic("assert", args, _))) = own.last() else {
                return Err(mismatch());
            };
            let [operand] = args.as_slice() else {
                return Err(mismatch());
            };
            if own.len() > 1 {
                let Some(mut steps) = steps_prefix(&own[..own.len() - 1], &spans[..spans.len() - 1]) else {
                    return Ok(None);
                };
                let value = match operand {
                    MirOperand::Place(MirPlace::Temp(id, Type::Bool)) => AssertCond::Temp(*id),
                    MirOperand::Bool(v) => AssertCond::Bool(*v),
                    MirOperand::Place(MirPlace::Local(id, Type::Bool)) => AssertCond::Local(*id),
                    _ => return Ok(None),
                };
                steps.push(MirStmt::Assert { value, line: *line, col: *col });
                return Ok(Some(MirStmt::Seq(steps)));
            }
            let value = match (condition, [operand].as_slice()) {
                (Expr::BoolLit(b), [MirOperand::Bool(v)]) if b == v => AssertCond::Bool(*v),
                (Expr::Variable(id, Type::Bool, ..), [MirOperand::Place(MirPlace::Local(v, Type::Bool))])
                    if id == v => AssertCond::Local(*v),
                (_, [MirOperand::Bool(v)]) => AssertCond::Bool(*v),
                (_, [MirOperand::Place(MirPlace::Local(v, Type::Bool))]) => AssertCond::Local(*v),
                _ => return Ok(None),
            };
            Ok(Some(MirStmt::Assert { value, line: *line, col: *col }))
        }
        Statement::Frees(expected) => {
            let mismatch = || format!("internal: inconsistent MIR releases in block {block}");
            let [(_, MirRvalue::Intrinsic("releases", operands, _))] = own else {
                return Err(mismatch());
            };
            let mut slots = Vec::with_capacity(operands.len());
            for operand in operands {
                let MirOperand::Place(MirPlace::Local(id, ty)) = operand else {
                    return Err(mismatch());
                };
                slots.push((*id, *ty));
            }
            if &slots != expected {
                return Err(mismatch());
            }
            Ok(Some(MirStmt::Releases(slots)))
        }
        Statement::ResetTokens(source, dest) => {
            let mismatch = || format!("internal: inconsistent MIR reset_tokens in block {block}");
            let [(_, MirRvalue::Intrinsic("reset_tokens", operands, _))] = own else {
                return Err(mismatch());
            };
            // Lowering puts the destination first.
            use MirOperand::Place;
            use MirPlace::Local;
            let [Place(Local(iteration, Type::Tokens)), Place(Local(cursor, Type::Tokens))]
                = operands.as_slice() else {
                return Err(mismatch());
            };
            if (cursor, iteration) != (source, dest) {
                return Err(mismatch());
            }
            Ok(Some(MirStmt::ResetTokens { cursor: *cursor, iteration: *iteration }))
        }
        // The outer source is used by move analysis only.
        Statement::AdvanceTokens(_, source, elem, flag) => {
            let mismatch = || format!("internal: inconsistent MIR advance_tokens in block {block}");
            let [(_, MirRvalue::Intrinsic("advance_tokens", operands, _))] = own else {
                return Err(mismatch());
            };
            use MirOperand::Place;
            use MirPlace::Local;
            let [
                Place(Local(cursor, Type::Tokens)),
                Place(Local(element, Type::StrView)),
                Place(Local(advanced, Type::Bool)),
            ] = operands.as_slice() else {
                return Err(mismatch());
            };
            if (cursor, element, advanced) != (source, elem, flag) {
                return Err(mismatch());
            }
            Ok(Some(MirStmt::AdvanceTokens {
                cursor: *cursor,
                element: *element,
                advanced: *advanced,
            }))
        }
        _ => Ok(None),
    }
}

impl BlockEmission {
    pub(super) fn prepare(block: &mut MirBlock) -> Result<Self, String> {
        // Group bindings by the statement that lowered them. The owner index
        // is maintained by lowering, linear-block fusion and drop elaboration,
        // so each statement sees exactly its own bindings and nothing else's.
        let mut owned: Vec<Vec<(&MirPlace, &MirRvalue)>> = vec![Vec::new(); block.statements.len()];
        let mut spans: Vec<Vec<SourceSpan>> = vec![Vec::new(); block.statements.len()];
        for binding in &block.bindings {
            if binding.owner >= owned.len() {
                return Err(format!("internal: orphan MIR binding in block {}", block.id));
            }
            owned[binding.owner].push((&binding.target, &binding.rvalue));
            spans[binding.owner].push(binding.span);
        }
        let mut plan = Self::default();
        let mut offset = 0;
        let mut removed = vec![false; block.statements.len()];
        for (index, stmt) in block.statements.iter().enumerate() {
            match extract_effect(stmt, &owned[index], &spans[index], block.id)? {
                Some(effect) => {
                    removed[index] = true;
                    plan.effects.push((offset, effect));
                }
                None => {
                    report_fallback(stmt);
                    offset += 1;
                }
            }
        }
        // Only a final cleanup can move past evaluation of the terminator.
        if matches!(block.terminator, CfgTerminator::Return(_) | CfgTerminator::Exit(_))
            && matches!(plan.effects.last(), Some((end, MirStmt::Releases(_))) if *end == offset)
        {
            if let Some((_, MirStmt::Releases(slots))) = plan.effects.pop() {
                plan.deferred = slots;
            }
        }
        let mut index = 0;
        block.statements.retain(|_| {
            let keep = !removed[index];
            index += 1;
            keep
        });
        Ok(plan)
    }
}
