//! Extract ordered statement effects after CFG fusion and drop elaboration.
use super::{CfgTerminator, MirBlock, MirOperand, MirPlace, MirRvalue, Statement, Type};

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
        Statement::Declare(_, expr) | Statement::Assign(_, expr, _) => expr_kind(expr),
        Statement::Print(Printed::Expr(expr)) => expr_kind(expr),
        _ => "",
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

// A string literal binding is the MIR face of `let s = "..."` and
// `s = "..."`: the target is a string local and the rvalue is the same
// literal with its source location.
fn string_literal_binding(target: &MirPlace, rvalue: &MirRvalue) -> bool {
    matches!(
        (target, rvalue),
        (MirPlace::Local(_, Type::String), MirRvalue::Use(MirOperand::Str(..)))
    )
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

// The operand list of a vector `push`/`pop` intrinsic whose receiver is a
// vector local. Both string and generic vectors lower to these two names.
fn vector_intrinsic<'a>(rvalue: &'a MirRvalue, name: &str) -> Option<&'a [MirOperand]> {
    let MirRvalue::Intrinsic(intrinsic, args, _) = rvalue else {
        return None;
    };
    if *intrinsic != name {
        return None;
    }
    match args.first() {
        Some(MirOperand::Place(MirPlace::Local(_, Type::Vector(_)))) => Some(args.as_slice()),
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
        _ => None,
    }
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

// Match one statement against the next MIR effect. `Ok(None)` keeps the
// statement on the structured-tree fallback; a statement that should have an
// effect but does not match the binding exactly is an internal inconsistency.
fn extract_effect(
    stmt: &Statement,
    effects: &[(&MirPlace, &MirRvalue)],
    next_effect: &mut usize,
    block: usize,
) -> Result<Option<MirStmt>, String> {
    let effect = match stmt {
        Statement::Print(Printed::Text(expected)) => {
            let mismatch = || format!("internal: inconsistent MIR print in block {block}");
            let Some((_, MirRvalue::Intrinsic("print", operands, Type::Int(IntTy::I64)))) = effects.get(*next_effect) else {
                return Err(mismatch());
            };
            let [MirOperand::Str(text, 0, 0)] = operands.as_slice() else {
                return Err(mismatch());
            };
            if text.as_ref() != expected.as_str() {
                return Err(mismatch());
            }
            MirStmt::PrintText(Rc::clone(text))
        }
        Statement::Print(Printed::Expr(expr @ (Expr::Number(_) | Expr::BoolLit(_) | Expr::CharLit(_)))) => {
            let mismatch = || format!("internal: inconsistent MIR print_scalar in block {block}");
            let Some((MirPlace::Temp(_, target), MirRvalue::Intrinsic("print_scalar", args, ty)))
                = effects.get(*next_effect) else {
                return Err(mismatch());
            };
            if target != ty {
                return Err(mismatch());
            }
            match (expr, args.as_slice(), ty) {
                (Expr::Number(n), [MirOperand::Int(v)], Type::Int(IntTy::I64))
                    if n == v => MirStmt::PrintInt(*v),
                (Expr::BoolLit(b), [MirOperand::Bool(v)], Type::Bool)
                    if b == v => MirStmt::PrintBool(*v),
                (Expr::CharLit(c), [MirOperand::Char(v)], Type::Char)
                    if c == v => MirStmt::PrintChar(*v),
                _ => return Err(mismatch()),
            }
        }
        // A non-literal print: the `print_value` binding carries the operand.
        // A scalar literal or scalar local emits the print from MIR; any other
        // operand consumes the binding and keeps the tree emitter.
        Statement::Print(Printed::Expr(_)) => {
            let Some((MirPlace::Temp(_, target), MirRvalue::Intrinsic("print_value", args, ty)))
                = effects.get(*next_effect) else {
                return Err(format!("internal: inconsistent MIR print_value in block {block}"));
            };
            if target != ty {
                return Err(format!("internal: inconsistent MIR print_value in block {block}"));
            }
            let [operand] = args.as_slice() else {
                return Err(format!("internal: inconsistent MIR print_value in block {block}"));
            };
            *next_effect += 1;
            let Some(value) = scalar_operand_value(operand, *ty) else {
                return Ok(None);
            };
            return Ok(Some(MirStmt::PrintScalar { ty: *ty, value }));
        }
        // `let x = <scalar or string literal>` / `x = <...>`: the binding
        // carries the value the validated MIR holds, including a constant the
        // optimizer propagated past the source expression. A literal-shaped
        // source statement with no matching binding is an internal
        // inconsistency, not a fallback.
        Statement::Declare(id, expr) | Statement::Assign(id, expr, _) => {
            let release_old = matches!(stmt, Statement::Assign(_, _, true));
            let next = effects.get(*next_effect).copied();
            if let Some((MirPlace::Local(target, ty), rvalue)) = next {
                if target == id && scalar_local_binding(&MirPlace::Local(*target, *ty), rvalue) {
                    let Some(value) = scalar_local_value(*ty, rvalue) else {
                        return Err(format!("internal: inconsistent MIR scalar binding in block {block}"));
                    };
                    let effect = if matches!(stmt, Statement::Declare(..)) {
                        MirStmt::Declare { id: *id, ty: *ty, value }
                    } else {
                        MirStmt::Assign { id: *id, value }
                    };
                    *next_effect += 1;
                    return Ok(Some(effect));
                }
                if target == id && field_read_binding(&MirPlace::Local(*target, *ty), rvalue) {
                    let MirRvalue::Use(MirOperand::Place(place)) = rvalue else {
                        return Err(format!("internal: inconsistent MIR field read in block {block}"));
                    };
                    let Some((root, base_ty, path, leaf_ty)) = field_place_chain(place) else {
                        // A field read through a temporary root stays on the
                        // tree emitter; the binding is still consumed.
                        *next_effect += 1;
                        return Ok(None);
                    };
                    if leaf_ty != *ty {
                        return Err(format!("internal: inconsistent MIR field read in block {block}"));
                    }
                    let effect = MirStmt::FieldRead {
                        id: *id,
                        declare: matches!(stmt, Statement::Declare(..)),
                        ty: *ty,
                        root,
                        base_ty,
                        path,
                    };
                    *next_effect += 1;
                    return Ok(Some(effect));
                }
                if target == id && binary_binding(&MirPlace::Local(*target, *ty), rvalue) {
                    let MirRvalue::Binary(lhs_op, op, rhs_op, result_ty, line, col) = rvalue else {
                        return Err(format!("internal: inconsistent MIR binary in block {block}"));
                    };
                    if result_ty != ty {
                        return Err(format!("internal: inconsistent MIR binary in block {block}"));
                    }
                    *next_effect += 1;
                    let (Some(operand_ty), Some(lhs), Some(rhs)) = (
                        operand_scalar_type(lhs_op),
                        operand_scalar_value(lhs_op),
                        operand_scalar_value(rhs_op),
                    ) else {
                        // A temporary or non-scalar operand stays on the tree
                        // emitter; the binding is still consumed.
                        return Ok(None);
                    };
                    if operand_scalar_type(rhs_op) != Some(operand_ty) {
                        return Err(format!("internal: inconsistent MIR binary in block {block}"));
                    }
                    return Ok(Some(MirStmt::Binary {
                        id: *id,
                        declare: matches!(stmt, Statement::Declare(..)),
                        ty: *ty,
                        lhs,
                        op: op.clone(),
                        rhs,
                        line: *line,
                        col: *col,
                    }));
                }
                if target == id && call_binding(&MirPlace::Local(*target, *ty), rvalue) {
                    let (callee, call_args, ret_ty) = match rvalue {
                        MirRvalue::Call(fn_id, args, ret) => (CallCallee::Function(*fn_id), args, ret),
                        MirRvalue::FnCall(fn_id, args, ret) => (CallCallee::Closure(*fn_id), args, ret),
                        _ => unreachable!("call_binding only admits call rvalues"),
                    };
                    if ret_ty != ty {
                        return Err(format!("internal: inconsistent MIR call in block {block}"));
                    }
                    *next_effect += 1;
                    let mut args = Vec::with_capacity(call_args.len());
                    for operand in call_args {
                        let Some(value) = operand_scalar_value(operand) else {
                            // A temporary, owned or borrowed argument keeps
                            // the tree emitter; the binding is consumed.
                            return Ok(None);
                        };
                        args.push(value);
                    }
                    return Ok(Some(MirStmt::Call {
                        id: *id,
                        declare: matches!(stmt, Statement::Declare(..)),
                        ty: *ty,
                        callee,
                        args,
                    }));
                }
                if let Expr::StrLit(expected, line, col) = expr {
                    let place = MirPlace::Local(*target, *ty);
                    let Some((text, tline, tcol)) =
                        string_literal_value(*id, expected, *line, *col, &place, rvalue)
                    else {
                        return Err(format!("internal: inconsistent MIR string binding in block {block}"));
                    };
                    let effect = if matches!(stmt, Statement::Declare(..)) {
                        MirStmt::DeclareStr { id: *id, text, line: tline, col: tcol }
                    } else {
                        MirStmt::AssignStr { id: *id, text, line: tline, col: tcol, release_old }
                    };
                    *next_effect += 1;
                    return Ok(Some(effect));
                }
            }
            if scalar_shaped_expr(expr) || matches!(expr, Expr::StrLit(..)) {
                return Err(format!("internal: inconsistent MIR binding in block {block}"));
            }
            return Ok(None);
        }
        // Every `FieldStore` has one Field-target binding in order. A scalar
        // field written with a scalar literal or scalar local emits from MIR;
        // every other field store consumes the binding and keeps the tree
        // emitter.
        Statement::FieldStore(id, path, fty, _, base_ty, _) => {
            let Some((target, rvalue)) = effects.get(*next_effect) else {
                return Err(format!("internal: inconsistent MIR field store in block {block}"));
            };
            if !field_target_matches(target, *id, path) {
                return Err(format!("internal: inconsistent MIR field store in block {block}"));
            }
            *next_effect += 1;
            if !scalar_copy_type(*fty) {
                return Ok(None);
            }
            let Some(value) = scalar_local_value(*fty, rvalue) else {
                return Ok(None);
            };
            return Ok(Some(MirStmt::FieldStoreScalar {
                id: *id,
                path: path.clone(),
                base_ty: *base_ty,
                fty: *fty,
                value,
            }));
        }
        // Every `BindPayload` has one `bind_payload` binding in order: the
        // destination slot, the match subject, then (variant, index) pairs.
        Statement::BindPayload(bid, subject, path, ty) => {
            let mismatch = || format!("internal: inconsistent MIR bind_payload in block {block}");
            let Some((_, MirRvalue::Intrinsic("bind_payload", args, _))) = effects.get(*next_effect) else {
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
            MirStmt::BindPayload { id: *bid, subject: *subject, path: path.clone(), ty: *ty }
        }
        // Every string/generic vector push and pop has one `push`/`pop`
        // binding in order. A scalar push emits from MIR; the string push and
        // non-scalar pushes keep the tree emitter and only consume the binding.
        Statement::StrVecPush(id, value, line, col, borrowed) => {
            let Some((_, rvalue)) = effects.get(*next_effect) else {
                return Err(format!("internal: inconsistent MIR push in block {block}"));
            };
            let Some(args) = vector_intrinsic(rvalue, "push") else {
                return Err(format!("internal: inconsistent MIR push in block {block}"));
            };
            let [MirOperand::Place(MirPlace::Local(vid, _)), operand] = args else {
                return Err(format!("internal: inconsistent MIR push in block {block}"));
            };
            if vid != id {
                return Err(format!("internal: inconsistent MIR push in block {block}"));
            }
            *next_effect += 1;
            // A string literal push copies the literal into an owned element
            // (never a view); every other shape keeps the tree emitter.
            let (Expr::StrLit(expected, text_line, text_col), MirOperand::Str(text, tline, tcol), false) =
                (value, operand, borrowed)
            else {
                return Ok(None);
            };
            if text.as_ref() != expected.as_str() || tline != text_line || tcol != text_col {
                return Ok(None);
            }
            return Ok(Some(MirStmt::PushStr {
                id: *id,
                text: Rc::clone(text),
                text_line: *tline,
                text_col: *tcol,
                line: *line,
                col: *col,
            }));
        }
        Statement::GVecPush(id, _, elem_ty, line, col) => {
            let Some((_, rvalue)) = effects.get(*next_effect) else {
                return Err(format!("internal: inconsistent MIR push in block {block}"));
            };
            let Some(args) = vector_intrinsic(rvalue, "push") else {
                return Err(format!("internal: inconsistent MIR push in block {block}"));
            };
            let [MirOperand::Place(MirPlace::Local(vid, _)), value] = args else {
                return Err(format!("internal: inconsistent MIR push in block {block}"));
            };
            if vid != id {
                return Err(format!("internal: inconsistent MIR push in block {block}"));
            }
            *next_effect += 1;
            let Some(value) = scalar_operand_value(value, *elem_ty) else {
                return Ok(None);
            };
            return Ok(Some(MirStmt::PushScalar { id: *id, elem_ty: *elem_ty, value, line: *line, col: *col }));
        }
        Statement::StrVecPop(id, line, col) => {
            let Some((_, rvalue)) = effects.get(*next_effect) else {
                return Err(format!("internal: inconsistent MIR pop in block {block}"));
            };
            let Some([MirOperand::Place(MirPlace::Local(vid, _))]) = vector_intrinsic(rvalue, "pop") else {
                return Err(format!("internal: inconsistent MIR pop in block {block}"));
            };
            if vid != id {
                return Err(format!("internal: inconsistent MIR pop in block {block}"));
            }
            *next_effect += 1;
            return Ok(Some(MirStmt::VecPop { id: *id, elem_ty: Type::String, line: *line, col: *col }));
        }
        Statement::GVecPop(id, elem_ty, line, col) => {
            let Some((_, rvalue)) = effects.get(*next_effect) else {
                return Err(format!("internal: inconsistent MIR pop in block {block}"));
            };
            let Some([MirOperand::Place(MirPlace::Local(vid, _))]) = vector_intrinsic(rvalue, "pop") else {
                return Err(format!("internal: inconsistent MIR pop in block {block}"));
            };
            if vid != id {
                return Err(format!("internal: inconsistent MIR pop in block {block}"));
            }
            *next_effect += 1;
            return Ok(Some(MirStmt::VecPop { id: *id, elem_ty: *elem_ty, line: *line, col: *col }));
        }
        // Every `Assert` has exactly one `assert` binding in order. A folded
        // literal or a bool local emits the check from MIR; an unfolded
        // expression keeps the tree emitter (the binding is still consumed so
        // later effects stay aligned).
        Statement::Assert(condition, line, col) => {
            let Some((_, MirRvalue::Intrinsic("assert", args, _))) = effects.get(*next_effect) else {
                return Err(format!("internal: inconsistent MIR assert in block {block}"));
            };
            *next_effect += 1;
            let value = match (condition, args.as_slice()) {
                (Expr::BoolLit(b), [MirOperand::Bool(v)]) if b == v => AssertCond::Bool(*v),
                (Expr::Variable(id, Type::Bool, ..), [MirOperand::Place(MirPlace::Local(v, Type::Bool))])
                    if id == v => AssertCond::Local(*v),
                (_, [MirOperand::Bool(v)]) => AssertCond::Bool(*v),
                (_, [MirOperand::Place(MirPlace::Local(v, Type::Bool))]) => AssertCond::Local(*v),
                _ => return Ok(None),
            };
            return Ok(Some(MirStmt::Assert { value, line: *line, col: *col }));
        }
        Statement::Frees(expected) => {
            let mismatch = || format!("internal: inconsistent MIR releases in block {block}");
            let Some((_, MirRvalue::Intrinsic("releases", operands, _))) = effects.get(*next_effect) else {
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
            MirStmt::Releases(slots)
        }
        Statement::ResetTokens(source, dest) => {
            let mismatch = || format!("internal: inconsistent MIR reset_tokens in block {block}");
            let Some((_, MirRvalue::Intrinsic("reset_tokens", operands, _))) = effects.get(*next_effect) else {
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
            MirStmt::ResetTokens { cursor: *cursor, iteration: *iteration }
        }
        // The outer source is used by move analysis only.
        Statement::AdvanceTokens(_, source, elem, flag) => {
            let mismatch = || format!("internal: inconsistent MIR advance_tokens in block {block}");
            let Some((_, MirRvalue::Intrinsic("advance_tokens", operands, _))) = effects.get(*next_effect) else {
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
            MirStmt::AdvanceTokens {
                cursor: *cursor,
                element: *element,
                advanced: *advanced,
            }
        }
        _ => return Ok(None),
    };
    *next_effect += 1;
    Ok(Some(effect))
}

impl BlockEmission {
    pub(super) fn prepare(block: &mut MirBlock) -> Result<Self, String> {
        let effects: Vec<(&MirPlace, &MirRvalue)> = block
            .bindings
            .iter()
            .filter_map(|binding| match &binding.rvalue {
                MirRvalue::Intrinsic(
                    "print_scalar" | "print_value" | "print" | "releases" | "reset_tokens"
                    | "advance_tokens" | "assert" | "bind_payload",
                    ..,
                ) => {
                    Some((&binding.target, &binding.rvalue))
                }
                _ if vector_intrinsic(&binding.rvalue, "push").is_some()
                    || vector_intrinsic(&binding.rvalue, "pop").is_some() =>
                {
                    Some((&binding.target, &binding.rvalue))
                }
                _ if scalar_local_binding(&binding.target, &binding.rvalue)
                    || string_literal_binding(&binding.target, &binding.rvalue)
                    || field_read_binding(&binding.target, &binding.rvalue)
                    || binary_binding(&binding.target, &binding.rvalue)
                    || call_binding(&binding.target, &binding.rvalue) =>
                {
                    Some((&binding.target, &binding.rvalue))
                }
                _ if matches!(&binding.target, MirPlace::Field(..)) => {
                    Some((&binding.target, &binding.rvalue))
                }
                _ => None,
            })
            .collect();
        let mut next_effect = 0usize;
        let mut plan = Self::default();
        let mut offset = 0;
        let mut removed = vec![false; block.statements.len()];
        for (index, stmt) in block.statements.iter().enumerate() {
            match extract_effect(stmt, &effects, &mut next_effect, block.id)? {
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
        if next_effect != effects.len() {
            return Err(format!("internal: inconsistent MIR releases in block {}", block.id));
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
