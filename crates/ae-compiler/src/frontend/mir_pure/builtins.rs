//! Builtin expression intrinsic lowering for pure MIR.

use ae_mir::{Operand, Place};
use ae_ty::TyKind;

use super::PureMirBuilder;
use super::types::vector_ty;
use crate::frontend::{Expr, MATH_FNS, Type};

impl PureMirBuilder<'_> {
    pub(super) fn lower_expr_intrinsic_args(
        &mut self,
        expr: &Expr,
    ) -> (&'static str, Vec<Operand>) {
        // Runtime intrinsics trap at their call site; the span is applied
        // after the arms build the operands, because materializing an
        // argument temporary would otherwise consume it.
        let call_span = match expr {
            Expr::RuntimeCall(_, _, _, line, column)
            | Expr::ParseF64(_, line, column) => Some((*line, *column)),
            _ => None,
        };
        let result = match expr {
            Expr::VecLit(values, elem_ty, ..) => {
                let _ = elem_ty;
                let ops = values
                    .iter()
                    .map(|v| self.lower_operand_moving(v))
                    .collect();
                ("vec_new", ops)
            }
            Expr::VecIndex(id, index, line, column, borrowed, elem) => {
                let vec_ty = vector_ty(self.ctx, *elem, *borrowed);
                let (local, _) = self.ensure_var(*id, vec_ty);
                let idx_op = self.lower_operand(index);
                self.pending_span = Some(self.span_at(*line, *column));
                (
                    "vec_index",
                    vec![Operand::Copy(Place::from_local(local)), idx_op],
                )
            }
            Expr::StrVecIndex(id, index, line, column, borrowed) => {
                let vec_ty = vector_ty(self.ctx, Type::String, *borrowed);
                let (local, _) = self.ensure_var(*id, vec_ty);
                let idx_op = self.lower_operand(index);
                self.pending_span = Some(self.span_at(*line, *column));
                (
                    "vec_index",
                    vec![Operand::Copy(Place::from_local(local)), idx_op],
                )
            }
            Expr::VecIndexOf(base, index, line, column, _) => {
                let b = self.lower_operand(base);
                let i = self.lower_operand(index);
                self.pending_span = Some(self.span_at(*line, *column));
                ("vec_index_of", vec![b, i])
            }
            Expr::SliceOf(slot, source, elem, _, _, mutable) => {
                let ty = match *source {
                    Type::Slice(_) | Type::SliceMut(_) => {
                        let id = self.ctx.find_slice_elem(*elem).unwrap_or(0);
                        if *mutable {
                            TyKind::SliceMut(id)
                        } else {
                            TyKind::Slice(id)
                        }
                    }
                    other => other,
                };
                let (local, _) = self.ensure_var(*slot, ty);
                ("slice_of", vec![Operand::Copy(Place::from_local(local))])
            }
            Expr::SliceIndex(slot, index, line, column, elem) => {
                let ty = TyKind::Slice(self.ctx.find_slice_elem(*elem).unwrap_or(0));
                let (local, _) = self.ensure_var(*slot, ty);
                let idx_op = self.lower_operand(index);
                self.pending_span = Some(self.span_at(*line, *column));
                (
                    "slice_index",
                    vec![Operand::Copy(Place::from_local(local)), idx_op],
                )
            }
            Expr::SliceRange(slot, source, elem, start, end, line, column, mutable) => {
                let ty = match *source {
                    Type::Slice(_) | Type::SliceMut(_) => {
                        let id = self.ctx.find_slice_elem(*elem).unwrap_or(0);
                        if *mutable {
                            TyKind::SliceMut(id)
                        } else {
                            TyKind::Slice(id)
                        }
                    }
                    other => other,
                };
                let (local, _) = self.ensure_var(*slot, ty);
                let s = self.lower_operand(start);
                let e = self.lower_operand(end);
                self.pending_span = Some(self.span_at(*line, *column));
                (
                    "slice_range",
                    vec![Operand::Copy(Place::from_local(local)), s, e],
                )
            }
            Expr::SliceView(id, field, start, end, line, column) => {
                let base = self.string_base_operand(*id, field);
                let s = self.lower_operand(start);
                let e = self.lower_operand(end);
                self.pending_span = Some(self.span_at(*line, *column));
                ("slice_view", vec![base, s, e])
            }
            Expr::Tokens(id, field, sep, line, column) => {
                let base = self.string_base_operand(*id, field);
                let s = self.lower_operand(sep);
                // The cursor carries its call site: an empty separator (and
                // the 16-byte limit) reports the tokenize call (ADR-0240).
                self.pending_span = Some(self.span_at(*line, *column));
                ("tokens", vec![base, s])
            }
            Expr::Join(id, sep, ..) => {
                let vec_ty = vector_ty(self.ctx, Type::String, false);
                let (local, _) = self.ensure_var(*id, vec_ty);
                let s = self.lower_operand(sep);
                ("join", vec![Operand::Copy(Place::from_local(local)), s])
            }
            Expr::Split(base, sep, line, column, ..) => {
                let b = self.lower_operand(base);
                let s = self.lower_operand(sep);
                // An empty separator is a runtime failure; it reports the call
                // site, so the runtime's "empty separator" carries the same
                // line:column the interpreter reports.
                self.pending_span = Some(self.span_at(*line, *column));
                ("split", vec![b, s])
            }
            Expr::StrReplace(s, from, to, line, column) => {
                let s_op = self.lower_operand(s);
                let from_op = self.lower_operand(from);
                let to_op = self.lower_operand(to);
                // An empty needle is a runtime failure; it reports the call
                // site, so the runtime's "empty separator" carries the same
                // line:column the interpreter reports.
                self.pending_span = Some(self.span_at(*line, *column));
                ("replace", vec![s_op, from_op, to_op])
            }
            Expr::StrRepeat(s, n, line, column) => {
                let s_op = self.lower_operand(s);
                let n_op = self.lower_operand(n);
                // A negative count is a runtime failure; it reports the call
                // site.
                self.pending_span = Some(self.span_at(*line, *column));
                ("repeat", vec![s_op, n_op])
            }
            Expr::Bytes(e, ..) => ("bytes", vec![self.lower_operand(e)]),
            _ => self.lower_system_args(expr),
        };
        if let Some((line, column)) = call_span {
            self.pending_span = Some(self.span_at(line, column));
        }
        result
    }
}

mod system;
