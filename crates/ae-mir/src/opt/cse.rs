//! Basic-block-local algebraic simplification and common subexpression
//! elimination (CSE).
//!
//! Operates strictly within individual basic blocks on pure, non-trapping
//! operations and non-borrowed copy scalar locals. Preserves all observable
//! traps (integer overflow, division/remainder by zero, bounds checks,
//! uninitialized reads, use-after-move) and drop/borrow semantics.

use std::collections::HashMap;

use ae_ty::{IntTy, TyKind};

use crate::analysis::{InitAnalysis, InitState, transfer_init_stmt};
use crate::ir::{
    BasicBlockId, BinOp, Body, CastKind, ConstValue, Constant, LocalId, Operand, Place,
    ProjectionElem, Rvalue, StatementKind, UnOp,
};

use super::copy_prop::{LocalFacts, is_copy_scalar};

#[derive(Clone, Debug, PartialEq, Eq)]
enum CseOperand {
    Local(LocalId),
    Const(TyKind, ConstValue),
}

impl CseOperand {
    fn references_local(&self, local: LocalId) -> bool {
        matches!(self, Self::Local(l) if *l == local)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CseExpr {
    Binary(BinOp, CseOperand, CseOperand),
    Unary(UnOp, CseOperand),
    Cast(CastKind, CseOperand, TyKind),
}

impl CseExpr {
    fn references_local(&self, local: LocalId) -> bool {
        match self {
            Self::Binary(_, lhs, rhs) => {
                lhs.references_local(local) || rhs.references_local(local)
            }
            Self::Unary(_, op) | Self::Cast(_, op, _) => op.references_local(local),
        }
    }
}

/// Runs basic-block-local algebraic simplification and common subexpression
/// elimination, returning `(algebraic_simplified, cse_eliminated)`.
pub fn eliminate_common_subexpressions(body: &mut Body) -> (usize, usize) {
    let facts = LocalFacts::collect(body);
    let init = InitAnalysis::analyze(body);
    let mut algebraic_simplified = 0usize;
    let mut cse_eliminated = 0usize;

    for bb_idx in 0..body.basic_blocks.len() {
        let bb_id = BasicBlockId(bb_idx as u32);
        let mut init_state = init.entry(bb_id).to_vec();
        let mut expr_to_local: Vec<(CseExpr, LocalId)> = Vec::new();
        let mut not_origin: HashMap<LocalId, LocalId> = HashMap::new();

        let stmt_len = body.basic_blocks[bb_idx].statements.len();
        for stmt_idx in 0..stmt_len {
            let stmt_kind = body.basic_blocks[bb_idx].statements[stmt_idx].kind.clone();
            match stmt_kind {
                StatementKind::Assign(place, rvalue) => {
                    let mut new_rvalue = rvalue.clone();
                    let moved = collect_rvalue_moves(&new_rvalue);

                    if let Some(simplified) =
                        try_simplify_algebraic(&new_rvalue, body, &init_state, &not_origin)
                    {
                        new_rvalue = simplified;
                        algebraic_simplified += 1;
                    } else if place.projection.is_empty()
                        && is_safe_cse_local(body, &facts, place.local)
                        && let Some(expr) = to_cse_expr(&new_rvalue, body, &facts)
                        && let Some(&(_, prev_local)) = expr_to_local.iter().find(|(e, _)| *e == expr)
                        && prev_local != place.local
                    {
                        new_rvalue = Rvalue::Use(Operand::Copy(Place::from_local(prev_local)));
                        cse_eliminated += 1;
                    }

                    for local in moved {
                        invalidate_local(&mut expr_to_local, &mut not_origin, local);
                    }

                    if place
                        .projection
                        .iter()
                        .any(|elem| matches!(elem, ProjectionElem::Deref))
                    {
                        expr_to_local.clear();
                        not_origin.clear();
                    } else {
                        invalidate_local(&mut expr_to_local, &mut not_origin, place.local);
                    }

                    if place.projection.is_empty()
                        && is_safe_cse_local(body, &facts, place.local)
                    {
                        if let Some(expr) = to_cse_expr(&new_rvalue, body, &facts)
                            && !expr_to_local.iter().any(|(e, _)| *e == expr)
                        {
                            expr_to_local.push((expr, place.local));
                        }
                        if let Rvalue::UnaryOp(UnOp::Not, Operand::Copy(src)) = &new_rvalue
                            && src.projection.is_empty()
                            && src.local != place.local
                            && is_safe_cse_local(body, &facts, src.local)
                            && is_bool_or_int_local(body, src.local)
                        {
                            not_origin.insert(place.local, src.local);
                        }
                    }

                    let new_stmt_kind = StatementKind::Assign(place, new_rvalue);
                    transfer_init_stmt(&new_stmt_kind, &mut init_state);
                    body.basic_blocks[bb_idx].statements[stmt_idx].kind = new_stmt_kind;
                }
                StatementKind::StorageLive(local) | StatementKind::StorageDead(local) => {
                    invalidate_local(&mut expr_to_local, &mut not_origin, local);
                    transfer_init_stmt(&stmt_kind, &mut init_state);
                }
                StatementKind::SetDiscriminant { ref place, .. }
                | StatementKind::Drop(ref place) => {
                    invalidate_local(&mut expr_to_local, &mut not_origin, place.local);
                    transfer_init_stmt(&stmt_kind, &mut init_state);
                }
                StatementKind::Nop => {}
            }
        }
    }

    (algebraic_simplified, cse_eliminated)
}

fn is_safe_cse_local(body: &Body, facts: &LocalFacts, local: LocalId) -> bool {
    let Some(decl) = body.local_decl(local) else {
        return false;
    };
    is_copy_scalar(decl.ty) && facts.borrowed.get(local.index()) == Some(&false)
}

fn is_bool_or_int_local(body: &Body, local: LocalId) -> bool {
    body.local_decl(local)
        .is_some_and(|decl| matches!(decl.ty, TyKind::Bool | TyKind::Int(_)))
}

fn operand_int_ty(op: &Operand, body: &Body) -> Option<IntTy> {
    match op {
        Operand::Constant(c) => match c.ty {
            TyKind::Int(ity) => Some(ity),
            _ => None,
        },
        Operand::Copy(p) | Operand::Move(p) if p.projection.is_empty() => {
            match body.local_decl(p.local)?.ty {
                TyKind::Int(ity) => Some(ity),
                _ => None,
            }
        }
        _ => None,
    }
}

fn operand_ty(op: &Operand, body: &Body) -> Option<TyKind> {
    match op {
        Operand::Constant(c) => Some(c.ty),
        Operand::Copy(p) | Operand::Move(p) if p.projection.is_empty() => {
            Some(body.local_decl(p.local)?.ty)
        }
        _ => None,
    }
}

fn is_int_const(op: &Operand, value: i128) -> Option<IntTy> {
    match op {
        Operand::Constant(c) => match (c.ty, &c.value) {
            (TyKind::Int(ity), ConstValue::Int(v)) if *v == value => Some(ity),
            _ => None,
        },
        _ => None,
    }
}

fn is_safe_init_copy(op: &Operand, init_state: &[InitState]) -> bool {
    match op {
        Operand::Constant(_) => true,
        Operand::Copy(p) => {
            p.projection.is_empty() && init_state.get(p.local.index()) == Some(&InitState::Init)
        }
        Operand::Move(_) => false,
    }
}

fn try_simplify_algebraic(
    rvalue: &Rvalue,
    body: &Body,
    init_state: &[InitState],
    not_origin: &HashMap<LocalId, LocalId>,
) -> Option<Rvalue> {
    match rvalue {
        Rvalue::UnaryOp(UnOp::Not, Operand::Copy(p)) if p.projection.is_empty() => {
            let &orig = not_origin.get(&p.local)?;
            Some(Rvalue::Use(Operand::Copy(Place::from_local(orig))))
        }
        Rvalue::BinaryOp(op, lhs, rhs) => simplify_binary_algebraic(*op, lhs, rhs, body, init_state),
        _ => None,
    }
}

fn simplify_binary_algebraic(
    op: BinOp,
    lhs: &Operand,
    rhs: &Operand,
    body: &Body,
    init_state: &[InitState],
) -> Option<Rvalue> {
    match op {
        BinOp::Add | BinOp::BitOr | BinOp::BitXor => {
            if is_int_const(rhs, 0).is_some() && operand_int_ty(lhs, body).is_some() {
                return Some(Rvalue::Use(lhs.clone()));
            }
            if is_int_const(lhs, 0).is_some() && operand_int_ty(rhs, body).is_some() {
                return Some(Rvalue::Use(rhs.clone()));
            }
        }
        BinOp::Sub | BinOp::Shl | BinOp::Shr => {
            if is_int_const(rhs, 0).is_some() && operand_int_ty(lhs, body).is_some() {
                return Some(Rvalue::Use(lhs.clone()));
            }
        }
        BinOp::Mul => {
            if is_int_const(rhs, 1).is_some() && operand_int_ty(lhs, body).is_some() {
                return Some(Rvalue::Use(lhs.clone()));
            }
            if is_int_const(lhs, 1).is_some() && operand_int_ty(rhs, body).is_some() {
                return Some(Rvalue::Use(rhs.clone()));
            }
            if let Some(ity) = is_int_const(rhs, 0)
                && operand_int_ty(lhs, body) == Some(ity)
                && is_safe_init_copy(lhs, init_state)
            {
                return Some(Rvalue::Use(Operand::Constant(Constant::new(
                    TyKind::Int(ity),
                    ConstValue::Int(0),
                ))));
            }
            if let Some(ity) = is_int_const(lhs, 0)
                && operand_int_ty(rhs, body) == Some(ity)
                && is_safe_init_copy(rhs, init_state)
            {
                return Some(Rvalue::Use(Operand::Constant(Constant::new(
                    TyKind::Int(ity),
                    ConstValue::Int(0),
                ))));
            }
        }
        BinOp::BitAnd => {
            if let Some(ity) = is_int_const(rhs, 0)
                && operand_int_ty(lhs, body) == Some(ity)
                && is_safe_init_copy(lhs, init_state)
            {
                return Some(Rvalue::Use(Operand::Constant(Constant::new(
                    TyKind::Int(ity),
                    ConstValue::Int(0),
                ))));
            }
            if let Some(ity) = is_int_const(lhs, 0)
                && operand_int_ty(rhs, body) == Some(ity)
                && is_safe_init_copy(rhs, init_state)
            {
                return Some(Rvalue::Use(Operand::Constant(Constant::new(
                    TyKind::Int(ity),
                    ConstValue::Int(0),
                ))));
            }
        }
        _ => {}
    }

    // Same-operand identities: x & x -> x, x | x -> x, x ^ x -> 0.
    if let (Operand::Copy(p1), Operand::Copy(p2)) = (lhs, rhs)
        && p1.projection.is_empty()
        && p1 == p2
        && is_bool_or_int_local(body, p1.local)
    {
        match op {
            BinOp::BitAnd | BinOp::BitOr => {
                return Some(Rvalue::Use(Operand::Copy(p1.clone())));
            }
            BinOp::BitXor
                if init_state.get(p1.local.index()) == Some(&InitState::Init) =>
            {
                return match body.local_decl(p1.local)?.ty {
                    TyKind::Int(ity) => Some(Rvalue::Use(Operand::Constant(Constant::new(
                        TyKind::Int(ity),
                        ConstValue::Int(0),
                    )))),
                    TyKind::Bool => Some(Rvalue::Use(Operand::Constant(Constant::new(
                        TyKind::Bool,
                        ConstValue::Bool(false),
                    )))),
                    _ => None,
                };
            }
            _ => {}
        }
    }

    None
}

fn to_cse_operand(op: &Operand, body: &Body, facts: &LocalFacts) -> Option<CseOperand> {
    match op {
        Operand::Copy(place) if place.projection.is_empty() => {
            if is_safe_cse_local(body, facts, place.local) {
                Some(CseOperand::Local(place.local))
            } else {
                None
            }
        }
        Operand::Constant(c) => Some(CseOperand::Const(c.ty, c.value.clone())),
        Operand::Copy(_) | Operand::Move(_) => None,
    }
}

fn is_commutative_cse_op(op: BinOp, is_float: bool) -> bool {
    if is_float {
        matches!(op, BinOp::Eq | BinOp::Ne)
    } else {
        matches!(
            op,
            BinOp::Add
                | BinOp::Mul
                | BinOp::BitAnd
                | BinOp::BitOr
                | BinOp::BitXor
                | BinOp::Eq
                | BinOp::Ne
        )
    }
}

fn operand_sort_key(op: &CseOperand) -> (u8, u32) {
    match op {
        CseOperand::Local(id) => (0, id.0),
        CseOperand::Const(_, _) => (1, 0),
    }
}

fn to_cse_expr(rvalue: &Rvalue, body: &Body, facts: &LocalFacts) -> Option<CseExpr> {
    match rvalue {
        Rvalue::BinaryOp(op, lhs, rhs) => {
            if matches!(op, BinOp::Div | BinOp::Rem | BinOp::Shl | BinOp::Shr) {
                return None;
            }
            let l = to_cse_operand(lhs, body, facts)?;
            let r = to_cse_operand(rhs, body, facts)?;
            let is_float = matches!(operand_ty(lhs, body), Some(TyKind::Float(_)));
            if is_commutative_cse_op(*op, is_float) && operand_sort_key(&r) < operand_sort_key(&l) {
                Some(CseExpr::Binary(*op, r, l))
            } else {
                Some(CseExpr::Binary(*op, l, r))
            }
        }
        Rvalue::UnaryOp(op, operand) => {
            let inner = to_cse_operand(operand, body, facts)?;
            let ty = operand_ty(operand, body)?;
            match (op, ty) {
                (UnOp::Not, TyKind::Bool | TyKind::Int(_)) => Some(CseExpr::Unary(*op, inner)),
                (UnOp::Neg, TyKind::Float(_)) => Some(CseExpr::Unary(*op, inner)),
                _ => None,
            }
        }
        Rvalue::Cast(kind, operand, target_ty) => {
            let src_ty = operand_ty(operand, body)?;
            let safe_cast = match kind {
                CastKind::IntToInt | CastKind::IntToFloat | CastKind::FloatToFloat => true,
                CastKind::Misc => {
                    matches!(src_ty, TyKind::Bool | TyKind::Char)
                        && matches!(target_ty, TyKind::Int(_))
                }
                CastKind::FloatToInt | CastKind::PtrToPtr => false,
            };
            if !safe_cast {
                return None;
            }
            let inner = to_cse_operand(operand, body, facts)?;
            Some(CseExpr::Cast(*kind, inner, *target_ty))
        }
        _ => None,
    }
}

fn invalidate_local(
    expr_to_local: &mut Vec<(CseExpr, LocalId)>,
    not_origin: &mut HashMap<LocalId, LocalId>,
    local: LocalId,
) {
    expr_to_local.retain(|(expr, dst)| *dst != local && !expr.references_local(local));
    not_origin.retain(|dst, src| *dst != local && *src != local);
}

fn collect_rvalue_moves(rvalue: &Rvalue) -> Vec<LocalId> {
    let mut out = Vec::new();
    match rvalue {
        Rvalue::Use(op) | Rvalue::UnaryOp(_, op) | Rvalue::Cast(_, op, _) => {
            if let Operand::Move(p) = op
                && p.projection.is_empty()
            {
                out.push(p.local);
            }
        }
        Rvalue::BinaryOp(_, lhs, rhs) => {
            for op in [lhs, rhs] {
                if let Operand::Move(p) = op
                    && p.projection.is_empty()
                {
                    out.push(p.local);
                }
            }
        }
        Rvalue::Aggregate(_, ops) => {
            for op in ops {
                if let Operand::Move(p) = op
                    && p.projection.is_empty()
                {
                    out.push(p.local);
                }
            }
        }
        Rvalue::Ref { .. } | Rvalue::AddressOf(_) | Rvalue::Len(_) | Rvalue::Discriminant(_) => {}
    }
    out
}
