//! Reachability-based dead-function pruning for MIR modules.
//!
//! Traverses the call and function-reference graph starting from `roots` and
//! removes unreachable [`Body`] entries from a module map.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ae_ty::DefId;

use crate::ir::{
    AssertMessage, Body, ConstValue, Operand, Rvalue, StatementKind, TerminatorKind,
};

/// Summary statistics produced by [`prune_unreachable_functions`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PruneStats {
    pub functions_kept: usize,
    pub functions_removed: usize,
}

/// Retains only functions reachable from `roots` in `bodies`.
///
/// Performs a worklist traversal starting from all `roots` present in `bodies`,
/// conservatively discovering function references across all
/// [`Operand::Constant`] values in statements and terminators (both direct
/// calls and function-pointer constants) as well as [`Body::drop_fns`].
pub fn prune_unreachable_functions(
    bodies: &mut BTreeMap<String, Body>,
    roots: &[&str],
) -> PruneStats {
    let initial_len = bodies.len();
    if initial_len == 0 {
        return PruneStats::default();
    }

    let mut def_to_name: BTreeMap<DefId, String> = BTreeMap::new();
    for (name, body) in bodies.iter() {
        if let Some(def) = body.def {
            def_to_name.insert(def, name.clone());
        }
    }

    let mut reachable: BTreeSet<String> = BTreeSet::new();
    let mut worklist: VecDeque<String> = VecDeque::new();

    for &root in roots {
        if bodies.contains_key(root) && reachable.insert(root.to_string()) {
            worklist.push_back(root.to_string());
        }
    }

    while let Some(name) = worklist.pop_front() {
        let Some(body) = bodies.get(&name) else {
            continue;
        };
        let mut ctx = VisitCtx {
            body,
            bodies,
            def_to_name: &def_to_name,
            reachable: &mut reachable,
            worklist: &mut worklist,
        };
        ctx.visit_body();
    }

    bodies.retain(|name, _| reachable.contains(name));
    let functions_kept = bodies.len();
    PruneStats {
        functions_kept,
        functions_removed: initial_len - functions_kept,
    }
}

struct VisitCtx<'a> {
    body: &'a Body,
    bodies: &'a BTreeMap<String, Body>,
    def_to_name: &'a BTreeMap<DefId, String>,
    reachable: &'a mut BTreeSet<String>,
    worklist: &'a mut VecDeque<String>,
}

impl<'a> VisitCtx<'a> {
    fn mark_name(&mut self, name: &str) {
        if self.bodies.contains_key(name) && self.reachable.insert(name.to_string()) {
            self.worklist.push_back(name.to_string());
        }
    }

    fn mark_def(&mut self, def_id: DefId) {
        if let Some(name) = self.def_to_name.get(&def_id) {
            self.mark_name(name);
            return;
        }
        if let Some(name) = self
            .body
            .meta.intrinsics
            .get(&def_id)
            .or_else(|| self.body.meta.externs.get(&def_id))
        {
            self.mark_name(name);
        }
    }

    fn visit_body(&mut self) {
        for &(def_id, _, _) in self.body.meta.drop_fns.values() {
            self.mark_def(def_id);
        }
        for vtable in self.body.meta.dyn_vtables.values() {
            for method in &vtable.methods {
                self.mark_def(method.function);
            }
        }

        for block in &self.body.basic_blocks {
            for stmt in &block.statements {
                if let StatementKind::Assign(_, rvalue) = &stmt.kind {
                    self.visit_rvalue(rvalue);
                }
            }
            if let Some(term) = &block.terminator {
                self.visit_terminator(&term.kind);
            }
        }
    }

    fn visit_rvalue(&mut self, rvalue: &Rvalue) {
        match rvalue {
            Rvalue::Use(op) | Rvalue::UnaryOp(_, op) | Rvalue::Cast(_, op, _) => {
                self.visit_operand(op);
            }
            Rvalue::BinaryOp(_, lhs, rhs) => {
                self.visit_operand(lhs);
                self.visit_operand(rhs);
            }
            Rvalue::Aggregate(_, ops) => {
                for op in ops {
                    self.visit_operand(op);
                }
            }
            Rvalue::Ref { .. }
            | Rvalue::AddressOf(_)
            | Rvalue::Len(_)
            | Rvalue::Discriminant(_) => {}
        }
    }

    fn visit_terminator(&mut self, kind: &TerminatorKind) {
        match kind {
            TerminatorKind::SwitchInt { discr, .. } => {
                self.visit_operand(discr);
            }
            TerminatorKind::Call { func, args, .. } => {
                self.visit_operand(func);
                for arg in args {
                    self.visit_operand(arg);
                }
            }
            TerminatorKind::Assert { cond, msg, .. } => {
                self.visit_operand(cond);
                match msg {
                    AssertMessage::BoundsCheck { len, index } => {
                        self.visit_operand(len);
                        self.visit_operand(index);
                    }
                    AssertMessage::DivisionByZero(op) | AssertMessage::RemainderByZero(op) => {
                        self.visit_operand(op);
                    }
                    AssertMessage::Overflow(_, lhs, rhs) => {
                        self.visit_operand(lhs);
                        self.visit_operand(rhs);
                    }
                    AssertMessage::Custom(_) => {}
                }
            }
            TerminatorKind::Goto { .. }
            | TerminatorKind::Drop { .. }
            | TerminatorKind::Return
            | TerminatorKind::Unreachable => {}
        }
    }

    fn visit_operand(&mut self, op: &Operand) {
        let Operand::Constant(constant) = op else {
            return;
        };
        match &constant.value {
            ConstValue::FnDef(def_id) => self.mark_def(*def_id),
            ConstValue::String(name) => self.mark_name(name),
            ConstValue::Unit
            | ConstValue::Bool(_)
            | ConstValue::Char(_)
            | ConstValue::Int(_)
            | ConstValue::Float(_) => {}
        }
    }
}
