//! Expression, operand, and payload-binding lowering for pure MIR.

use ae_mir::{
    AggregateKind, BinOp, BorrowKind, CastKind, ConstFloat, ConstValue, Constant, LocalId,
    LocalKind, Operand, Place, ProjectionElem, Rvalue, StatementKind, SwitchTargets,
    TerminatorKind, UnOp,
};
use ae_ty::{DefId, FloatTy, IntTy, TyKind};

use super::PureMirBuilder;
use crate::frontend::expr_type::expr_type;
use crate::frontend::{Expr, Kind};

impl PureMirBuilder<'_> {
    pub(super) fn lower_expr(&mut self, expr: &Expr) -> Rvalue {
        if let Some(pos) = expr_source_pos(expr) {
            self.last_source_pos = Some(pos);
        }
        match expr {
            Expr::Number(n) => Rvalue::Use(Operand::Constant(Constant::new(
                TyKind::Int(IntTy::I64),
                ConstValue::Int(*n as i128),
            ))),
            Expr::FloatLit(x) => Rvalue::Use(Operand::Constant(Constant::new(
                TyKind::Float(FloatTy::F64),
                ConstValue::Float(ConstFloat::from_f64(*x)),
            ))),
            Expr::BoolLit(b) => Rvalue::Use(Operand::Constant(Constant::new(
                TyKind::Bool,
                ConstValue::Bool(*b),
            ))),
            Expr::CharLit(c) => Rvalue::Use(Operand::Constant(Constant::new(
                TyKind::Char,
                ConstValue::Char(*c),
            ))),
            Expr::Unit => Rvalue::Use(Operand::Constant(Constant::new(
                TyKind::Unit,
                ConstValue::Unit,
            ))),
            Expr::StrLit(s, ..) => Rvalue::Use(Operand::Constant(Constant::new(
                TyKind::String,
                ConstValue::String(s.clone()),
            ))),
            Expr::Variable(id, ty, ..) => {
                let (local, _) = self.ensure_var(*id, *ty);
                self.keep_closure_loans_live(local);
                Rvalue::Use(Operand::Copy(Place::from_local(local)))
            }
            Expr::Field(base, fname, _fty) => {
                let place = self.lower_field_place(base, fname);
                Rvalue::Use(Operand::Copy(place))
            }
            Expr::Binary(lhs, op @ (Kind::And | Kind::Or), rhs, ..) => {
                let result = self.fresh_temp(TyKind::Bool);
                let lhs_op = self.lower_operand(lhs);
                let rhs_bb = self.new_block();
                let short_bb = self.new_block();
                let join_bb = self.new_block();

                let (true_bb, false_bb, short_val) = if matches!(op, Kind::And) {
                    (rhs_bb, short_bb, false)
                } else {
                    (short_bb, rhs_bb, true)
                };

                self.set_terminator(TerminatorKind::SwitchInt {
                    discr: lhs_op,
                    targets: SwitchTargets::if_bool(true_bb, false_bb),
                });

                self.cur_bb = short_bb;
                self.push_stmt(StatementKind::Assign(
                    Place::from_local(result),
                    Rvalue::Use(Operand::Constant(Constant::new(
                        TyKind::Bool,
                        ConstValue::Bool(short_val),
                    ))),
                ));
                self.set_terminator(TerminatorKind::Goto { target: join_bb });

                self.cur_bb = rhs_bb;
                let rhs_op = self.lower_operand(rhs);
                self.push_stmt(StatementKind::Assign(
                    Place::from_local(result),
                    Rvalue::Use(rhs_op),
                ));
                self.set_terminator(TerminatorKind::Goto { target: join_bb });

                self.cur_bb = join_bb;
                Rvalue::Use(Operand::Copy(Place::from_local(result)))
            }
            Expr::StrEq(a, b, negated) => {
                // A comparison only reads: a temporary operand (a
                // concatenation, a call result) is released after the
                // comparison, and a variable/field stays untouched.
                let (a_op, a_temp) = self.lower_readonly_operand(a);
                let (b_op, b_temp) = self.lower_readonly_operand(b);
                let name = if *negated { "str_ne" } else { "str_eq" };
                let dest = self.emit_intrinsic_call(name, vec![a_op, b_op], TyKind::Bool);
                for temp in [a_temp, b_temp].into_iter().flatten() {
                    self.push_stmt(StatementKind::Drop(Place::from_local(temp)));
                }
                Rvalue::Use(Operand::Copy(Place::from_local(dest)))
            }
            Expr::Binary(lhs, op, rhs, line, column, ty) => {
                if *ty == TyKind::String && matches!(op, Kind::Plus) {
                    // Concatenation is a moving position for owned operands.
                    let lhs_op = self.lower_operand_moving(lhs);
                    let rhs_op = self.lower_operand_moving(rhs);
                    self.pending_span = Some(self.span_at(*line, *column));
                    let res = self.emit_intrinsic_call(
                        "str_concat",
                        vec![lhs_op, rhs_op],
                        TyKind::String,
                    );
                    return Rvalue::Use(Operand::Copy(Place::from_local(res)));
                }
                let lhs_op = self.lower_operand(lhs);
                let rhs_op = self.lower_operand(rhs);
                let bin_op = map_bin_op(op);
                self.pending_span = Some(self.span_at(*line, *column));
                Rvalue::BinaryOp(bin_op, lhs_op, rhs_op)
            }
            Expr::Neg(inner, ..) => {
                let op = self.lower_operand(inner);
                Rvalue::UnaryOp(UnOp::Neg, op)
            }
            Expr::Not(inner) => {
                let op = self.lower_operand(inner);
                Rvalue::UnaryOp(UnOp::Not, op)
            }
            Expr::ScalarCast(inner, from, to, ..) => {
                let op = self.lower_operand(inner);
                Rvalue::Cast(classify_cast(*from, *to), op, *to)
            }
            Expr::DynCast(value, vtid, line, column) => {
                self.dyn_vtables_used.insert(*vtid);
                let op = self.lower_operand_moving(value);
                let marker = Operand::Constant(Constant::new(
                    TyKind::Int(IntTy::I64),
                    ConstValue::Int(*vtid as i128),
                ));
                let trait_id = self.ctx.dyn_vtables()[*vtid].trait_id;
                self.pending_span = Some(self.span_at(*line, *column));
                let dest = self.emit_intrinsic_call(
                    "dyn_cast",
                    vec![op, marker],
                    TyKind::DynTrait(trait_id),
                );
                Rvalue::Use(Operand::Copy(Place::from_local(dest)))
            }
            Expr::DynCall(receiver, tid, mid, args, ret, line, column) => {
                let mut ops = vec![
                    self.lower_operand(receiver),
                    Operand::Constant(Constant::new(
                        TyKind::Int(IntTy::I64),
                        ConstValue::Int(*tid as i128),
                    )),
                    Operand::Constant(Constant::new(
                        TyKind::Int(IntTy::I64),
                        ConstValue::Int(*mid as i128),
                    )),
                ];
                let (arg_ops, arg_drops) = self.lower_args(args);
                ops.extend(arg_ops);
                self.pending_span = Some(self.span_at(*line, *column));
                let dest = self.emit_intrinsic_call("dyn_call", ops, *ret);
                for temp in arg_drops {
                    self.push_stmt(StatementKind::Drop(Place::from_local(temp)));
                }
                Rvalue::Use(Operand::Copy(Place::from_local(dest)))
            }
            Expr::ToF64(inner, line, column) => {
                let from = expr_type(inner, self.ctx);
                let op = self.lower_operand(inner);
                // An i64 beyond 2^53 would round silently, so the conversion
                // goes through a guard that traps instead (the legacy
                // runtime's contract).
                if matches!(from, TyKind::Int(_)) {
                    self.pending_span = Some(self.span_at(*line, *column));
                    let dest = self.emit_intrinsic_call(
                        "to_f64_checked",
                        vec![op],
                        TyKind::Float(FloatTy::F64),
                    );
                    return Rvalue::Use(Operand::Copy(Place::from_local(dest)));
                }
                Rvalue::Cast(
                    classify_cast(from, TyKind::Float(FloatTy::F64)),
                    op,
                    TyKind::Float(FloatTy::F64),
                )
            }
            Expr::ToI64(inner, ty, line, column) => {
                let op = self.lower_operand(inner);
                if *ty == TyKind::Int(IntTy::I64) {
                    return Rvalue::Cast(
                        classify_cast(expr_type(inner, self.ctx), TyKind::Int(IntTy::I64)),
                        op,
                        TyKind::Int(IntTy::I64),
                    );
                }
                self.pending_span = Some(self.span_at(*line, *column));
                let dest = self.emit_intrinsic_call("to_i64", vec![op], *ty);
                Rvalue::Use(Operand::Copy(Place::from_local(dest)))
            }
            Expr::StructLit(sid, values) => {
                let ops = values
                    .iter()
                    .map(|v| self.lower_operand_moving(v))
                    .collect();
                if let Some((line, column)) = values.iter().find_map(expr_source_pos) {
                    self.pending_span = Some(self.span_at(line, column));
                    self.last_source_pos = Some((line, column));
                }
                Rvalue::Aggregate(AggregateKind::Struct(*sid), ops)
            }
            Expr::EnumLit(_name, eid, vidx, values) => {
                let ops = values
                    .iter()
                    .map(|v| self.lower_operand_moving(v))
                    .collect();
                Rvalue::Aggregate(AggregateKind::Enum(*eid, *vidx), ops)
            }
            Expr::Len(inner, line, column) => {
                self.pending_span = Some(self.span_at(*line, *column));
                self.last_source_pos = Some((*line, *column));
                let (operand, owned_temp) = self.lower_readonly_operand(inner);
                let place = match operand {
                    Operand::Copy(place) | Operand::Move(place) => place,
                    Operand::Constant(value) => {
                        let temp = self.assign_to_temp(
                            expr_type(inner, self.ctx),
                            Rvalue::Use(Operand::Constant(value)),
                        );
                        Place::from_local(temp)
                    }
                };
                let Some(temp) = owned_temp else {
                    return Rvalue::Len(place);
                };
                // The temporary the lowering materialized is released after
                // the length is read; the length itself is a plain scalar.
                let length = self.assign_to_temp(TyKind::Int(IntTy::I64), Rvalue::Len(place));
                self.push_stmt(StatementKind::Drop(Place::from_local(temp)));
                Rvalue::Use(Operand::Copy(Place::from_local(length)))
            }
            Expr::BorrowAs(inner, mutable, line, column) => {
                // An element read that already produced a view or reference
                // is the borrow; taking its address again would pass a
                // pointer to the temporary instead of the borrowed place.
                if matches!(
                    expr_type(inner, self.ctx),
                    TyKind::VectorRef(_)
                        | TyKind::StructRef(_)
                        | TyKind::StructMut(_)
                        | TyKind::MapRef(_)
                        | TyKind::StrView
                        | TyKind::Slice(_)
                        | TyKind::SliceMut(_)
                ) {
                    return Rvalue::Use(self.lower_operand(inner));
                }
                let place = if *mutable {
                    self.lower_mutable_place(inner)
                } else {
                    self.lower_place(inner)
                };
                // A borrowed element keeps an indexed place, and the C
                // runtime checks that index when the borrow is formed. The
                // borrow's position rides the statement so an out-of-bounds
                // element reports its source line:column instead of ae:0:0.
                self.pending_span = Some(self.span_at(*line, *column));
                // `&v as *const T` names an address, not a borrow (the
                // expression's type is the raw pointer); a real `&T` keeps
                // its loan (ADR-0237).
                if matches!(expr_type(expr, self.ctx), TyKind::Ptr(_) | TyKind::PtrMut(_)) {
                    Rvalue::AddressOf(place)
                } else {
                    let borrow_kind = if *mutable {
                        BorrowKind::Mut
                    } else {
                        BorrowKind::Shared
                    };
                    Rvalue::Ref { borrow_kind, place }
                }
            }
            Expr::DerefPtr(inner, ..) => {
                let place = self.lower_place(inner).project(ProjectionElem::Deref);
                Rvalue::Use(Operand::Copy(place))
            }
            Expr::Index(id, len, index, line, column, elem_ty) => {
                let arr_id = self.ctx.find_array_elem(*elem_ty).unwrap_or(0);
                let arr_ty = TyKind::ArrayOf(arr_id, *len);
                let (local, _) = self.ensure_var(*id, arr_ty);
                let idx_local = self.lower_array_index(index, *len, *line, *column);
                let place = Place::from_local(local).project(ProjectionElem::Index(idx_local));
                Rvalue::Use(Operand::Copy(place))
            }
            Expr::FnRef(id, sig) => {
                self.record_fn_sig(*sig);
                Rvalue::Use(Operand::Constant(Constant::new(
                    TyKind::Fn(*sig),
                    ConstValue::FnDef(DefId(*id as u32)),
                )))
            }
            Expr::ClosureLit(cid) => {
                let fn_id = self.ctx.closure_fn_id(*cid);
                if let Some((line, column)) = self.ctx.closure_fn_lit_pos(fn_id) {
                    self.pending_span = Some(self.span_at(line, column));
                    self.last_source_pos = Some((line, column));
                }
                self.pending_closure_loan_temps.clear();
                for (outer, hidden) in self.ctx.closure_borrow_captures(*cid) {
                    if let Some(op) = self.spawn_borrow_operand(outer, hidden)
                        && let Operand::Copy(place) = op
                    {
                        self.pending_closure_loan_temps.push(place.local);
                    }
                }
                Rvalue::Use(Operand::Constant(Constant::new(
                    TyKind::Closure(*cid),
                    ConstValue::FnDef(DefId(fn_id as u32)),
                )))
            }
            Expr::Call(fn_id, args, ret, line, column) => {
                self.pending_span = Some(self.span_at(*line, *column));
                self.last_source_pos = Some((*line, *column));
                // A `#[no_mangle]` exposure is registered as an extern (its C
                // name rides the extern registry) but it has a body in this
                // unit: the call is a local call, and the emitter links the
                // definition under the exposure's own name (M2.12 U7).
                if self.ctx.exposure_name(*fn_id).is_none()
                    && let Some(name) = self.ctx.extern_name(*fn_id)
                {
                    self.externs.insert(DefId(*fn_id as u32), name);
                }
                if let Some((line, column)) = self.ctx.closure_fn_lit_pos(*fn_id) {
                    self.pending_span = Some(self.span_at(line, column));
                }
                self.pending_callee = Some(*fn_id);
                if self.ctx.is_closure_fn(*fn_id) {
                    self.keep_all_closure_loans_live();
                }
                let (arg_ops, arg_drops) = self.lower_args(args);
                self.pending_callee = None;
                if let Some(crate::frontend::Argument::Value(Expr::Variable(_, _, arg_line, arg_col))) =
                    args.first()
                    && *arg_line > 0
                {
                    self.pending_span = Some(self.span_at(*arg_line, *arg_col));
                } else {
                    self.pending_span = Some(self.span_at(*line, *column));
                }
                let dest = self.fresh_temp(*ret);
                let next_bb = self.new_block();
                self.set_terminator(TerminatorKind::Call {
                    func: Operand::Constant(Constant::new(
                        TyKind::Fn(*fn_id),
                        ConstValue::FnDef(DefId(*fn_id as u32)),
                    )),
                    args: arg_ops,
                    destination: Place::from_local(dest),
                    target: Some(next_bb),
                });
                self.cur_bb = next_bb;
                for temp in arg_drops {
                    self.push_stmt(StatementKind::Drop(Place::from_local(temp)));
                }
                Rvalue::Use(Operand::Copy(Place::from_local(dest)))
            }
            // A call through a function-typed binding: the slot holds the
            // pointer, so the terminator takes the local as its callee.
            Expr::FnCall(slot, args, ret, sig) => {
                let (local, _) = self.ensure_var(*slot, TyKind::Fn(0));
                self.keep_closure_loans_live(local);
                self.pending_sig = Some(*sig);
                let (arg_ops, arg_drops) = self.lower_args(args);
                self.pending_sig = None;
                let dest = self.fresh_temp(*ret);
                let next_bb = self.new_block();
                self.set_terminator(TerminatorKind::Call {
                    func: Operand::Copy(Place::from_local(local)),
                    args: arg_ops,
                    destination: Place::from_local(dest),
                    target: Some(next_bb),
                });
                self.cur_bb = next_bb;
                for temp in arg_drops {
                    self.push_stmt(StatementKind::Drop(Place::from_local(temp)));
                }
                Rvalue::Use(Operand::Copy(Place::from_local(dest)))
            }
            Expr::FnExprCall(callee, args, ret, sig) => {
                let callee_op = self.lower_operand(callee);
                self.pending_sig = Some(*sig);
                let (arg_ops, arg_drops) = self.lower_args(args);
                self.pending_sig = None;
                let dest = self.fresh_temp(*ret);
                let next_bb = self.new_block();
                self.set_terminator(TerminatorKind::Call {
                    func: callee_op,
                    args: arg_ops,
                    destination: Place::from_local(dest),
                    target: Some(next_bb),
                });
                self.cur_bb = next_bb;
                for temp in arg_drops {
                    self.push_stmt(StatementKind::Drop(Place::from_local(temp)));
                }
                Rvalue::Use(Operand::Copy(Place::from_local(dest)))
            }
            other => {
                let ret_ty = expr_type(other, self.ctx);
                let (name, ops) = self.lower_expr_intrinsic_args(other);
                let dest = self.emit_intrinsic_call(name, ops, ret_ty);
                Rvalue::Use(Operand::Copy(Place::from_local(dest)))
            }
        }
    }

    pub(super) fn lower_operand(&mut self, expr: &Expr) -> Operand {
        match expr {
            Expr::Number(n) => Operand::Constant(Constant::new(
                TyKind::Int(IntTy::I64),
                ConstValue::Int(*n as i128),
            )),
            Expr::FloatLit(x) => Operand::Constant(Constant::new(
                TyKind::Float(FloatTy::F64),
                ConstValue::Float(ConstFloat::from_f64(*x)),
            )),
            Expr::BoolLit(b) => Operand::Constant(Constant::new(
                TyKind::Bool,
                ConstValue::Bool(*b),
            )),
            Expr::CharLit(c) => Operand::Constant(Constant::new(
                TyKind::Char,
                ConstValue::Char(*c),
            )),
            Expr::Unit => Operand::Constant(Constant::new(TyKind::Unit, ConstValue::Unit)),
            Expr::StrLit(s, ..) => Operand::Constant(Constant::new(
                TyKind::String,
                ConstValue::String(s.clone()),
            )),
            Expr::Variable(id, ty, line, column) => {
                let (local, _) = self.ensure_var(*id, *ty);
                if *line > 0 {
                    self.pending_span = Some(self.span_at(*line, *column));
                    self.last_source_pos = Some((*line, *column));
                }
                Operand::Copy(Place::from_local(local))
            }
            // A field or dereference read borrows the place itself. Reading
            // through a materialized shallow copy would hand one buffer to a
            // release helper twice (once for the copy, once for the owner).
            Expr::Field(..) | Expr::DerefPtr(..) => Operand::Copy(self.lower_place(expr)),
            other => {
                let ty = expr_type(other, self.ctx);
                match self.lower_expr(other) {
                    // The lowerer already parked a call or intrinsic result
                    // in a temporary; using it directly avoids a second
                    // shallow copy of an owned buffer.
                    Rvalue::Use(operand) => operand,
                    rvalue => {
                        let temp = self.assign_to_temp(ty, rvalue);
                        Operand::Copy(Place::from_local(temp))
                    }
                }
            }
        }
    }

    /// Lower an expression in a moving position. A bare owned variable is
    /// consumed (the emitter leaves its slot empty, so a conservative release
    /// of that slot frees nothing); a field or element read is a borrow and
    /// stays a copy; a private temporary is transferred rather than copied.
    pub(super) fn lower_operand_moving(&mut self, expr: &Expr) -> Operand {
        match expr {
            Expr::Variable(id, ty, line, column) => {
                let (local, _) = self.ensure_var(*id, *ty);
                self.keep_closure_loans_live(local);
                if *line > 0 {
                    self.pending_span = Some(self.span_at(*line, *column));
                    self.last_source_pos = Some((*line, *column));
                }
                let place = Place::from_local(local);
                if ty.owned() && !self.is_copy_ty(*ty) {
                    Operand::Move(place)
                } else {
                    Operand::Copy(place)
                }
            }
            Expr::Field(..)
            | Expr::Index(..)
            | Expr::VecIndex(..)
            | Expr::StrVecIndex(..)
            | Expr::DerefPtr(..) => self.lower_operand(expr),
            other => {
                let ty = expr_type(other, self.ctx);
                match self.lower_expr(other) {
                    // A call or intrinsic result lives in its own temporary.
                    // A moving consumer takes that temporary's ownership
                    // instead of cloning a second copy of the buffer.
                    Rvalue::Use(Operand::Copy(place))
                        if ty.owned() && !self.is_copy_ty(ty) =>
                    {
                        Operand::Move(place)
                    }
                    Rvalue::Use(operand) => operand,
                    rvalue => {
                        let temp = self.assign_to_temp(ty, rvalue);
                        let place = Place::from_local(temp);
                        if ty.owned() && !self.is_copy_ty(ty) {
                            Operand::Move(place)
                        } else {
                            Operand::Copy(place)
                        }
                    }
                }
            }
        }
    }

    /// The root of a `let`/assignment/return: a bare owned binding moves,
    /// every composite expression lowers normally (its own sub-expressions
    /// carry the moving positions).
    pub(super) fn lower_moving_expr(&mut self, expr: &Expr) -> Rvalue {
        match expr {
            Expr::Variable(..) | Expr::Field(..) | Expr::Index(..) | Expr::DerefPtr(..) => {
                Rvalue::Use(self.lower_operand_moving(expr))
            }
            other => self.lower_expr(other),
        }
    }

    /// Lower an operand that a read-only consumer (print, string comparison)
    /// merely reads: a variable or place is borrowed, and an owned temporary
    /// is reported so the consumer can release it after the read.
    pub(super) fn lower_readonly_operand(&mut self, expr: &Expr) -> (Operand, Option<LocalId>) {
        let ty = expr_type(expr, self.ctx);
        let place_read = matches!(
            expr,
            Expr::Variable(..)
                | Expr::Field(..)
                | Expr::Index(..)
                | Expr::VecIndex(..)
                | Expr::StrVecIndex(..)
                | Expr::DerefPtr(..)
        );
        if place_read || !ty.owned() || self.is_copy_ty(ty) {
            return (self.lower_operand(expr), None);
        }
        let rvalue = self.lower_expr(expr);
        // A call or intrinsic result already sits in its own temporary, which
        // is the owner the consumer must release; a second shallow copy would
        // just duplicate the header.
        if let Rvalue::Use(operand @ Operand::Copy(place)) = &rvalue
            && place.projection.is_empty()
            && self
                .locals
                .get(place.local.index())
                .is_some_and(|decl| decl.kind == LocalKind::Temp)
        {
            return (operand.clone(), Some(place.local));
        }
        let temp = self.assign_to_temp(ty, rvalue);
        (Operand::Copy(Place::from_local(temp)), Some(temp))
    }

    /// The type and value of a match/propagation payload binding. Owned
    /// payloads bind as views (a string view, a vector reference, a struct
    /// reference); the enum keeps ownership. Scalars and enums copy.
    pub(super) fn binding_rvalue(
        &mut self,
        src_place: Place,
        payload_ty: TyKind,
    ) -> (TyKind, Rvalue) {
        match payload_ty {
            TyKind::String => {
                let view = self.emit_intrinsic_call(
                    "string_view",
                    vec![Operand::Copy(src_place)],
                    TyKind::StrView,
                );
                (
                    TyKind::StrView,
                    Rvalue::Use(Operand::Copy(Place::from_local(view))),
                )
            }
            TyKind::Vector(id) => (
                TyKind::VectorRef(id),
                Rvalue::Ref {
                    borrow_kind: BorrowKind::Shared,
                    place: src_place,
                },
            ),
            TyKind::Struct(sid) => (
                TyKind::StructRef(sid),
                Rvalue::Ref {
                    borrow_kind: BorrowKind::Shared,
                    place: src_place,
                },
            ),
            other => (other, Rvalue::Use(Operand::Copy(src_place))),
        }
    }
}

fn map_bin_op(op: &Kind) -> BinOp {
    match op {
        Kind::Plus => BinOp::Add,
        Kind::Minus => BinOp::Sub,
        Kind::Star => BinOp::Mul,
        Kind::Slash => BinOp::Div,
        Kind::Percent => BinOp::Rem,
        Kind::Caret => BinOp::BitXor,
        Kind::Amp => BinOp::BitAnd,
        Kind::Pipe => BinOp::BitOr,
        Kind::Shl => BinOp::Shl,
        Kind::Shr => BinOp::Shr,
        Kind::EqEq => BinOp::Eq,
        Kind::Less => BinOp::Lt,
        Kind::LessEq => BinOp::Le,
        Kind::NotEq => BinOp::Ne,
        Kind::GreaterEq => BinOp::Ge,
        Kind::Greater => BinOp::Gt,
        _ => BinOp::Add,
    }
}

pub(super) fn classify_cast(from: TyKind, to: TyKind) -> CastKind {
    match (from, to) {
        (TyKind::Int(_), TyKind::Int(_)) => CastKind::IntToInt,
        (TyKind::Int(_), TyKind::Float(_)) => CastKind::IntToFloat,
        (TyKind::Float(_), TyKind::Int(_)) => CastKind::FloatToInt,
        (TyKind::Float(_), TyKind::Float(_)) => CastKind::FloatToFloat,
        (TyKind::Ptr(_) | TyKind::PtrMut(_), TyKind::Ptr(_) | TyKind::PtrMut(_)) => {
            CastKind::PtrToPtr
        }
        _ => CastKind::Misc,
    }
}

pub(super) fn expr_source_pos(expr: &Expr) -> Option<(usize, usize)> {
    match expr {
        Expr::Variable(_, _, line, column)
        | Expr::StrLit(_, line, column)
        | Expr::ToF64(_, line, column)
        | Expr::ToI64(_, _, line, column)
        | Expr::SliceView(_, _, _, _, line, column)
        | Expr::Tokens(_, _, _, line, column)
        | Expr::Spawn(_, _, _, line, column)
        | Expr::Wait(_, _, line, column)
        | Expr::Neg(_, line, column)
        | Expr::Binary(_, _, _, line, column, _)
        | Expr::VecIndex(_, _, line, column, _, _)
        | Expr::Index(_, _, _, line, column, _)
        | Expr::Call(_, _, _, line, column) => Some((*line, *column)),
        Expr::Len(inner, line, column) => {
            expr_source_pos(inner).or(Some((*line, *column)))
        }
        Expr::Field(base, _, _) | Expr::Not(base) | Expr::DerefPtr(base, ..) => {
            expr_source_pos(base)
        }
        _ => None,
    }
}
