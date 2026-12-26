//! Place, field path, array index, map place, and call/spawn argument lowering.

use ae_mir::{BorrowKind, ConstValue, Constant, LocalId, Operand, Place, ProjectionElem, Rvalue};
use ae_ty::{DefId, IntTy, TyKind};

use super::PureMirBuilder;
use super::types::vector_ty;
use crate::frontend::mir::expr_type;
use crate::frontend::{Argument, Expr, MapPlace, Type};

impl PureMirBuilder<'_> {
    pub(super) fn lower_place(&mut self, expr: &Expr) -> Place {
        match expr {
            Expr::Variable(id, ty, ..) => {
                let (local, _) = self.ensure_var(*id, *ty);
                Place::from_local(local)
            }
            Expr::Field(base, fname, _) => self.lower_field_place(base, fname),
            Expr::DerefPtr(inner, ..) => self.lower_place(inner).project(ProjectionElem::Deref),
            other => {
                let ty = expr_type(other, self.ctx);
                let rvalue = self.lower_expr(other);
                let temp = self.assign_to_temp(ty, rvalue);
                Place::from_local(temp)
            }
        }
    }

    /// A place behind an explicit `&mut` borrow keeps the addressable element
    /// projection instead of materializing a temporary: `&mut items[0]` writes
    /// through the vector's element storage.
    pub(super) fn lower_mutable_place(&mut self, expr: &Expr) -> Place {
        match expr {
            Expr::VecIndexOf(base, index, ..) => {
                let mut place = self.lower_place(base);
                let idx_local = self.lower_index_local(index);
                place.projection.push(ProjectionElem::Index(idx_local));
                place
            }
            Expr::Index(id, len, index, line, column, elem) => {
                let arr_id = self.ctx.find_array_elem(*elem).unwrap_or(0);
                let (local, _) = self.ensure_var(*id, TyKind::ArrayOf(arr_id, *len));
                let idx_local = self.lower_array_index(index, *len, *line, *column);
                Place::from_local(local).project(ProjectionElem::Index(idx_local))
            }
            Expr::SliceIndex(slot, index, .., elem) => {
                let elem_id = self.ctx.find_slice_elem(*elem).unwrap_or(0);
                let (local, _) = self.ensure_var(*slot, TyKind::SliceMut(elem_id));
                let idx_local = self.lower_index_local(index);
                Place::from_local(local).project(ProjectionElem::Index(idx_local))
            }
            _ => self.lower_place(expr),
        }
    }

    pub(super) fn lower_field_place(&mut self, base: &Expr, fname: &str) -> Place {
        let base_ty = expr_type(base, self.ctx);
        let mut place = self.lower_place(base);
        match base_ty {
            TyKind::StructRef(sid) | TyKind::StructMut(sid) => {
                place.projection.push(ProjectionElem::Deref);
                let idx = self.resolve_field_index(sid, fname);
                place.projection.push(ProjectionElem::Field(idx));
            }
            TyKind::Struct(sid) => {
                let idx = self.resolve_field_index(sid, fname);
                place.projection.push(ProjectionElem::Field(idx));
            }
            _ => {
                place.projection.push(ProjectionElem::Field(0));
            }
        }
        place
    }

    pub(super) fn build_field_path_place(
        &self,
        root: LocalId,
        base_ty: TyKind,
        path: &[(String, Type)],
    ) -> Place {
        let mut place = Place::from_local(root);
        let mut cur_ty = base_ty;
        for (fname, step_ty) in path {
            match cur_ty {
                TyKind::StructRef(sid) | TyKind::StructMut(sid) => {
                    place.projection.push(ProjectionElem::Deref);
                    place
                        .projection
                        .push(ProjectionElem::Field(self.resolve_field_index(sid, fname)));
                }
                TyKind::Struct(sid) => {
                    place
                        .projection
                        .push(ProjectionElem::Field(self.resolve_field_index(sid, fname)));
                }
                _ => {
                    place.projection.push(ProjectionElem::Field(0));
                }
            }
            cur_ty = *step_ty;
        }
        place
    }

    pub(super) fn field_vector_place(
        &mut self,
        id: usize,
        path: &[(String, Type)],
        base_ty: Type,
        _elem_ty: Type,
    ) -> Place {
        let (local, _) = self.ensure_var(id, base_ty);
        self.build_field_path_place(local, base_ty, path)
    }

    fn resolve_field_index(&self, sid: usize, fname: &str) -> usize {
        self.structs
            .get(sid)
            .and_then(|def| def.fields.iter().position(|(n, _)| n == fname))
            .unwrap_or(0)
    }

    fn lower_index_local(&mut self, index: &Expr) -> LocalId {
        match index {
            Expr::Variable(id, ty, ..) if matches!(ty, TyKind::Int(_)) => {
                self.ensure_var(*id, *ty).0
            }
            other => {
                let op = self.lower_operand(other);
                self.assign_to_temp(TyKind::Int(IntTy::I64), Rvalue::Use(op))
            }
        }
    }

    /// An array index, bounds-checked unless the frontend can prove it in range
    /// (M2.10): a fixed array's length is part of its type, so a constant index
    /// inside `len` elides the check, and every other index goes through
    /// `ae_array_index`, which traps at the access site (ADR-0240).
    pub(super) fn lower_array_index(
        &mut self,
        index: &Expr,
        len: usize,
        line: usize,
        column: usize,
    ) -> LocalId {
        let idx_local = self.lower_index_local(index);
        let constant_in_range = matches!(index, Expr::Number(n) if *n >= 0 && (*n as usize) < len);
        if constant_in_range {
            return idx_local;
        }
        let len_op = Operand::Constant(Constant::new(
            TyKind::Int(IntTy::I64),
            ConstValue::Int(len as i128),
        ));
        self.pending_span = Some(self.span_at(line, column));
        self.emit_intrinsic_call(
            "array_index",
            vec![Operand::Copy(Place::from_local(idx_local)), len_op],
            TyKind::Int(IntTy::I64),
        )
    }

    /// Appends the context fields for a spawned closure's borrow captures, after
    /// its moved value captures: the lifted function takes those views/refs in
    /// the same order.
    pub(super) fn append_spawn_borrows(&mut self, ops: &mut Vec<Operand>, callable: &Expr) {
        let Expr::ClosureLit(cid) = callable else {
            return;
        };
        for (outer, hidden) in self.ctx.closure_borrow_captures(*cid) {
            if let Some(op) = self.spawn_borrow_operand(outer, hidden) {
                ops.push(op);
            }
        }
    }

    /// The context field for one borrow capture of a spawned closure: a
    /// string view, a vector reference or a struct reference of the parent's
    /// slot, in the same form the lifted function's parameter carries.
    fn spawn_borrow_operand(&mut self, outer: usize, hidden: TyKind) -> Option<Operand> {
        match hidden {
            TyKind::StrView => {
                let (local, _) = self.ensure_var(outer, TyKind::String);
                let view = self.emit_intrinsic_call(
                    "string_view",
                    vec![Operand::Copy(Place::from_local(local))],
                    TyKind::StrView,
                );
                Some(Operand::Copy(Place::from_local(view)))
            }
            TyKind::VectorRef(id) => {
                let (local, _) = self.ensure_var(outer, TyKind::Vector(id));
                let temp = self.assign_to_temp(
                    TyKind::VectorRef(id),
                    Rvalue::Ref {
                        borrow_kind: BorrowKind::Shared,
                        place: Place::from_local(local),
                    },
                );
                Some(Operand::Copy(Place::from_local(temp)))
            }
            TyKind::StructRef(sid) => {
                let (local, _) = self.ensure_var(outer, TyKind::Struct(sid));
                let temp = self.assign_to_temp(
                    TyKind::StructRef(sid),
                    Rvalue::Ref {
                        borrow_kind: BorrowKind::Shared,
                        place: Place::from_local(local),
                    },
                );
                Some(Operand::Copy(Place::from_local(temp)))
            }
            _ => None,
        }
    }

    pub(super) fn lower_args(&mut self, args: &[Argument]) -> (Vec<Operand>, Vec<LocalId>) {
        let mut ops = Vec::with_capacity(args.len());
        let mut drops = Vec::new();
        for arg in args {
            match arg {
                // A by-value argument is a moving position: the callee owns it.
                Argument::Value(e) => ops.push(self.lower_operand_moving(e)),
                Argument::View(e) => {
                    let (op, owned_temp) = self.lower_readonly_operand(e);
                    // A view of a materialized owned temporary keeps that
                    // temporary alive only for the call; the caller releases
                    // it once the call returns.
                    if let Some(temp) = owned_temp {
                        drops.push(temp);
                    }
                    if expr_type(e, self.ctx) == TyKind::StrView {
                        ops.push(op);
                    } else {
                        let temp = self.emit_intrinsic_call("string_view", vec![op], TyKind::StrView);
                        ops.push(Operand::Copy(Place::from_local(temp)));
                    }
                }
                Argument::Borrow(slot, take_address) => {
                    let ty = self
                        .var_map
                        .get(slot)
                        .map(|(_, t)| *t)
                        .unwrap_or(TyKind::Int(IntTy::I64));
                    let (local, _) = self.ensure_var(*slot, ty);
                    let place = Place::from_local(local);
                    let op = if *take_address {
                        let ptr_ty = self
                            .ctx
                            .find_pointee(ty)
                            .map(TyKind::PtrMut)
                            .unwrap_or(TyKind::PtrMut(0));
                        let temp = self.assign_to_temp(
                            ptr_ty,
                            Rvalue::Ref {
                                borrow_kind: BorrowKind::Shared,
                                place,
                            },
                        );
                        Operand::Copy(Place::from_local(temp))
                    } else {
                        Operand::Copy(place)
                    };
                    ops.push(op);
                }
                Argument::FnPtr(id, sig) => {
                    self.record_fn_sig(*sig);
                    ops.push(Operand::Constant(Constant::new(
                        TyKind::Fn(*sig),
                        ConstValue::FnDef(DefId(*id as u32)),
                    )));
                }
            }
        }
        (ops, drops)
    }

    pub(super) fn lower_map_place(&mut self, place: &MapPlace) -> Operand {
        match place {
            MapPlace::Var(id, _, map_id) => {
                let ty = TyKind::MapOf(*map_id);
                let (local, _) = self.ensure_var(*id, ty);
                Operand::Copy(Place::from_local(local))
            }
            MapPlace::VarBorrow(id, _, map_id) => {
                let ty = TyKind::MapRef(*map_id);
                let (local, _) = self.ensure_var(*id, ty);
                Operand::Copy(Place::from_local(local))
            }
            // An unbound deref chain (ADR-0245 rung 5): lower the deref
            // expression to the operand the map call consumes. A vector
            // index of a map is a place into the slot, so the call borrows
            // the header instead of copying it out of the vector.
            MapPlace::Pointer(expr, _, _) => {
                if let Some(place) = self.map_index_place(expr) {
                    Operand::Copy(place)
                } else {
                    self.lower_operand(expr)
                }
            }
            MapPlace::Field(id, fname, _, map_id) | MapPlace::FieldPtr(id, fname, _, map_id) => {
                let ty = TyKind::MapOf(*map_id);
                let (local, base_ty) = self.ensure_var(*id, ty);
                let mut p = Place::from_local(local);
                match base_ty {
                    TyKind::StructRef(sid) | TyKind::StructMut(sid) => {
                        p.projection.push(ProjectionElem::Deref);
                        p.projection
                            .push(ProjectionElem::Field(self.resolve_field_index(sid, fname)));
                    }
                    TyKind::Struct(sid) => {
                        p.projection
                            .push(ProjectionElem::Field(self.resolve_field_index(sid, fname)));
                    }
                    _ => p.projection.push(ProjectionElem::Field(0)),
                }
                Operand::Copy(p)
            }
            // A nested map field (`a.m.counts`): project every struct field
            // from the root, starting with a deref when the root is a borrow.
            MapPlace::FieldPath(id, path, _, _, map_id) => {
                let ty = TyKind::MapOf(*map_id);
                let (local, mut current) = self.ensure_var(*id, ty);
                let mut p = Place::from_local(local);
                if let TyKind::StructRef(sid) | TyKind::StructMut(sid) = current {
                    p.projection.push(ProjectionElem::Deref);
                    current = TyKind::Struct(sid);
                }
                for fname in path {
                    let TyKind::Struct(sid) = current else { break };
                    p.projection
                        .push(ProjectionElem::Field(self.resolve_field_index(sid, fname)));
                    current = self
                        .structs
                        .get(sid)
                        .and_then(|def| def.fields.iter().find(|(n, _)| n == fname).map(|(_, ty)| *ty))
                        .unwrap_or(TyKind::Unit);
                }
                Operand::Copy(p)
            }
        }
    }

    /// Place of a map stored in a vector slot (`xs[i]`, `row[i]`). The
    /// projection keeps the map header in the vector; copying it out would
    /// alias the table and drop it twice.
    fn map_index_place(&mut self, expr: &Expr) -> Option<Place> {
        match expr {
            Expr::VecIndex(id, index, line, column, borrowed, elem)
                if matches!(elem, Type::MapOf(_)) =>
            {
                let vec_ty = vector_ty(self.ctx, *elem, *borrowed);
                let (local, _) = self.ensure_var(*id, vec_ty);
                let idx_local = self.lower_index_local(index);
                self.pending_span = Some(self.span_at(*line, *column));
                Some(Place::from_local(local).project(ProjectionElem::Index(idx_local)))
            }
            Expr::VecIndexOf(base, index, line, column, elem)
                if matches!(elem, Type::MapOf(_)) =>
            {
                let mut place = self
                    .map_index_place(base)
                    .unwrap_or_else(|| self.lower_place(base));
                let idx_local = self.lower_index_local(index);
                self.pending_span = Some(self.span_at(*line, *column));
                place.projection.push(ProjectionElem::Index(idx_local));
                Some(place)
            }
            _ => None,
        }
    }

    pub(super) fn string_base_operand(&mut self, id: usize, field: &Option<String>) -> Operand {
        let (local, base_ty) = self.ensure_var(id, TyKind::String);
        let mut place = Place::from_local(local);
        if let Some(fname) = field {
            match base_ty {
                TyKind::StructRef(sid) | TyKind::StructMut(sid) => {
                    place.projection.push(ProjectionElem::Deref);
                    place
                        .projection
                        .push(ProjectionElem::Field(self.resolve_field_index(sid, fname)));
                }
                TyKind::Struct(sid) => {
                    place
                        .projection
                        .push(ProjectionElem::Field(self.resolve_field_index(sid, fname)));
                }
                _ => place.projection.push(ProjectionElem::Field(0)),
            }
        }
        Operand::Copy(place)
    }
}
