//! Fixed-point layout and spawn-site discovery across module MIR bodies.

use std::collections::BTreeMap;

use ae_mir::{
    AggregateKind, Body, ConstValue, Operand, Place, ProjectionElem, Rvalue, StatementKind,
    TerminatorKind,
};
use ae_ty::{DefId, TyKind};

use super::ModuleTypes;

impl ModuleTypes {
    pub fn collect(bodies: &[Body]) -> Self {
        let mut types = Self::default();

        // Register all declared nominal/array types first.
        for body in bodies {
            for (vtid, vtable) in &body.meta.dyn_vtables {
                types
                    .dyn_vtables
                    .entry(*vtid)
                    .or_insert_with(|| vtable.clone());
                types.has_dyn_traits = true;
            }
            for decl in &body.locals {
                types.register_ty(decl.ty);
            }
            for (params, ret) in body.meta.extern_sigs.values() {
                types.register_ty(*ret);
                for param in params {
                    types.register_ty(*param);
                }
            }
            for (id, pointee) in &body.meta.pointees {
                types.pointees.entry(*id).or_insert(*pointee);
            }
            for (sig, signature) in &body.meta.fn_sigs {
                types
                    .fn_sigs
                    .entry(*sig)
                    .or_insert_with(|| signature.clone());
            }
            for (sid, drop) in &body.meta.drop_fns {
                types.drop_fns.entry(*sid).or_insert_with(|| drop.clone());
            }
            for (elem_id, elem_ty) in &body.meta.vector_elems {
                types.vector_elems.entry(*elem_id).or_insert(*elem_ty);
                if matches!(elem_ty, TyKind::DynTrait(_)) {
                    types.has_dyn_traits = true;
                }
            }
            for (elem_id, elem_ty) in &body.meta.slice_elems {
                types.slice_elems.entry(*elem_id).or_insert(*elem_ty);
                if matches!(elem_ty, TyKind::DynTrait(_)) {
                    types.has_dyn_traits = true;
                }
            }
            for (map_id, pair) in &body.meta.map_types {
                types.map_types.entry(*map_id).or_insert(*pair);
                if matches!(pair.0, TyKind::DynTrait(_))
                    || matches!(pair.1, TyKind::DynTrait(_))
                {
                    types.has_dyn_traits = true;
                }
            }
            for variants in body.meta.enum_layouts.values() {
                for fields in variants {
                    if fields.iter().any(|ty| matches!(ty, TyKind::DynTrait(_))) {
                        types.has_dyn_traits = true;
                    }
                }
            }
            // Declared field layouts are authoritative; the fixed-point pass
            // below only fills shapes the body never spelled out.
            for (sid, fields) in &body.meta.struct_layouts {
                if fields.iter().any(|ty| matches!(ty, TyKind::DynTrait(_))) {
                    types.has_dyn_traits = true;
                }
                let slots = types.structs.entry(*sid).or_default();
                if slots.len() < fields.len() {
                    slots.resize(fields.len(), None);
                }
                for (slot, ty) in slots.iter_mut().zip(fields) {
                    *slot = Some(*ty);
                }
            }
        }

        // Fixed-point pass (up to 4 iterations) to propagate field/element types
        // from Aggregates and Place projections.
        for _ in 0..4 {
            for body in bodies {
                types.scan_body(body);
            }
        }

        // A thread trampoline stores the closure's return value in its
        // context; the return type comes from the closure body.
        let rets: BTreeMap<DefId, TyKind> = bodies
            .iter()
            .filter_map(|body| {
                body.def.map(|def| {
                    (
                        def,
                        body.locals
                            .first()
                            .map(|local| local.ty)
                            .unwrap_or(TyKind::Unit),
                    )
                })
            })
            .collect();
        for (def, (_, ret)) in types.thread_spawns.iter_mut() {
            if let Some(found) = rets.get(def) {
                *ret = *found;
            }
        }

        types
    }

    fn register_ty(&mut self, ty: TyKind) {
        match ty {
            TyKind::Struct(id) => {
                self.structs.entry(id).or_default();
            }
            TyKind::Closure(id) => {
                self.closures.entry(id).or_default();
            }
            TyKind::Enum(_, id) => {
                self.enums.entry(id).or_default();
            }
            TyKind::ArrayOf(elem_id, len) => {
                self.arrays.entry((elem_id, len)).or_insert(None);
            }
            TyKind::DynTrait(_) => {
                self.has_dyn_traits = true;
            }
            _ => {}
        }
    }

    fn scan_body(&mut self, body: &Body) {
        // Seed every declared variant from the body's layout table: a match
        // arm binds a payload the body may never construct, and the union
        // typedef still needs that member.
        for (id, variants) in &body.meta.enum_layouts {
            let entry = self.enums.entry(*id).or_default();
            for (variant, fields) in variants.iter().enumerate() {
                let slots = entry.entry(variant).or_default();
                let field_tys: Vec<Option<TyKind>> = fields.iter().map(|ty| Some(*ty)).collect();
                ensure_field_slots(slots, &field_tys);
            }
        }
        for bb in &body.basic_blocks {
            for stmt in &bb.statements {
                match &stmt.kind {
                    StatementKind::Assign(place, rvalue) => {
                        self.scan_rvalue(body, rvalue);
                        if let Some(rhs_ty) = self.infer_rvalue_ty(body, rvalue) {
                            self.record_place_write_ty(body, place, rhs_ty);
                        }
                    }
                    StatementKind::SetDiscriminant {
                        place,
                        variant_index,
                    } => {
                        if let Some(TyKind::Enum(_, id)) = self.infer_place_ty(body, place) {
                            self.enums
                                .entry(id)
                                .or_default()
                                .entry(*variant_index)
                                .or_default();
                        }
                    }
                    StatementKind::StorageLive(_)
                    | StatementKind::StorageDead(_)
                    | StatementKind::Drop(_)
                    | StatementKind::Nop => {}
                }
            }
            if let Some(term) = &bb.terminator
                && let TerminatorKind::Call { func, args, .. } = &term.kind
            {
                self.scan_task_spawn(body, func, args);
            }
        }
    }

    /// Records a spawn site's callable and captured slot types, so the module
    /// can emit one context struct and entry trampoline per lifted function.
    fn scan_task_spawn(&mut self, body: &Body, func: &Operand, args: &[Operand]) {
        let Operand::Constant(c) = func else { return };
        let ConstValue::FnDef(def_id) = &c.value else {
            return;
        };
        let Some(name) = body.meta.intrinsics.get(def_id) else {
            return;
        };
        if name == "thread_spawn" {
            // Thread spawn passes the callable last: [slots..., callable].
            // A `fn() -> T` callable is a value, not a DefId: the trampoline
            // calls through the packaged pointer instead of naming a function.
            let Some(callable) = args.last() else {
                return;
            };
            if let Some(sig) = self.infer_operand_ty(body, callable).and_then(|ty| match ty {
                TyKind::Fn(sig) => Some(sig),
                _ => None,
            }) {
                self.thread_fn_spawns.insert(sig);
                return;
            }
            let Operand::Constant(callable) = callable else {
                return;
            };
            let ConstValue::FnDef(closure_id) = &callable.value else {
                return;
            };
            let slots: Vec<TyKind> = args[..args.len().saturating_sub(1)]
                .iter()
                .filter_map(|op| self.infer_operand_ty(body, op))
                .collect();
            self.thread_spawns
                .entry(*closure_id)
                .or_insert((slots, TyKind::Unit));
            return;
        }
        if !matches!(name.as_str(), "task_spawn" | "scope_spawn" | "pool_spawn") {
            return;
        }
        let Some(Operand::Constant(callable)) = args.get(1) else {
            return;
        };
        let ConstValue::FnDef(closure_id) = &callable.value else {
            return;
        };
        let slots: Vec<TyKind> = args[2..]
            .iter()
            .filter_map(|op| self.infer_operand_ty(body, op))
            .collect();
        self.task_spawns.entry(*closure_id).or_insert(slots);
    }

    fn scan_rvalue(&mut self, body: &Body, rvalue: &Rvalue) {
        match rvalue {
            Rvalue::Aggregate(kind, ops) => {
                let op_tys: Vec<Option<TyKind>> =
                    ops.iter().map(|op| self.infer_operand_ty(body, op)).collect();
                match kind {
                    AggregateKind::Struct(id) => {
                        let fields = self.structs.entry(*id).or_default();
                        ensure_field_slots(fields, &op_tys);
                    }
                    AggregateKind::Closure(id) => {
                        let fields = self.closures.entry(*id).or_default();
                        ensure_field_slots(fields, &op_tys);
                    }
                    AggregateKind::Enum(id, variant) => {
                        let variants = self.enums.entry(*id).or_default();
                        let fields = variants.entry(*variant).or_default();
                        ensure_field_slots(fields, &op_tys);
                    }
                    AggregateKind::Array(elem_ty, elem_id) => {
                        // The literal names its interned element id, so two
                        // arrays of the same length never share a slot.
                        self.register_ty(*elem_ty);
                        self.arrays.insert((*elem_id, ops.len()), Some(*elem_ty));
                    }
                    AggregateKind::Tuple => {}
                }
            }
            Rvalue::Cast(_, _, target_ty) => {
                self.register_ty(*target_ty);
            }
            _ => {}
        }
    }

    fn record_place_write_ty(&mut self, body: &Body, place: &Place, written_ty: TyKind) {
        let Some(base_decl) = body.local_decl(place.local) else {
            return;
        };
        let mut cur_ty = base_decl.ty;
        let mut active_variant: Option<usize> = None;

        for (i, elem) in place.projection.iter().enumerate() {
            let is_last = i + 1 == place.projection.len();
            match elem {
                ProjectionElem::Downcast(v) => {
                    active_variant = Some(*v);
                    if let TyKind::Enum(_, id) = cur_ty {
                        self.enums.entry(id).or_default().entry(*v).or_default();
                    }
                }
                ProjectionElem::Field(fidx) => match cur_ty {
                    TyKind::Struct(id) => {
                        let fields = self.structs.entry(id).or_default();
                        if fields.len() <= *fidx {
                            fields.resize(*fidx + 1, None);
                        }
                        if is_last && fields[*fidx].is_none() {
                            fields[*fidx] = Some(written_ty);
                        }
                        if let Some(next_ty) = fields.get(*fidx).and_then(|t| *t) {
                            cur_ty = next_ty;
                        } else {
                            return;
                        }
                    }
                    TyKind::Closure(id) => {
                        let fields = self.closures.entry(id).or_default();
                        if fields.len() <= *fidx {
                            fields.resize(*fidx + 1, None);
                        }
                        if is_last && fields[*fidx].is_none() {
                            fields[*fidx] = Some(written_ty);
                        }
                        if let Some(next_ty) = fields.get(*fidx).and_then(|t| *t) {
                            cur_ty = next_ty;
                        } else {
                            return;
                        }
                    }
                    TyKind::Enum(_, id) => {
                        let v = active_variant.unwrap_or(0);
                        let fields = self.enums.entry(id).or_default().entry(v).or_default();
                        if fields.len() <= *fidx {
                            fields.resize(*fidx + 1, None);
                        }
                        if is_last && fields[*fidx].is_none() {
                            fields[*fidx] = Some(written_ty);
                        }
                        if let Some(next_ty) = fields.get(*fidx).and_then(|t| *t) {
                            cur_ty = next_ty;
                        } else {
                            return;
                        }
                    }
                    _ => return,
                },
                ProjectionElem::Index(_) => {
                    if let TyKind::ArrayOf(elem_id, len) = cur_ty {
                        if is_last {
                            self.arrays
                                .entry((elem_id, len))
                                .and_modify(|slot| {
                                    if slot.is_none() {
                                        *slot = Some(written_ty);
                                    }
                                })
                                .or_insert(Some(written_ty));
                        }
                        if let Some(elem_ty) = self.arrays.get(&(elem_id, len)).and_then(|t| *t) {
                            cur_ty = elem_ty;
                        } else {
                            return;
                        }
                    } else if let TyKind::Vector(elem_id) = cur_ty {
                        if let Some(elem_ty) = self.vector_elems.get(&elem_id).copied() {
                            cur_ty = elem_ty;
                        } else {
                            return;
                        }
                    } else {
                        return;
                    }
                }
                ProjectionElem::Deref => return,
            }
        }

        // Also match ArrayOf(elem_id, len) when assigning an AggregateKind::Array directly
        if place.projection.is_empty()
            && let TyKind::ArrayOf(elem_id, len) = base_decl.ty
            && let Some(elem_ty) = self.arrays.get(&(elem_id, len)).and_then(|t| *t)
        {
            self.arrays.insert((elem_id, len), Some(elem_ty));
        }
    }
}

fn ensure_field_slots(fields: &mut Vec<Option<TyKind>>, op_tys: &[Option<TyKind>]) {
    if fields.len() < op_tys.len() {
        fields.resize(op_tys.len(), None);
    }
    for (slot, ty) in fields.iter_mut().zip(op_tys.iter()) {
        if slot.is_none() {
            *slot = *ty;
        }
    }
}
