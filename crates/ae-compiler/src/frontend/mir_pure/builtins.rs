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
        // The network intrinsics trap at their call site; the span is applied
        // after the arms build the operands, because materializing an
        // argument temporary would otherwise consume it.
        let net_span = match expr {
            Expr::TcpListen(_, line, column)
            | Expr::TcpAccept(_, line, column)
            | Expr::TcpShutdownWrite(_, line, column)
            | Expr::TcpClose(_, line, column)
            | Expr::TlsClose(_, line, column)
            | Expr::TermRawOn(line, column)
            | Expr::TermRawOff(line, column)
            | Expr::TermCols(line, column)
            | Expr::TermRows(line, column)
            | Expr::ProcSpawn(_, line, column)
            | Expr::ProcSpawnPty(_, line, column)
            | Expr::ProcWait(_, line, column)
            | Expr::ProcKill(_, line, column)
            | Expr::ProcClose(_, line, column)
            | Expr::PluginOpen(_, line, column)
            | Expr::PluginClose(_, line, column)
            | Expr::UnlockFile(_, line, column)
            | Expr::TcpPort(_, line, column)
            | Expr::UdpBind(_, line, column)
            | Expr::UdpPort(_, line, column)
            | Expr::ParseF64(_, line, column) => Some((*line, *column)),
            Expr::TcpConnect(_, _, line, column)
            | Expr::TcpSend(_, _, line, column)
            | Expr::TcpRecv(_, _, line, column)
            | Expr::TcpRecvExact(_, _, line, column)
            | Expr::TlsConnect(_, _, line, column)
            | Expr::TlsSend(_, _, line, column)
            | Expr::TlsRecv(_, _, line, column)
            | Expr::TermReadKey(_, line, column)
            | Expr::ProcWrite(_, _, line, column)
            | Expr::TcpSetNonblocking(_, _, line, column)
            | Expr::TcpWaitRead(_, _, line, column)
            | Expr::UdpRecvFrom(_, _, line, column) => Some((*line, *column)),
            Expr::ProcRead(_, _, _, line, column) => Some((*line, *column)),
            Expr::PluginCall(_, _, _, line, column) => Some((*line, *column)),
            Expr::TcpRecvTimeout(_, _, _, _, line, column)
            | Expr::UdpRecvTimeout(_, _, _, _, line, column)
            | Expr::UdpSendTo(_, _, _, _, line, column)
            | Expr::LockFile(_, _, _, line, column) => Some((*line, *column)),
            Expr::ProcPtyResize(_, _, _, line, column) => Some((*line, *column)),
            Expr::TcpTryRecv(_, _, _, line, column)
            | Expr::TcpAcceptTimeout(_, _, _, line, column) => Some((*line, *column)),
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
            Expr::Args(..) => ("args", Vec::new()),
            Expr::ReadFile(p, line, column) => {
                // The read failure reports the call site, so the runtime's
                // "cannot read file" carries the same line:column the legacy
                // backend and the interpreter report.
                self.pending_span = Some(self.span_at(*line, *column));
                ("read_file", vec![self.lower_operand(p)])
            }
            Expr::TryReadFile(p, ..) => ("read_file", vec![self.lower_operand(p)]),
            Expr::TryReadLink(p, ..) => ("read_link", vec![self.lower_operand(p)]),
            Expr::TryRealPath(p, ..) => ("real_path", vec![self.lower_operand(p)]),
            Expr::TrySymlink(a, b, ..) => {
                let a_op = self.lower_operand(a);
                let b_op = self.lower_operand(b);
                ("symlink", vec![a_op, b_op])
            }
            Expr::ReadFileBytes(p, o, l, ..) => {
                let p_op = self.lower_operand(p);
                let o_op = self.lower_operand(o);
                let l_op = self.lower_operand(l);
                ("read_file_bytes", vec![p_op, o_op, l_op])
            }
            Expr::WriteFile(p, t, line, column) => {
                let p_op = self.lower_operand(p);
                let t_op = self.lower_operand(t);
                // A write failure reports the call site; the runtime's
                // "cannot write file" carries the same line:column the
                // legacy backend and the interpreter report.
                self.pending_span = Some(self.span_at(*line, *column));
                ("write_file", vec![p_op, t_op])
            }
            Expr::WriteStdout(t) => ("write_stdout", vec![self.lower_operand(t)]),
            Expr::WriteStderr(t) => ("write_stderr", vec![self.lower_operand(t)]),
            Expr::SleepMs(ms) => ("sleep_ms", vec![self.lower_operand(ms)]),
            Expr::TryWriteFile(p, t, _, line, column) => {
                let p_op = self.lower_operand(p);
                let t_op = self.lower_operand(t);
                // The try form returns a WriteResult instead of trapping; the
                // span still rides the statement for diagnostics.
                self.pending_span = Some(self.span_at(*line, *column));
                ("write_file", vec![p_op, t_op])
            }
            Expr::Bytes(e, ..) => ("bytes", vec![self.lower_operand(e)]),
            _ => self.lower_system_args(expr),
        };
        if let Some((line, column)) = net_span {
            self.pending_span = Some(self.span_at(line, column));
        }
        result
    }
}

mod system;
