//! Sound intra-block local copy propagation and dead temporary elimination.
//!
//! Only operates on `LocalKind::Temp` locals with Copy scalar/bool/char/unit
//! types, single assignment, no borrows/address-taking, and no projections.
//! Preserves all observable traps (overflow, division/remainder by zero,
//! bounds checks, uninitialized reads, use-after-move) and drop order.

use std::collections::{BTreeSet, HashMap};

use ae_ty::TyKind;

use crate::analysis::{InitAnalysis, InitState, LivenessAnalysis, transfer_init_stmt};
use crate::ir::{
    BasicBlockId, BinOp, Body, LocalDecl, LocalId, LocalKind, Operand, Place, ProjectionElem,
    Rvalue, StatementKind, TerminatorKind, UnOp,
};

use super::const_fold::is_local_referenced_later;

pub(super) fn is_copy_scalar(ty: TyKind) -> bool {
    matches!(
        ty,
        TyKind::Int(_) | TyKind::Float(_) | TyKind::Bool | TyKind::Char | TyKind::Unit
    )
}

pub(super) struct LocalFacts {
    assign_count: Vec<usize>,
    read_count: Vec<usize>,
    pub(super) borrowed: Vec<bool>,
    projected: Vec<bool>,
}

impl LocalFacts {
    pub(super) fn collect(body: &Body) -> Self {
        let n = body.locals.len();
        let mut facts = Self {
            assign_count: vec![0; n],
            read_count: vec![0; n],
            borrowed: vec![false; n],
            projected: vec![false; n],
        };

        for bb in &body.basic_blocks {
            for stmt in &bb.statements {
                facts.visit_stmt(&stmt.kind);
            }
            if let Some(term) = &bb.terminator {
                facts.visit_term(&term.kind);
            }
        }

        facts
    }

    fn record_place_projection(&mut self, place: &Place) {
        if !place.projection.is_empty()
            && let Some(slot) = self.projected.get_mut(place.local.index())
        {
            *slot = true;
        }
        for elem in &place.projection {
            if let ProjectionElem::Index(idx) = elem
                && let Some(slot) = self.read_count.get_mut(idx.index())
            {
                *slot += 1;
            }
        }
    }

    fn record_place_read(&mut self, place: &Place) {
        if let Some(slot) = self.read_count.get_mut(place.local.index()) {
            *slot += 1;
        }
        self.record_place_projection(place);
    }

    fn record_operand_read(&mut self, op: &Operand) {
        if let Operand::Copy(p) | Operand::Move(p) = op {
            self.record_place_read(p);
        }
    }

    fn visit_stmt(&mut self, kind: &StatementKind) {
        match kind {
            StatementKind::Assign(place, rvalue) => {
                if let Some(slot) = self.assign_count.get_mut(place.local.index()) {
                    *slot += 1;
                }
                self.record_place_projection(place);
                self.visit_rvalue(rvalue);
            }
            StatementKind::StorageLive(_) | StatementKind::StorageDead(_) | StatementKind::Nop => {}
            StatementKind::SetDiscriminant { place, .. } | StatementKind::Drop(place) => {
                self.record_place_read(place);
            }
        }
    }

    fn visit_rvalue(&mut self, rvalue: &Rvalue) {
        match rvalue {
            Rvalue::Use(op) | Rvalue::UnaryOp(_, op) | Rvalue::Cast(_, op, _) => {
                self.record_operand_read(op);
            }
            Rvalue::BinaryOp(_, lhs, rhs) => {
                self.record_operand_read(lhs);
                self.record_operand_read(rhs);
            }
            Rvalue::Aggregate(_, ops) => {
                for op in ops {
                    self.record_operand_read(op);
                }
            }
            Rvalue::Ref { place, .. } | Rvalue::AddressOf(place) => {
                if let Some(slot) = self.borrowed.get_mut(place.local.index()) {
                    *slot = true;
                }
                self.record_place_read(place);
            }
            Rvalue::Len(place) | Rvalue::Discriminant(place) => {
                self.record_place_read(place);
            }
        }
    }

    fn visit_term(&mut self, kind: &TerminatorKind) {
        match kind {
            TerminatorKind::Return => {
                if let Some(slot) = self.read_count.get_mut(LocalId::RETURN_PLACE.index()) {
                    *slot += 1;
                }
            }
            TerminatorKind::SwitchInt { discr, .. } | TerminatorKind::Assert { cond: discr, .. } => {
                self.record_operand_read(discr);
            }
            TerminatorKind::Call {
                func,
                args,
                destination,
                ..
            } => {
                self.record_operand_read(func);
                for arg in args {
                    self.record_operand_read(arg);
                }
                if let Some(slot) = self.assign_count.get_mut(destination.local.index()) {
                    *slot += 1;
                }
                self.record_place_projection(destination);
            }
            TerminatorKind::Drop { place, .. } => {
                self.record_place_read(place);
            }
            TerminatorKind::Goto { .. } | TerminatorKind::Unreachable => {}
        }
    }

    fn is_pure_temp_candidate(&self, locals: &[LocalDecl], local: LocalId) -> bool {
        let Some(decl) = locals.get(local.index()) else {
            return false;
        };
        let idx = local.index();
        decl.kind == LocalKind::Temp
            && is_copy_scalar(decl.ty)
            && self.assign_count.get(idx) == Some(&1)
            && self.borrowed.get(idx) == Some(&false)
            && self.projected.get(idx) == Some(&false)
    }

    fn is_safe_copy_source(&self, body: &Body, local: LocalId) -> bool {
        let Some(decl) = body.local_decl(local) else {
            return false;
        };
        let idx = local.index();
        is_copy_scalar(decl.ty)
            && self.borrowed.get(idx) == Some(&false)
            && self.projected.get(idx) == Some(&false)
    }
}

/// Propagates intra-block copies from pure `LocalKind::Temp` locals (`_t = copy _src`).
pub fn propagate_local_copies(body: &mut Body) -> usize {
    let facts = LocalFacts::collect(body);
    let liveness = LivenessAnalysis::analyze(body);
    let mut propagated = 0usize;

    for bb_idx in 0..body.basic_blocks.len() {
        let bb_id = BasicBlockId(bb_idx as u32);
        let live_out = liveness.live_out(bb_id);
        let mut copy_env: HashMap<LocalId, LocalId> = HashMap::new();

        let stmt_len = body.basic_blocks[bb_idx].statements.len();
        for stmt_idx in 0..stmt_len {
            let stmt_kind = body.basic_blocks[bb_idx].statements[stmt_idx].kind.clone();
            match stmt_kind {
                StatementKind::Assign(ref place, ref rvalue) => {
                    let mut new_rvalue = rvalue.clone();
                    let moved = collect_rvalue_moves(&new_rvalue);
                    invalidate_locals(&mut copy_env, &moved);

                    propagated += rewrite_rvalue(
                        &mut new_rvalue,
                        &copy_env,
                        &body.basic_blocks[bb_idx].statements[stmt_idx + 1..],
                        body.basic_blocks[bb_idx].terminator.as_ref(),
                        live_out,
                    );

                    if place.projection.iter().any(|e| matches!(e, ProjectionElem::Deref)) {
                        copy_env.clear();
                    } else {
                        invalidate_local(&mut copy_env, place.local);
                    }

                    if place.projection.is_empty()
                        && let Rvalue::Use(Operand::Copy(src_place)) = &new_rvalue
                        && src_place.projection.is_empty()
                    {
                        let dst = place.local;
                        let src = src_place.local;
                        if dst != src
                            && facts.is_pure_temp_candidate(&body.locals, dst)
                            && facts.is_safe_copy_source(body, src)
                            && body.locals[dst.index()].ty == body.locals[src.index()].ty
                        {
                            let root = copy_env.get(&src).copied().unwrap_or(src);
                            copy_env.insert(dst, root);
                        }
                    }

                    body.basic_blocks[bb_idx].statements[stmt_idx].kind =
                        StatementKind::Assign(place.clone(), new_rvalue);
                }
                StatementKind::StorageLive(local) | StatementKind::StorageDead(local) => {
                    invalidate_local(&mut copy_env, local);
                }
                StatementKind::SetDiscriminant { ref place, .. }
                | StatementKind::Drop(ref place) => {
                    invalidate_local(&mut copy_env, place.local);
                }
                StatementKind::Nop => {}
            }
        }

        if let Some(mut term) = body.basic_blocks[bb_idx].terminator.take() {
            let moved = collect_term_moves(&term.kind);
            invalidate_locals(&mut copy_env, &moved);
            match &mut term.kind {
                TerminatorKind::SwitchInt { discr, .. } => {
                    propagated += rewrite_operand(discr, &copy_env, &[], None, live_out);
                }
                TerminatorKind::Assert { cond, .. } => {
                    propagated += rewrite_operand(cond, &copy_env, &[], None, live_out);
                }
                TerminatorKind::Call { func, args, .. } => {
                    propagated += rewrite_operand(func, &copy_env, &[], None, live_out);
                    for arg in args {
                        propagated += rewrite_operand(arg, &copy_env, &[], None, live_out);
                    }
                }
                TerminatorKind::Goto { .. }
                | TerminatorKind::Drop { .. }
                | TerminatorKind::Return
                | TerminatorKind::Unreachable => {}
            }
            body.basic_blocks[bb_idx].terminator = Some(term);
        }
    }

    propagated
}

/// Eliminates single-assignment dead `LocalKind::Temp` assignments whose rvalue
/// is provably side-effect-free and non-trapping.
pub fn eliminate_dead_temps(body: &mut Body) -> usize {
    let facts = LocalFacts::collect(body);
    let init = InitAnalysis::analyze(body);
    let mut eliminated = 0usize;
    let mut eliminated_locals = BTreeSet::new();

    for bb_idx in 0..body.basic_blocks.len() {
        let bb_id = BasicBlockId(bb_idx as u32);
        let mut state = init.entry(bb_id).to_vec();

        let locals = &body.locals;
        for stmt in &mut body.basic_blocks[bb_idx].statements {
            if let StatementKind::Assign(place, rvalue) = &stmt.kind
                && place.projection.is_empty()
                && facts.is_pure_temp_candidate(locals, place.local)
                && facts.read_count.get(place.local.index()) == Some(&0)
                && is_rvalue_pure(rvalue, &state)
            {
                eliminated_locals.insert(place.local);
                stmt.kind = StatementKind::Nop;
                eliminated += 1;
                continue;
            }
            transfer_init_stmt(&stmt.kind, &mut state);
        }
    }

    if eliminated > 0 {
        for bb in &mut body.basic_blocks {
            bb.statements.retain(|stmt| match stmt.kind {
                StatementKind::Nop => false,
                StatementKind::StorageLive(l) | StatementKind::StorageDead(l) => {
                    !eliminated_locals.contains(&l)
                }
                _ => true,
            });
        }
    }

    eliminated
}

fn is_operand_pure(op: &Operand, state: &[InitState]) -> bool {
    match op {
        Operand::Constant(_) => true,
        Operand::Copy(place) => {
            place.projection.is_empty() && state.get(place.local.index()) == Some(&InitState::Init)
        }
        Operand::Move(_) => false,
    }
}

fn is_rvalue_pure(rvalue: &Rvalue, state: &[InitState]) -> bool {
    match rvalue {
        Rvalue::Use(op) => is_operand_pure(op, state),
        Rvalue::UnaryOp(UnOp::Not, op) => is_operand_pure(op, state),
        Rvalue::BinaryOp(op, lhs, rhs) => {
            (op.is_comparison() || matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor))
                && is_operand_pure(lhs, state)
                && is_operand_pure(rhs, state)
        }
        _ => false,
    }
}

fn invalidate_local(copy_env: &mut HashMap<LocalId, LocalId>, local: LocalId) {
    copy_env.retain(|&dst, &mut src| dst != local && src != local);
}

fn invalidate_locals(copy_env: &mut HashMap<LocalId, LocalId>, locals: &[LocalId]) {
    if !locals.is_empty() {
        copy_env.retain(|&dst, &mut src| !locals.contains(&dst) && !locals.contains(&src));
    }
}

fn collect_operand_move(op: &Operand, out: &mut Vec<LocalId>) {
    if let Operand::Move(place) = op {
        out.push(place.local);
    }
}

fn collect_rvalue_moves(rvalue: &Rvalue) -> Vec<LocalId> {
    let mut out = Vec::new();
    match rvalue {
        Rvalue::Use(op) | Rvalue::UnaryOp(_, op) | Rvalue::Cast(_, op, _) => {
            collect_operand_move(op, &mut out);
        }
        Rvalue::BinaryOp(_, lhs, rhs) => {
            collect_operand_move(lhs, &mut out);
            collect_operand_move(rhs, &mut out);
        }
        Rvalue::Aggregate(_, ops) => {
            for op in ops {
                collect_operand_move(op, &mut out);
            }
        }
        Rvalue::Ref { .. } | Rvalue::AddressOf(_) | Rvalue::Len(_) | Rvalue::Discriminant(_) => {}
    }
    out
}

fn collect_term_moves(kind: &TerminatorKind) -> Vec<LocalId> {
    let mut out = Vec::new();
    match kind {
        TerminatorKind::SwitchInt { discr, .. } | TerminatorKind::Assert { cond: discr, .. } => {
            collect_operand_move(discr, &mut out);
        }
        TerminatorKind::Call { func, args, .. } => {
            collect_operand_move(func, &mut out);
            for arg in args {
                collect_operand_move(arg, &mut out);
            }
        }
        TerminatorKind::Goto { .. }
        | TerminatorKind::Drop { .. }
        | TerminatorKind::Return
        | TerminatorKind::Unreachable => {}
    }
    out
}

fn rewrite_rvalue(
    rvalue: &mut Rvalue,
    copy_env: &HashMap<LocalId, LocalId>,
    rest_stmts: &[crate::ir::Statement],
    term: Option<&crate::ir::Terminator>,
    live_out: &BTreeSet<LocalId>,
) -> usize {
    match rvalue {
        Rvalue::Use(op) | Rvalue::UnaryOp(_, op) | Rvalue::Cast(_, op, _) => {
            rewrite_operand(op, copy_env, rest_stmts, term, live_out)
        }
        Rvalue::BinaryOp(_, lhs, rhs) => {
            rewrite_operand(lhs, copy_env, rest_stmts, term, live_out)
                + rewrite_operand(rhs, copy_env, rest_stmts, term, live_out)
        }
        Rvalue::Aggregate(_, ops) => ops
            .iter_mut()
            .map(|op| rewrite_operand(op, copy_env, rest_stmts, term, live_out))
            .sum(),
        Rvalue::Ref { .. } | Rvalue::AddressOf(_) | Rvalue::Len(_) | Rvalue::Discriminant(_) => 0,
    }
}

fn rewrite_operand(
    op: &mut Operand,
    copy_env: &HashMap<LocalId, LocalId>,
    rest_stmts: &[crate::ir::Statement],
    term: Option<&crate::ir::Terminator>,
    live_out: &BTreeSet<LocalId>,
) -> usize {
    match op {
        Operand::Copy(place) if place.projection.is_empty() => {
            if let Some(&src) = copy_env.get(&place.local) {
                *op = Operand::Copy(Place::from_local(src));
                return 1;
            }
            0
        }
        Operand::Move(place) if place.projection.is_empty() => {
            let local = place.local;
            if !live_out.contains(&local)
                && !is_local_referenced_later(local, rest_stmts, term)
                && let Some(&src) = copy_env.get(&local)
            {
                *op = Operand::Copy(Place::from_local(src));
                return 1;
            }
            0
        }
        _ => 0,
    }
}
