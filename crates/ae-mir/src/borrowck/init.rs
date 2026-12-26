//! Field-granular initialization & move dataflow for MIR borrow checking.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::analysis::Cfg;
use crate::ir::{
    BasicBlockId, Body, Operand, Place, ProjectionElem, Rvalue, StatementKind, TerminatorKind,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum PathInitState {
    Uninit,
    Init,
    Moved,
    MaybeInit,
}

impl PathInitState {
    fn join(self, other: Self) -> Self {
        if self == other {
            self
        } else {
            Self::MaybeInit
        }
    }
}

/// Hierarchical initialization tree for a single local variable.
///
/// `default_state` applies to all fields not explicitly overridden in `fields`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LocalInitTree {
    default_state: PathInitState,
    fields: BTreeMap<usize, LocalInitTree>,
}

impl LocalInitTree {
    pub(super) fn uniform(state: PathInitState) -> Self {
        Self {
            default_state: state,
            fields: BTreeMap::new(),
        }
    }

    fn join(&self, other: &Self) -> Self {
        let default_state = self.default_state.join(other.default_state);
        let mut fields = BTreeMap::new();

        let keys: BTreeSet<usize> = self
            .fields
            .keys()
            .chain(other.fields.keys())
            .copied()
            .collect();

        for key in keys {
            let a = self
                .fields
                .get(&key)
                .cloned()
                .unwrap_or_else(|| Self::uniform(self.default_state));
            let b = other
                .fields
                .get(&key)
                .cloned()
                .unwrap_or_else(|| Self::uniform(other.default_state));
            let joined = a.join(&b);
            if !(joined.fields.is_empty() && joined.default_state == default_state) {
                fields.insert(key, joined);
            }
        }

        Self {
            default_state,
            fields,
        }
    }

    fn effective_state(&self) -> PathInitState {
        let mut acc = self.default_state;
        for child in self.fields.values() {
            acc = acc.join(child.effective_state());
        }
        acc
    }

    pub(super) fn is_partially_moved(&self) -> bool {
        if self.default_state == PathInitState::Moved {
            return false;
        }
        self.fields.values().any(|child| {
            child.default_state == PathInitState::Moved
                || child.is_partially_moved()
                || child.fields.values().any(|grand| grand.default_state == PathInitState::Moved)
        })
    }

    pub(super) fn get_path(&self, path: &[usize]) -> PathInitState {
        let mut cur = self;
        for &field in path {
            if let Some(child) = cur.fields.get(&field) {
                cur = child;
            } else {
                return cur.default_state;
            }
        }
        cur.effective_state()
    }

    fn set_path(&mut self, path: &[usize], state: PathInitState) {
        if path.is_empty() {
            self.default_state = state;
            self.fields.clear();
            return;
        }
        let first = path[0];
        let rest = &path[1..];
        let default = self.default_state;
        let child = self
            .fields
            .entry(first)
            .or_insert_with(|| Self::uniform(default));
        child.set_path(rest, state);
        if child.fields.is_empty() && child.default_state == self.default_state {
            self.fields.remove(&first);
        }
    }
}

/// Extracted owned field path before any `Deref` or `Index`.
pub(super) struct PlacePathInfo {
    pub(super) fields: Vec<usize>,
    pub(super) has_deref: bool,
    pub(super) has_index: bool,
}

pub(super) fn extract_place_path(place: &Place) -> PlacePathInfo {
    let mut fields = Vec::new();
    let mut has_deref = false;
    let mut has_index = false;

    for elem in &place.projection {
        match elem {
            ProjectionElem::Field(idx) => {
                if !has_deref && !has_index {
                    fields.push(*idx);
                }
            }
            ProjectionElem::Downcast(_) => {}
            ProjectionElem::Deref => {
                has_deref = true;
                break;
            }
            ProjectionElem::Index(_) => {
                has_index = true;
                break;
            }
        }
    }

    PlacePathInfo {
        fields,
        has_deref,
        has_index,
    }
}

pub(super) fn compute_field_init_dataflow(body: &Body, cfg: &Cfg) -> Vec<Vec<LocalInitTree>> {
    let num_blocks = body.basic_blocks.len();
    let num_locals = body.locals.len();

    let mut entry_states =
        vec![vec![LocalInitTree::uniform(PathInitState::Uninit); num_locals]; num_blocks];
    let mut exit_states =
        vec![vec![LocalInitTree::uniform(PathInitState::Uninit); num_locals]; num_blocks];

    if num_blocks == 0 {
        return entry_states;
    }

    let mut init_entry = vec![LocalInitTree::uniform(PathInitState::Uninit); num_locals];
    let arg_end = body.arg_count.min(num_locals.saturating_sub(1));
    for slot in init_entry.iter_mut().take(arg_end + 1).skip(1) {
        *slot = LocalInitTree::uniform(PathInitState::Init);
    }
    entry_states[0] = init_entry;

    let mut initialized_block = vec![false; num_blocks];
    let mut worklist: VecDeque<BasicBlockId> = cfg.rpo.iter().copied().collect();
    let mut in_queue = vec![false; num_blocks];
    for &bb in &cfg.rpo {
        in_queue[bb.index()] = true;
    }

    while let Some(bb_id) = worklist.pop_front() {
        let idx = bb_id.index();
        in_queue[idx] = false;
        if !cfg.is_reachable(bb_id) {
            continue;
        }

        let new_entry = if idx == 0 && cfg.predecessors(bb_id).is_empty() {
            entry_states[0].clone()
        } else {
            let mut joined: Option<Vec<LocalInitTree>> = if idx == 0 {
                Some(entry_states[0].clone())
            } else {
                None
            };
            for &pred in cfg.predecessors(bb_id) {
                if !initialized_block[pred.index()] {
                    continue;
                }
                let pred_exit = &exit_states[pred.index()];
                match &mut joined {
                    None => joined = Some(pred_exit.clone()),
                    Some(acc) => {
                        for (a, b) in acc.iter_mut().zip(pred_exit.iter()) {
                            *a = a.join(b);
                        }
                    }
                }
            }
            joined.unwrap_or_else(|| {
                vec![LocalInitTree::uniform(PathInitState::Uninit); num_locals]
            })
        };

        entry_states[idx] = new_entry.clone();
        let mut state = new_entry;
        if let Some(bb) = body.basic_blocks.get(idx) {
            for stmt in &bb.statements {
                transfer_init_stmt(&stmt.kind, &mut state);
            }
            if let Some(term) = &bb.terminator {
                transfer_init_term(&term.kind, &mut state);
            }
        }

        let changed = !initialized_block[idx] || exit_states[idx] != state;
        initialized_block[idx] = true;
        if changed {
            exit_states[idx] = state;
            for &succ in cfg.successors(bb_id) {
                if !in_queue[succ.index()] {
                    in_queue[succ.index()] = true;
                    worklist.push_back(succ);
                }
            }
        }
    }

    entry_states
}

pub(super) fn apply_move_place(place: &Place, state: &mut [LocalInitTree]) {
    let info = extract_place_path(place);
    if info.has_deref {
        return;
    }
    if let Some(tree) = state.get_mut(place.local.index()) {
        if info.has_index {
            tree.set_path(&info.fields, PathInitState::MaybeInit);
        } else {
            tree.set_path(&info.fields, PathInitState::Moved);
        }
    }
}

fn apply_write_place(place: &Place, state: &mut [LocalInitTree]) {
    let info = extract_place_path(place);
    if info.has_deref || info.has_index {
        return;
    }
    if let Some(tree) = state.get_mut(place.local.index()) {
        tree.set_path(&info.fields, PathInitState::Init);
    }
}

fn apply_drop_place(place: &Place, state: &mut [LocalInitTree]) {
    apply_move_place(place, state);
}

fn apply_rvalue_moves(rvalue: &Rvalue, state: &mut [LocalInitTree]) {
    match rvalue {
        Rvalue::Use(op) | Rvalue::UnaryOp(_, op) | Rvalue::Cast(_, op, _) => {
            if let Operand::Move(p) = op {
                apply_move_place(p, state);
            }
        }
        Rvalue::BinaryOp(_, lhs, rhs) => {
            if let Operand::Move(p) = lhs {
                apply_move_place(p, state);
            }
            if let Operand::Move(p) = rhs {
                apply_move_place(p, state);
            }
        }
        Rvalue::Aggregate(_, ops) => {
            for op in ops {
                if let Operand::Move(p) = op {
                    apply_move_place(p, state);
                }
            }
        }
        Rvalue::Ref { .. } | Rvalue::AddressOf(_) | Rvalue::Len(_) | Rvalue::Discriminant(_) => {}
    }
}

pub(super) fn transfer_init_stmt(kind: &StatementKind, state: &mut [LocalInitTree]) {
    match kind {
        StatementKind::Assign(place, rvalue) => {
            apply_rvalue_moves(rvalue, state);
            apply_write_place(place, state);
        }
        StatementKind::StorageLive(local) | StatementKind::StorageDead(local) => {
            if let Some(tree) = state.get_mut(local.index()) {
                *tree = LocalInitTree::uniform(PathInitState::Uninit);
            }
        }
        StatementKind::SetDiscriminant { place, .. } => {
            let info = extract_place_path(place);
            if !info.has_deref
                && !info.has_index
                && let Some(tree) = state.get_mut(place.local.index())
                && tree.get_path(&info.fields) == PathInitState::Uninit
            {
                tree.set_path(&info.fields, PathInitState::MaybeInit);
            }
        }
        StatementKind::Drop(place) => apply_drop_place(place, state),
        StatementKind::Nop => {}
    }
}

pub(super) fn transfer_init_term(kind: &TerminatorKind, state: &mut [LocalInitTree]) {
    match kind {
        TerminatorKind::SwitchInt { discr, .. } => {
            if let Operand::Move(p) = discr {
                apply_move_place(p, state);
            }
        }
        TerminatorKind::Call {
            func,
            args,
            destination,
            target,
        } => {
            if let Operand::Move(p) = func {
                apply_move_place(p, state);
            }
            for arg in args {
                if let Operand::Move(p) = arg {
                    apply_move_place(p, state);
                }
            }
            if target.is_some() {
                apply_write_place(destination, state);
            }
        }
        TerminatorKind::Drop { place, .. } => apply_drop_place(place, state),
        TerminatorKind::Assert { cond, .. } => {
            if let Operand::Move(p) = cond {
                apply_move_place(p, state);
            }
        }
        TerminatorKind::Goto { .. } | TerminatorKind::Return | TerminatorKind::Unreachable => {}
    }
}
