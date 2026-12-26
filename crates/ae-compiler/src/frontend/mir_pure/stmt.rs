//! Statement, terminator, and branch lowering for pure MIR.

use ae_mir::{
    AggregateKind, AssertMessage, BasicBlockId, ConstValue, Constant, LocalId, Operand, Place,
    ProjectionElem, Rvalue, StatementKind, SwitchTargets, TerminatorKind,
};
use ae_ty::{IntTy, TyKind};

use super::PureMirBuilder;
use super::types::vector_ty;
use crate::frontend::flow::CfgTerminator;
use crate::frontend::expr_type::expr_type;
use crate::frontend::{Expr, Kind, Printed, Statement, Type};

impl PureMirBuilder<'_> {
    /// Whether an rvalue still reads a place rooted at `local` (an operand
    /// copy or a length probe). Such an rvalue must be materialized before the
    /// local is released, or the read would land after the drop.
    fn rvalue_reads_local(&self, rvalue: &Rvalue, local: LocalId) -> bool {
        fn operand_reads(op: &Operand, local: LocalId) -> bool {
            match op {
                Operand::Copy(place) | Operand::Move(place) => place.local == local,
                Operand::Constant(_) => false,
            }
        }
        match rvalue {
            Rvalue::Use(op) => operand_reads(op, local),
            Rvalue::BinaryOp(_, lhs, rhs) => {
                operand_reads(lhs, local) || operand_reads(rhs, local)
            }
            Rvalue::UnaryOp(_, op) => operand_reads(op, local),
            Rvalue::Aggregate(_, ops) => ops.iter().any(|op| operand_reads(op, local)),
            Rvalue::Ref { place, .. } | Rvalue::AddressOf(place) => place.local == local,
            Rvalue::Len(place) => place.local == local,
            Rvalue::Discriminant(place) => place.local == local,
            Rvalue::Cast(_, op, _) => operand_reads(op, local),
        }
    }

    fn drop_discarded(&mut self, local: ae_mir::LocalId, ty: TyKind) {
        if ty.owned() && !self.is_copy_ty(ty) {
            self.push_stmt(StatementKind::Drop(Place::from_local(local)));
        }
    }

    pub(super) fn lower_statement(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Declare(id, expr) => {
                let ty = expr_type(expr, self.ctx);
                let (local, _) = self.ensure_var(*id, ty);
                let rvalue = self.lower_moving_expr(expr);
                self.stamp_expr_span(expr);
                self.assign_checked(Place::from_local(local), ty, rvalue, ty);
            }
            // ADR-0250: the field place moves into the destination. The
            // backend's `Operand::Move` emits the take helper, zeroing the
            // source field; the source struct's release handles the remaining
            // fields and finds this one empty.
            Statement::DeclareFromField { dest: id, value: expr, .. } => {
                let ty = expr_type(expr, self.ctx);
                let (local, _) = self.ensure_var(*id, ty);
                let place = self.lower_place(expr);
                self.stamp_expr_span(expr);
                self.assign_checked(
                    Place::from_local(local),
                    ty,
                    Rvalue::Use(Operand::Move(place)),
                    ty,
                );
            }
            // ADR-0250 vector rung: the element move is an intrinsic call
            // whose destination is the new binding. The backend emits a
            // take helper that copies the element and zeroes only that slot;
            // the vector stays initialized (its release skips the zeroed
            // element), so the move is not a move of the whole vector.
            Statement::DeclareFromElement { dest: id, element_move, .. } => {
                let (local, _) = self.ensure_var(*id, element_move.elem_ty);
                let (vec_local, _) = self.ensure_var(element_move.source, element_move.source_ty);
                let index = self.lower_operand(&element_move.index);
                self.pending_span = Some(self.span_at(element_move.line, element_move.column));
                let func = self.intrinsic_fn("vec_take_elem");
                let next_bb = self.new_block();
                self.set_terminator(TerminatorKind::Call {
                    func,
                    args: vec![Operand::Copy(Place::from_local(vec_local)), index],
                    destination: Place::from_local(local),
                    target: Some(next_bb),
                });
                self.cur_bb = next_bb;
            }
            Statement::Assign(id, expr, release_old, line, column) => {
                let rhs_ty = expr_type(expr, self.ctx);
                let (local, var_ty) = self.ensure_var(*id, rhs_ty);
                // The right-hand side is lowered first: a compound assignment
                // reads the target (`s += suffix` is `s = s + suffix`), so the
                // old value must stay live until the new one exists. Releasing
                // first would drop the buffer the right-hand side still reads.
                let mut rvalue = self.lower_moving_expr(expr);
                if *release_old && var_ty.owned() {
                    // An rvalue that still reads the target (`q = Point{ x:
                    // q.x + 10, y: q.y }`) keeps those reads inside the
                    // assignment statement, which lands after the release.
                    // Materializing the whole rvalue into a temporary moves
                    // them ahead of the drop, so the borrow check sees every
                    // read while the old value is alive.
                    if self.rvalue_reads_local(&rvalue, local) {
                        let temp = self.assign_to_temp(rhs_ty, rvalue);
                        // An owned temporary must move into the target: a
                        // copy would leave the temporary owning the buffer
                        // too, and its own scope drop would free it twice.
                        let operand = if rhs_ty.owned() && !self.is_copy_ty(rhs_ty) {
                            Operand::Move(Place::from_local(temp))
                        } else {
                            Operand::Copy(Place::from_local(temp))
                        };
                        rvalue = Rvalue::Use(operand);
                    }
                    self.pending_span = Some(self.span_at(*line, *column));
                    self.push_stmt(StatementKind::Drop(Place::from_local(local)));
                }
                self.pending_span = Some(self.span_at(*line, *column));
                self.assign_checked(Place::from_local(local), var_ty, rvalue, rhs_ty);
            }
            // ADR-0250 assignment rung: copy the moved leaf into a temporary
            // first (the take helper zeroes only that source field), release
            // the old destination, then install the temporary's ownership.
            Statement::AssignFromField { dest, value: expr, .. } => {
                let ty = expr_type(expr, self.ctx);
                let (local, _) = self.ensure_var(*dest, ty);
                let source_place = self.lower_place(expr);
                let temp = self.assign_to_temp(ty, Rvalue::Use(Operand::Move(source_place)));
                self.push_stmt(StatementKind::Drop(Place::from_local(local)));
                self.push_stmt(StatementKind::Assign(
                    Place::from_local(local),
                    Rvalue::Use(Operand::Move(Place::from_local(temp))),
                ));
            }
            Statement::Array(id, values, elem_ty) => {
                let arr_id = self.ctx.find_array_elem(*elem_ty).unwrap_or(0);
                let arr_ty = TyKind::ArrayOf(arr_id, values.len());
                let (local, _) = self.ensure_var(*id, arr_ty);
                let ops = values
                    .iter()
                    .map(|v| self.lower_operand_moving(v))
                    .collect();
                self.push_stmt(StatementKind::Assign(
                    Place::from_local(local),
                    Rvalue::Aggregate(AggregateKind::Array(*elem_ty, arr_id), ops),
                ));
            }
            Statement::Store(id, len, index, value, line, column, elem_ty) => {
                let arr_id = self.ctx.find_array_elem(*elem_ty).unwrap_or(0);
                let arr_ty = TyKind::ArrayOf(arr_id, *len);
                let (local, _) = self.ensure_var(*id, arr_ty);
                let idx_local = self.lower_array_index(index, *len, *line, *column);
                let val_op = self.lower_operand_moving(value);
                let place = Place::from_local(local).project(ProjectionElem::Index(idx_local));
                self.push_stmt(StatementKind::Assign(place, Rvalue::Use(val_op)));
            }
            Statement::FieldStore(id, path, fty, value, base_ty, field_move) => {
                let (local, _) = self.ensure_var(*id, *base_ty);
                let place = self.build_field_path_place(local, *base_ty, path);
                let val_op = if field_move.is_some() {
                    Operand::Move(self.lower_place(value))
                } else {
                    self.lower_operand_moving(value)
                };
                // Overwriting an owned field releases the old value first
                // (the legacy field-store contract). The right side has
                // already been materialized, so the release cannot read it;
                // a literal self-assignment is the one alias that would
                // dangle, and it skips the release instead.
                let self_assign = matches!(
                    &val_op,
                    Operand::Copy(p) if p.local == place.local && p.projection == place.projection
                );
                if fty.owned() && !self_assign {
                    self.push_stmt(StatementKind::Drop(place.clone()));
                }
                self.push_stmt(StatementKind::Assign(place, Rvalue::Use(val_op)));
            }
            Statement::BindPayload(bid, subject, path, pty) => {
                let (subj_local, _) = self.ensure_var(*subject, *pty);
                let mut src_place = Place::from_local(subj_local);
                for &(variant, field_idx) in path {
                    src_place.projection.push(ProjectionElem::Downcast(variant));
                    src_place.projection.push(ProjectionElem::Field(field_idx));
                }
                // A match binding of an owned payload is a borrow in the
                // language: the enum keeps ownership and the binding sees a
                // view (string view, vector ref, struct ref); scalar and
                // enum payloads copy.
                let (binding_ty, rvalue) = self.binding_rvalue(src_place, *pty);
                let (dest_local, _) = self.ensure_var(*bid, binding_ty);
                self.push_stmt(StatementKind::Assign(
                    Place::from_local(dest_local),
                    rvalue,
                ));
            }
            Statement::TakePropagationPayload(subject, ty, variant, _fields, binding) => {
                let (subj_local, _) = self.ensure_var(*subject, *ty);
                if let Some((bid, pty)) = binding {
                    // A propagation extracts the success payload from a
                    // temporary result. Moving the payload into the binding
                    // hands the buffer (or vector/struct fields) to a binding
                    // the enclosing scope releases; the subject enum keeps a
                    // zeroed payload, so its own release stays a no-op.
                    let (dest_local, _) = self.ensure_var(*bid, *pty);
                    let src_place = Place::from_local(subj_local)
                        .project(ProjectionElem::Downcast(*variant))
                        .project(ProjectionElem::Field(0));
                    let operand = if pty.owned() && !self.is_copy_ty(*pty) {
                        Operand::Move(src_place)
                    } else {
                        Operand::Copy(src_place)
                    };
                    self.push_stmt(StatementKind::Assign(
                        Place::from_local(dest_local),
                        Rvalue::Use(operand),
                    ));
                }
            }
            Statement::Frees(list) => {
                for &(var_id, ty) in list {
                    let (local, local_ty) = self.ensure_var(var_id, ty);
                    if local_ty.owned() {
                        self.push_stmt(StatementKind::Drop(Place::from_local(local)));
                    }
                }
            }
            Statement::Assert(cond, line, column) => {
                let cond_op = self.lower_operand(cond);
                let next_bb = self.new_block();
                // The trap site carries the assert's own position (ADR-0240),
                // so a failing `assert` reports `ae:<line>:<col>`.
                self.pending_span = Some(self.span_at(*line, *column));
                self.set_terminator(TerminatorKind::Assert {
                    cond: cond_op,
                    expected: true,
                    msg: AssertMessage::Custom("assertion failed".to_owned()),
                    target: next_bb,
                });
                self.cur_bb = next_bb;
            }
            Statement::Print(printed) => {
                let (arg, owned_temp) = match printed {
                    // A variable or place read prints a borrowed value; any
                    // other owned expression materialized a temporary that
                    // this statement alone owns, so it is released right
                    // after the print.
                    Printed::Expr(e) => self.lower_readonly_operand(e),
                    Printed::Text(s) => (
                        Operand::Constant(Constant::new(
                            TyKind::String,
                            ConstValue::String(s.clone()),
                        )),
                        None,
                    ),
                };
                if let Printed::Expr(e) = printed {
                    self.stamp_expr_span(e);
                }
                self.emit_intrinsic_call("print", vec![arg], TyKind::Unit);
                if let Some(local) = owned_temp {
                    self.push_stmt(StatementKind::Drop(Place::from_local(local)));
                }
            }
            Statement::StrVecPush(id, value, ..) => {
                let vec_ty = vector_ty(self.ctx, Type::String, false);
                let (local, _) = self.ensure_var(*id, vec_ty);
                let val_op = self.lower_operand_moving(value);
                self.emit_intrinsic_call(
                    "vec_push",
                    vec![Operand::Copy(Place::from_local(local)), val_op],
                    TyKind::Unit,
                );
            }
            Statement::GVecPush(id, value, elem_ty, ..) => {
                let vec_ty = vector_ty(self.ctx, *elem_ty, false);
                let (local, _) = self.ensure_var(*id, vec_ty);
                let val_op = self.lower_operand_moving(value);
                self.emit_intrinsic_call(
                    "vec_push",
                    vec![Operand::Copy(Place::from_local(local)), val_op],
                    TyKind::Unit,
                );
            }
            Statement::StrVecPop(id, line, column) => {
                let vec_ty = vector_ty(self.ctx, Type::String, false);
                let (local, _) = self.ensure_var(*id, vec_ty);
                // A pop of an empty vector reports the call site.
                self.pending_span = Some(self.span_at(*line, *column));
                let discarded = self.emit_intrinsic_call(
                    "vec_pop",
                    vec![Operand::Copy(Place::from_local(local))],
                    TyKind::String,
                );
                self.drop_discarded(discarded, TyKind::String);
            }
            Statement::GVecPop(id, elem_ty, line, column) => {
                let vec_ty = vector_ty(self.ctx, *elem_ty, false);
                let (local, _) = self.ensure_var(*id, vec_ty);
                // A pop of an empty vector reports the call site.
                self.pending_span = Some(self.span_at(*line, *column));
                let discarded = self.emit_intrinsic_call(
                    "vec_pop",
                    vec![Operand::Copy(Place::from_local(local))],
                    *elem_ty,
                );
                self.drop_discarded(discarded, *elem_ty);
            }
            Statement::StrVecStore(id, index, value, line, column, ..) => {
                let vec_ty = vector_ty(self.ctx, Type::String, false);
                let (local, _) = self.ensure_var(*id, vec_ty);
                // The slot is resolved (bounds-checked) before the value
                // evaluates, so `v[5] = 1 / 0` reports the index, not the
                // division (the legacy store's order).
                let idx_op = self.lower_operand(index);
                self.pending_span = Some(self.span_at(*line, *column));
                let checked = self.emit_intrinsic_call(
                    "vec_check",
                    vec![Operand::Copy(Place::from_local(local)), idx_op],
                    TyKind::Int(IntTy::I64),
                );
                let mut val_op = self.lower_operand_moving(value);
                if expr_type(value, self.ctx) == TyKind::StrView {
                    val_op = self.own_str_view(val_op);
                }
                let discarded = self.emit_intrinsic_call(
                    "vec_store",
                    vec![
                        Operand::Copy(Place::from_local(local)),
                        Operand::Copy(Place::from_local(checked)),
                        val_op,
                    ],
                    TyKind::String,
                );
                self.drop_discarded(discarded, TyKind::String);
            }
            Statement::GVecStore(id, index, value, elem_ty, line, column) => {
                let vec_ty = vector_ty(self.ctx, *elem_ty, false);
                let (local, _) = self.ensure_var(*id, vec_ty);
                let idx_op = self.lower_operand(index);
                self.pending_span = Some(self.span_at(*line, *column));
                let checked = self.emit_intrinsic_call(
                    "vec_check",
                    vec![Operand::Copy(Place::from_local(local)), idx_op],
                    TyKind::Int(IntTy::I64),
                );
                let val_op = self.lower_operand_moving(value);
                let discarded = self.emit_intrinsic_call(
                    "vec_store",
                    vec![
                        Operand::Copy(Place::from_local(local)),
                        Operand::Copy(Place::from_local(checked)),
                        val_op,
                    ],
                    *elem_ty,
                );
                self.drop_discarded(discarded, *elem_ty);
            }
            Statement::SliceStore(id, index, value, elem_ty, line, column) => {
                let slice_ty = TyKind::SliceMut(self.ctx.find_slice_elem(*elem_ty).unwrap_or(0));
                let (local, _) = self.ensure_var(*id, slice_ty);
                let idx_op = self.lower_operand(index);
                let val_op = self.lower_operand_moving(value);
                self.pending_span = Some(self.span_at(*line, *column));
                self.emit_intrinsic_call(
                    "slice_store",
                    vec![Operand::Copy(Place::from_local(local)), idx_op, val_op],
                    TyKind::Unit,
                );
            }
            Statement::Sort(id, elem_ty, ..) => {
                let vec_ty = vector_ty(self.ctx, *elem_ty, false);
                let (local, _) = self.ensure_var(*id, vec_ty);
                self.emit_intrinsic_call(
                    "sort",
                    vec![Operand::Copy(Place::from_local(local))],
                    TyKind::Unit,
                );
            }
            Statement::Reverse(id, elem_ty, ..) => {
                let vec_ty = vector_ty(self.ctx, *elem_ty, false);
                let (local, _) = self.ensure_var(*id, vec_ty);
                self.emit_intrinsic_call(
                    "reverse",
                    vec![Operand::Copy(Place::from_local(local))],
                    TyKind::Unit,
                );
            }
            // `swap(v, i, j)`: two element indices; the runtime bounds-checks
            // both and exchanges the element bytes in place.
            Statement::VecSwap(id, elem_ty, first, second, line, column) => {
                let vec_ty = vector_ty(self.ctx, *elem_ty, false);
                let (local, _) = self.ensure_var(*id, vec_ty);
                let first_op = self.lower_operand(first);
                let second_op = self.lower_operand(second);
                // Both index checks report the swap call itself.
                self.pending_span = Some(self.span_at(*line, *column));
                self.emit_intrinsic_call(
                    if *elem_ty == Type::String {
                        "swap_strings"
                    } else {
                        "swap"
                    },
                    vec![Operand::Copy(Place::from_local(local)), first_op, second_op],
                    TyKind::Unit,
                );
            }
            // `insert(v, i, x)` / `remove_at(v, i)`: the pure runtime serves
            // every element kind from one implementation per operation.
            Statement::VecInsert(id, index, value, elem_ty, line, column) => {
                let vec_ty = vector_ty(self.ctx, *elem_ty, false);
                let (local, _) = self.ensure_var(*id, vec_ty);
                let idx_op = self.lower_operand(index);
                let val_op = self.lower_operand_moving(value);
                // An out-of-range insert reports the call site.
                self.pending_span = Some(self.span_at(*line, *column));
                self.emit_intrinsic_call(
                    "vec_insert",
                    vec![Operand::Copy(Place::from_local(local)), idx_op, val_op],
                    TyKind::Unit,
                );
            }
            Statement::VecRemoveAt(id, index, elem_ty, line, column) => {
                let vec_ty = vector_ty(self.ctx, *elem_ty, false);
                let (local, _) = self.ensure_var(*id, vec_ty);
                let idx_op = self.lower_operand(index);
                // An out-of-range removal reports the call site.
                self.pending_span = Some(self.span_at(*line, *column));
                let discarded = self.emit_intrinsic_call(
                    "vec_remove_at",
                    vec![Operand::Copy(Place::from_local(local)), idx_op],
                    *elem_ty,
                );
                self.drop_discarded(discarded, *elem_ty);
            }
            Statement::VecPushField(id, path, base_ty, value, elem_ty, _str_view, line, column) => {
                let recv = self.field_vector_place(*id, path, *base_ty, *elem_ty);
                let val_op = self.lower_operand_moving(value);
                // Allocation failures during a field push report the push site.
                self.pending_span = Some(self.span_at(*line, *column));
                self.emit_intrinsic_call("vec_push", vec![Operand::Copy(recv), val_op], TyKind::Unit);
            }
            Statement::VecPopField(id, path, base_ty, elem_ty, line, column) => {
                let recv = self.field_vector_place(*id, path, *base_ty, *elem_ty);
                // An empty field-vector pop reports the call site.
                self.pending_span = Some(self.span_at(*line, *column));
                let discarded =
                    self.emit_intrinsic_call("vec_pop", vec![Operand::Copy(recv)], *elem_ty);
                self.drop_discarded(discarded, *elem_ty);
            }
            Statement::VecStoreField(
                id,
                path,
                base_ty,
                index,
                value,
                elem_ty,
                _str_view,
                line,
                column,
            ) => {
                let recv = self.field_vector_place(*id, path, *base_ty, *elem_ty);
                let idx_op = self.lower_operand(index);
                let mut val_op = self.lower_operand_moving(value);
                if *elem_ty == TyKind::String && expr_type(value, self.ctx) == TyKind::StrView { val_op = self.own_str_view(val_op); }
                // The element access is the store's own index; report the
                // store expression rather than the runtime's ae:0:0 fallback.
                self.pending_span = Some(self.span_at(*line, *column));
                let discarded = self.emit_intrinsic_call(
                    "vec_store",
                    vec![Operand::Copy(recv), idx_op, val_op],
                    *elem_ty,
                );
                self.drop_discarded(discarded, *elem_ty);
            }
            Statement::VecSortField(id, path, base_ty, elem_ty, reverse, ..) => {
                let recv = self.field_vector_place(*id, path, *base_ty, *elem_ty);
                let name = if *reverse { "reverse_field" } else { "sort_field" };
                self.emit_intrinsic_call(name, vec![Operand::Copy(recv)], TyKind::Unit);
            }
            Statement::MapPut(place, key, value, ..) => {
                let map_op = self.lower_map_place(place);
                let key_op = self.lower_operand(key);
                let val_op = self.lower_operand(value);
                self.emit_intrinsic_call("map_put", vec![map_op, key_op, val_op], TyKind::Unit);
            }
            // A token loop is expanded by the CFG into ResetTokens plus one
            // AdvanceTokens per iteration over a private cursor copy. The
            // cursor model is a runtime value; the token binding is a view
            // into the base string.
            Statement::ResetTokens(cursor, iteration) => {
                let (src, _) = self.ensure_var(*cursor, TyKind::Tokens);
                let (dst, _) = self.ensure_var(*iteration, TyKind::Tokens);
                self.push_stmt(StatementKind::Assign(
                    Place::from_local(dst),
                    Rvalue::Use(Operand::Copy(Place::from_local(src))),
                ));
                self.emit_intrinsic_call(
                    "reset_tokens",
                    vec![Operand::Copy(Place::from_local(dst))],
                    TyKind::Unit,
                );
            }
            Statement::AdvanceTokens(_outer, iteration, element, advanced) => {
                let (cur, _) = self.ensure_var(*iteration, TyKind::Tokens);
                let (elem_local, _) = self.ensure_var(*element, TyKind::StrView);
                let (adv_local, _) = self.ensure_var(*advanced, TyKind::Bool);
                let adv = self.emit_intrinsic_call(
                    "advance_tokens",
                    vec![Operand::Copy(Place::from_local(cur))],
                    TyKind::Bool,
                );
                let tok = self.emit_intrinsic_call(
                    "tokens_current",
                    vec![Operand::Copy(Place::from_local(cur))],
                    TyKind::StrView,
                );
                self.push_stmt(StatementKind::Assign(
                    Place::from_local(adv_local),
                    Rvalue::Use(Operand::Copy(Place::from_local(adv))),
                ));
                self.push_stmt(StatementKind::Assign(
                    Place::from_local(elem_local),
                    Rvalue::Use(Operand::Copy(Place::from_local(tok))),
                ));
            }
            Statement::LoopBorrow(guard, container, line, column) => {
                self.pending_span = Some(self.span_at(*line, *column));
                self.lower_loop_borrow(*guard, container);
            }
            Statement::LoopRelease(guard) => {
                self.lower_loop_release(*guard);
            }
            Statement::ForTokens(..) => {
                // The CFG expands a token loop into reset/advance blocks; a
                // raw ForTokens statement would mean that expansion was
                // skipped, so keep the named failure.
                let message = "token cursors (for-in over a tokenize result) are not supported by the pure MIR pipeline yet";
                if !self.unsupported.iter().any(|existing| existing == message) {
                    self.unsupported.push(message.to_owned());
                }
            }
            Statement::PtrStore(id, value, ..) => {
                let val_ty = expr_type(value, self.ctx);
                let ptr_ty = self
                    .ctx
                    .find_pointee(val_ty)
                    .map(TyKind::PtrMut)
                    .unwrap_or(TyKind::PtrMut(0));
                let (local, _) = self.ensure_var(*id, ptr_ty);
                let val_op = self.lower_operand(value);
                let place = Place::from_local(local).project(ProjectionElem::Deref);
                self.push_stmt(StatementKind::Assign(place, Rvalue::Use(val_op)));
            }
            Statement::AtomicStore(handle, value) => {
                let h = self.lower_operand(handle);
                let v = self.lower_operand(value);
                self.emit_intrinsic_call("atomic_store", vec![h, v], TyKind::Unit);
            }
            Statement::SharedSet(handle, value, ..) => {
                let h = self.lower_operand(handle);
                let v = self.lower_operand(value);
                self.emit_intrinsic_call("shared_set", vec![h, v], TyKind::Unit);
            }
            Statement::ChanClose(handle) => {
                let h = self.lower_operand(handle);
                self.emit_intrinsic_call("chan_close", vec![h], TyKind::Unit);
            }
            Statement::TaskSpawn(ex, slots, callable, ..) => {
                let mut ops = vec![self.lower_operand(ex), self.lower_operand(callable)];
                ops.extend(slots.iter().map(|s| self.lower_operand_moving(s)));
                self.append_spawn_borrows(&mut ops, callable);
                self.emit_intrinsic_call("task_spawn", ops, TyKind::Unit);
            }
            Statement::TaskYield => {
                self.emit_intrinsic_call("task_yield", Vec::new(), TyKind::Unit);
            }
            Statement::ScopeSpawn(sc, slots, callable, ..) => {
                let mut ops = vec![self.lower_operand(sc), self.lower_operand(callable)];
                ops.extend(slots.iter().map(|s| self.lower_operand_moving(s)));
                self.append_spawn_borrows(&mut ops, callable);
                self.emit_intrinsic_call("scope_spawn", ops, TyKind::Unit);
            }
            Statement::PoolSpawn(p, slots, callable, ..) => {
                let mut ops = vec![self.lower_operand(p), self.lower_operand(callable)];
                ops.extend(slots.iter().map(|s| self.lower_operand_moving(s)));
                self.append_spawn_borrows(&mut ops, callable);
                self.emit_intrinsic_call("pool_spawn", ops, TyKind::Unit);
            }
            // Control-flow statements are already lowered by `flow::build_cfg`.
            Statement::If(..)
            | Statement::While(..)
            | Statement::For(..)
            | Statement::Match(..)
            | Statement::Propagate(..)
            | Statement::Return(..)
            | Statement::ReturnField { .. }
            | Statement::Exit(..)
            | Statement::Break
            | Statement::Continue(..)
            | Statement::Unsafe(..) => {
                self.push_stmt(StatementKind::Nop);
            }
        }
    }

    pub(super) fn lower_terminator(&mut self, term: &CfgTerminator) {
        match term {
            CfgTerminator::Goto(target) => {
                let target_bb = self.cfg_entry_bbs[*target];
                self.set_terminator(TerminatorKind::Goto { target: target_bb });
            }
            CfgTerminator::Branch(cond, yes, no) => {
                let yes_bb = self.cfg_entry_bbs[*yes];
                let no_bb = self.cfg_entry_bbs[*no];
                self.lower_branch(cond, yes_bb, no_bb);
            }
            CfgTerminator::Switch(subject, path, _layout, targets, default) => {
                let (subj_local, _) = self.ensure_var(*subject, TyKind::Enum("", 0));
                let mut place = Place::from_local(subj_local);
                for &(variant, field_idx) in path {
                    place.projection.push(ProjectionElem::Downcast(variant));
                    place.projection.push(ProjectionElem::Field(field_idx));
                }
                let discr_local = self.assign_to_temp(
                    TyKind::Int(IntTy::I64),
                    Rvalue::Discriminant(place),
                );
                let mut cases: Vec<(u128, BasicBlockId)> = targets
                    .iter()
                    .map(|&(v, bb)| (v as u128, self.cfg_entry_bbs[bb]))
                    .collect();
                let otherwise = if let Some(def_bb) = default {
                    self.cfg_entry_bbs[*def_bb]
                } else if let Some((_, last_bb)) = cases.pop() {
                    last_bb
                } else {
                    self.set_terminator(TerminatorKind::Unreachable);
                    return;
                };
                self.set_terminator(TerminatorKind::SwitchInt {
                    discr: Operand::Copy(Place::from_local(discr_local)),
                    targets: SwitchTargets::new(cases, otherwise),
                });
            }
            CfgTerminator::Return(expr) => {
                let val_ty = expr_type(expr, self.ctx);
                // The returned expression is a moving position: a bare
                // binding is taken, leaving its slot empty for the release
                // list below.
                let val_op = self.lower_operand_moving(expr);
                self.stamp_expr_span(expr);
                if self.pending_span.is_none()
                    && let Some((line, column)) = self.last_source_pos
                {
                    self.pending_span = Some(self.span_at(line, column));
                }
                let ret_ty = self.locals[0].ty;
                // The parser's scope releases ride the return (the legacy
                // backends run them *after* the value is copied out). The CFG
                // appends them as trailing `Drop` statements, so the return
                // assignment is inserted before that run: a drop of the
                // returned binding must not precede the copy that moves it.
                let insert_at = {
                    let statements = &self.blocks[self.cur_bb.index()].statements;
                    let mut at = statements.len();
                    while at > 0 && matches!(statements[at - 1].kind, StatementKind::Drop(_)) {
                        at -= 1;
                    }
                    at
                };
                let mark = self.blocks[self.cur_bb.index()].statements.len();
                self.assign_checked(
                    Place::from_local(LocalId::RETURN_PLACE),
                    ret_ty,
                    Rvalue::Use(val_op),
                    val_ty,
                );
                let tail = self.blocks[self.cur_bb.index()].statements.split_off(mark);
                self.blocks[self.cur_bb.index()]
                    .statements
                    .splice(insert_at..insert_at, tail);
                self.set_terminator(TerminatorKind::Return);
            }
            CfgTerminator::Exit(expr) => {
                let code_op = self.lower_operand(expr);
                let dest = self.fresh_temp(TyKind::Unit);
                let func = self.intrinsic_fn("exit");
                self.set_terminator(TerminatorKind::Call {
                    func,
                    args: vec![code_op],
                    destination: Place::from_local(dest),
                    target: None,
                });
            }
            CfgTerminator::Unreachable => {
                // `flow::build_cfg` leaves `main`'s implicit fallthrough as `CfgTerminator::Unreachable`
                // (meaning implicit exit-0); initialize `_0` and return normally instead of trapping.
                if self.name == "main" {
                    let ret_ty = self.locals[0].ty;
                    let default_val = match ret_ty {
                        TyKind::Int(_) => ConstValue::Int(0),
                        _ => ConstValue::Unit,
                    };
                    let val_ty = match ret_ty {
                        TyKind::Int(_) => ret_ty,
                        _ => TyKind::Unit,
                    };
                    self.push_stmt(StatementKind::Assign(
                        Place::from_local(LocalId::RETURN_PLACE),
                        Rvalue::Use(Operand::Constant(Constant::new(val_ty, default_val))),
                    ));
                    self.set_terminator(TerminatorKind::Return);
                } else {
                    self.set_terminator(TerminatorKind::Unreachable);
                }
            }
        }
    }

    fn lower_branch(&mut self, cond: &Expr, yes_bb: BasicBlockId, no_bb: BasicBlockId) {
        match cond {
            Expr::Binary(lhs, Kind::And, rhs, ..) => {
                let rhs_bb = self.new_block();
                self.lower_branch(lhs, rhs_bb, no_bb);
                self.cur_bb = rhs_bb;
                self.lower_branch(rhs, yes_bb, no_bb);
            }
            Expr::Binary(lhs, Kind::Or, rhs, ..) => {
                let rhs_bb = self.new_block();
                self.lower_branch(lhs, yes_bb, rhs_bb);
                self.cur_bb = rhs_bb;
                self.lower_branch(rhs, yes_bb, no_bb);
            }
            Expr::Not(inner) => {
                self.lower_branch(inner, no_bb, yes_bb);
            }
            other => {
                let discr = self.lower_operand(other);
                self.set_terminator(TerminatorKind::SwitchInt {
                    discr,
                    targets: SwitchTargets::if_bool(yes_bb, no_bb),
                });
            }
        }
    }
}
