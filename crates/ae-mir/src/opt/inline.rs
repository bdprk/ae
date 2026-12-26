//! Sound small-leaf function inliner for MIR.
//!
//! Inlines single-block, non-recursive leaf functions whose locals are all
//! pure `Copy` scalars and whose bodies contain no borrows (`Rvalue::Ref`).

use std::collections::BTreeMap;

use ae_ty::DefId;

use crate::ir::{
    Body, ConstValue, LocalDecl, LocalId, LocalKind, Mutability, Operand, Place, ProjectionElem,
    Rvalue, Statement, StatementKind, Terminator, TerminatorKind,
};

use super::copy_prop::is_copy_scalar;

/// Maximum number of statements in a single-block callee eligible for inlining.
pub const MAX_INLINE_STMTS: usize = 16;

/// Summary statistics produced by [`inline_small_leaf_functions`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InlineStats {
    pub calls_inlined: usize,
}

/// Inlines eligible small, single-block, pure-`Copy`-scalar leaf functions
/// across `bodies`.
pub fn inline_small_leaf_functions(bodies: &mut BTreeMap<String, Body>) -> InlineStats {
    let mut stats = InlineStats::default();
    if bodies.is_empty() {
        return stats;
    }

    let mut def_to_name: BTreeMap<DefId, String> = BTreeMap::new();
    let mut eligible: BTreeMap<String, Body> = BTreeMap::new();
    for (name, body) in bodies.iter() {
        if let Some(def) = body.def {
            def_to_name.insert(def, name.clone());
        }
        if is_eligible_callee(body) {
            eligible.insert(name.clone(), body.clone());
        }
    }

    if eligible.is_empty() {
        return stats;
    }

    for (caller_name, caller) in bodies.iter_mut() {
        stats.calls_inlined += inline_into_caller(caller_name, caller, &eligible, &def_to_name);
    }

    stats
}

fn is_eligible_callee(body: &Body) -> bool {
    if body.basic_blocks.len() != 1 {
        return false;
    }
    let bb0 = &body.basic_blocks[0];
    if !matches!(
        bb0.terminator.as_ref().map(|t| &t.kind),
        Some(TerminatorKind::Return)
    ) {
        return false;
    }
    if bb0.statements.len() > MAX_INLINE_STMTS {
        return false;
    }
    if body.locals.is_empty() || body.arg_count + 1 > body.locals.len() {
        return false;
    }
    if !body.locals.iter().all(|decl| is_copy_scalar(decl.ty)) {
        return false;
    }
    bb0.statements.iter().all(is_inlinable_statement)
}

fn is_inlinable_statement(stmt: &Statement) -> bool {
    match &stmt.kind {
        StatementKind::Assign(_, rvalue) => {
            !matches!(rvalue, Rvalue::Ref { .. } | Rvalue::AddressOf(_))
        }
        StatementKind::StorageLive(_)
        | StatementKind::StorageDead(_)
        | StatementKind::Nop => true,
        StatementKind::SetDiscriminant { .. } | StatementKind::Drop(_) => false,
    }
}

fn resolve_callee_name<'a>(
    func: &'a Operand,
    caller: &'a Body,
    def_to_name: &'a BTreeMap<DefId, String>,
) -> Option<&'a str> {
    let Operand::Constant(constant) = func else {
        return None;
    };
    match &constant.value {
        ConstValue::String(name) => Some(name.as_str()),
        ConstValue::FnDef(def_id) => def_to_name
            .get(def_id)
            .map(String::as_str)
            .or_else(|| caller.meta.intrinsics.get(def_id).map(String::as_str))
            .or_else(|| caller.meta.externs.get(def_id).map(String::as_str)),
        _ => None,
    }
}

fn inline_into_caller(
    caller_name: &str,
    caller: &mut Body,
    eligible: &BTreeMap<String, Body>,
    def_to_name: &BTreeMap<DefId, String>,
) -> usize {
    let mut inlined = 0usize;

    for bb_idx in 0..caller.basic_blocks.len() {
        let call_info = {
            let Some(term) = &caller.basic_blocks[bb_idx].terminator else {
                continue;
            };
            let TerminatorKind::Call {
                func,
                args,
                destination,
                target: Some(next_bb),
            } = &term.kind
            else {
                continue;
            };
            let Some(callee_name) = resolve_callee_name(func, caller, def_to_name) else {
                continue;
            };
            if callee_name == caller_name {
                continue;
            }
            let Some(callee) = eligible.get(callee_name) else {
                continue;
            };
            if callee.def.is_some() && caller.def == callee.def {
                continue;
            }
            if args.len() != callee.arg_count {
                continue;
            }
            (
                callee_name.to_string(),
                args.clone(),
                destination.clone(),
                *next_bb,
                term.span.clone(),
            )
        };

        let (callee_name, args, destination, next_bb, term_span) = call_info;
        let callee = &eligible[&callee_name];
        let base_local = caller.locals.len() as u32;

        for decl in &callee.locals {
            caller
                .locals
                .push(LocalDecl::new(decl.ty, Mutability::Mut, LocalKind::Temp));
        }

        let bb = &mut caller.basic_blocks[bb_idx];
        for (idx, arg_op) in args.into_iter().enumerate() {
            let arg_local = LocalId(base_local + 1 + idx as u32);
            bb.statements.push(Statement::new(StatementKind::Assign(
                Place::from_local(arg_local),
                Rvalue::Use(arg_op),
            )));
        }

        for stmt in &callee.basic_blocks[0].statements {
            bb.statements.push(remap_statement(stmt, base_local));
        }

        let ret_local = LocalId(base_local);
        bb.statements.push(Statement::new(StatementKind::Assign(
            destination,
            Rvalue::Use(Operand::Copy(Place::from_local(ret_local))),
        )));

        bb.terminator = Some(Terminator {
            span: term_span,
            kind: TerminatorKind::Goto { target: next_bb },
        });
        inlined += 1;
    }

    inlined
}

fn remap_local(local: LocalId, base: u32) -> LocalId {
    LocalId(base + local.0)
}

fn remap_place(place: &Place, base: u32) -> Place {
    let projection = place
        .projection
        .iter()
        .map(|elem| match *elem {
            ProjectionElem::Index(idx) => ProjectionElem::Index(remap_local(idx, base)),
            other => other,
        })
        .collect();
    Place {
        local: remap_local(place.local, base),
        projection,
    }
}

fn remap_operand(op: &Operand, base: u32) -> Operand {
    match op {
        Operand::Copy(place) => Operand::Copy(remap_place(place, base)),
        Operand::Move(place) => Operand::Move(remap_place(place, base)),
        Operand::Constant(c) => Operand::Constant(c.clone()),
    }
}

fn remap_rvalue(rvalue: &Rvalue, base: u32) -> Rvalue {
    match rvalue {
        Rvalue::Use(op) => Rvalue::Use(remap_operand(op, base)),
        Rvalue::Ref { borrow_kind, place } => Rvalue::Ref {
            borrow_kind: *borrow_kind,
            place: remap_place(place, base),
        },
        Rvalue::AddressOf(place) => Rvalue::AddressOf(remap_place(place, base)),
        Rvalue::BinaryOp(op, lhs, rhs) => {
            Rvalue::BinaryOp(*op, remap_operand(lhs, base), remap_operand(rhs, base))
        }
        Rvalue::UnaryOp(op, val) => Rvalue::UnaryOp(*op, remap_operand(val, base)),
        Rvalue::Cast(kind, val, ty) => Rvalue::Cast(*kind, remap_operand(val, base), *ty),
        Rvalue::Aggregate(kind, ops) => Rvalue::Aggregate(
            *kind,
            ops.iter().map(|op| remap_operand(op, base)).collect(),
        ),
        Rvalue::Len(place) => Rvalue::Len(remap_place(place, base)),
        Rvalue::Discriminant(place) => Rvalue::Discriminant(remap_place(place, base)),
    }
}

fn remap_statement(stmt: &Statement, base: u32) -> Statement {
    let kind = match &stmt.kind {
        StatementKind::Assign(place, rvalue) => {
            StatementKind::Assign(remap_place(place, base), remap_rvalue(rvalue, base))
        }
        StatementKind::StorageLive(local) => StatementKind::StorageLive(remap_local(*local, base)),
        StatementKind::StorageDead(local) => StatementKind::StorageDead(remap_local(*local, base)),
        StatementKind::SetDiscriminant {
            place,
            variant_index,
        } => StatementKind::SetDiscriminant {
            place: remap_place(place, base),
            variant_index: *variant_index,
        },
        StatementKind::Drop(place) => StatementKind::Drop(remap_place(place, base)),
        StatementKind::Nop => StatementKind::Nop,
    };
    Statement {
        span: stmt.span.clone(),
        kind,
    }
}
