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
            // Native TCP intrinsics: handles and limits are scalars, strings
            // are read (the runtime copies what it sends / dials).
            Expr::TcpListen(port, ..) => ("tcp_listen", vec![self.lower_operand(port)]),
            Expr::TcpAccept(handle, ..) => ("tcp_accept", vec![self.lower_operand(handle)]),
            Expr::TcpConnect(host, port, ..) => (
                "tcp_connect",
                vec![self.lower_operand(host), self.lower_operand(port)],
            ),
            Expr::TcpSend(handle, data, ..) => (
                "tcp_send",
                vec![self.lower_operand(handle), self.lower_operand(data)],
            ),
            Expr::TcpRecv(handle, limit, ..) => (
                "tcp_recv",
                vec![self.lower_operand(handle), self.lower_operand(limit)],
            ),
            Expr::TcpRecvExact(handle, limit, ..) => (
                "tcp_recv_exact",
                vec![self.lower_operand(handle), self.lower_operand(limit)],
            ),
            Expr::TlsConnect(host, port, ..) => (
                "tls_connect",
                vec![self.lower_operand(host), self.lower_operand(port)],
            ),
            Expr::TlsSend(handle, data, ..) => (
                "tls_send",
                vec![self.lower_operand(handle), self.lower_operand(data)],
            ),
            Expr::TlsRecv(handle, limit, ..) => (
                "tls_recv",
                vec![self.lower_operand(handle), self.lower_operand(limit)],
            ),
            Expr::TlsClose(handle, ..) => ("tls_close", vec![self.lower_operand(handle)]),
            Expr::TermRawOn(..) => ("term_raw_on", Vec::new()),
            Expr::TermCols(..) => ("term_cols", Vec::new()),
            Expr::TermRows(..) => ("term_rows", Vec::new()),
            Expr::TermRawOff(..) => ("term_raw_off", Vec::new()),
            Expr::TermReadKey(timeout, ..) => ("term_read_key", vec![self.lower_operand(timeout)]),
            Expr::ProcSpawn(command, ..) => ("proc_spawn", vec![self.lower_operand(command)]),
            Expr::ProcSpawnPty(command, ..) => {
                ("proc_spawn_pty", vec![self.lower_operand(command)])
            }
            Expr::ProcPtyResize(handle, rows, cols, ..) => (
                "proc_pty_resize",
                vec![
                    self.lower_operand(handle),
                    self.lower_operand(rows),
                    self.lower_operand(cols),
                ],
            ),
            Expr::ProcRead(handle, which, limit, ..) => (
                "proc_read",
                vec![
                    self.lower_operand(handle),
                    self.lower_operand(which),
                    self.lower_operand(limit),
                ],
            ),
            Expr::ProcWrite(handle, data, ..) => (
                "proc_write",
                vec![self.lower_operand(handle), self.lower_operand(data)],
            ),
            Expr::ProcWait(handle, ..) => ("proc_wait", vec![self.lower_operand(handle)]),
            Expr::ProcKill(handle, ..) => ("proc_kill", vec![self.lower_operand(handle)]),
            Expr::ProcClose(handle, ..) => ("proc_close", vec![self.lower_operand(handle)]),
            Expr::PluginOpen(path, ..) => ("plugin_open", vec![self.lower_operand(path)]),
            Expr::PluginCall(handle, symbol, input, ..) => (
                "plugin_call",
                vec![
                    self.lower_operand(handle),
                    self.lower_operand(symbol),
                    self.lower_operand(input),
                ],
            ),
            Expr::PluginClose(handle, ..) => ("plugin_close", vec![self.lower_operand(handle)]),
            Expr::LockFile(path, exclusive, wait, ..) => (
                "lock_file",
                vec![
                    self.lower_operand(path),
                    self.lower_operand(exclusive),
                    self.lower_operand(wait),
                ],
            ),
            Expr::UnlockFile(handle, ..) => ("unlock_file", vec![self.lower_operand(handle)]),
            Expr::TcpRecvTimeout(handle, limit, wait, ..) => (
                "tcp_recv_timeout",
                vec![
                    self.lower_operand(handle),
                    self.lower_operand(limit),
                    self.lower_operand(wait),
                ],
            ),
            Expr::TcpSetNonblocking(handle, on, ..) => (
                "tcp_set_nonblocking",
                vec![self.lower_operand(handle), self.lower_operand(on)],
            ),
            Expr::TcpAcceptTimeout(handle, wait, ..) => (
                "tcp_accept_timeout",
                vec![self.lower_operand(handle), self.lower_operand(wait)],
            ),
            Expr::TcpShutdownWrite(handle, ..) => {
                ("tcp_shutdown_write", vec![self.lower_operand(handle)])
            }
            Expr::UdpBind(port, ..) => ("udp_bind", vec![self.lower_operand(port)]),
            Expr::UdpPort(handle, ..) => ("udp_port", vec![self.lower_operand(handle)]),
            Expr::UdpSendTo(handle, host, port, text, ..) => (
                "udp_send_to",
                vec![
                    self.lower_operand(handle),
                    self.lower_operand(host),
                    self.lower_operand(port),
                    self.lower_operand(text),
                ],
            ),
            Expr::UdpRecvFrom(handle, limit, ..) => (
                "udp_recv_from",
                vec![self.lower_operand(handle), self.lower_operand(limit)],
            ),
            Expr::UdpRecvTimeout(handle, limit, wait, ..) => (
                "udp_recv_timeout",
                vec![
                    self.lower_operand(handle),
                    self.lower_operand(limit),
                    self.lower_operand(wait),
                ],
            ),
            Expr::TcpWaitRead(handle, wait, ..) => (
                "tcp_wait_read",
                vec![self.lower_operand(handle), self.lower_operand(wait)],
            ),
            Expr::TcpTryRecv(handle, limit, ..) => (
                "tcp_try_recv",
                vec![self.lower_operand(handle), self.lower_operand(limit)],
            ),
            Expr::TcpClose(handle, ..) => ("tcp_close", vec![self.lower_operand(handle)]),
            Expr::TcpPort(handle, ..) => ("tcp_port", vec![self.lower_operand(handle)]),
            Expr::TcpRecvQueued(handle, ..) => {
                ("tcp_recv_queued", vec![self.lower_operand(handle)])
            }
            Expr::Contains(h, n, ..) => {
                let h_op = self.lower_operand(h);
                let n_op = self.lower_operand(n);
                ("contains", vec![h_op, n_op])
            }
            Expr::Slice(b, s, e, line, column) => {
                let b_op = self.lower_operand(b);
                let s_op = self.lower_operand(s);
                let e_op = self.lower_operand(e);
                self.pending_span = Some(self.span_at(*line, *column));
                ("slice", vec![b_op, s_op, e_op])
            }
            Expr::FloatToString(e, ..) => ("float_to_string", vec![self.lower_operand(e)]),
            Expr::ToString(e, ..) | Expr::BoolToString(e, ..) => ("to_string", vec![self.lower_operand(e)]),
            Expr::StrEq(a, b, negated) => {
                let a_op = self.lower_operand(a);
                let b_op = self.lower_operand(b);
                (if *negated { "str_ne" } else { "str_eq" }, vec![a_op, b_op])
            }
            Expr::MapNew(..) => ("map_new", Vec::new()),
            Expr::MapGet(p, k, ..) => {
                let p_op = self.lower_map_place(p);
                let k_op = self.lower_operand(k);
                ("map_get", vec![p_op, k_op])
            }
            Expr::MapHas(p, k, ..) => {
                let p_op = self.lower_map_place(p);
                let k_op = self.lower_operand(k);
                ("map_has", vec![p_op, k_op])
            }
            Expr::MapRemove(p, k, ..) => {
                let p_op = self.lower_map_place(p);
                let k_op = self.lower_operand(k);
                ("map_remove", vec![p_op, k_op])
            }
            Expr::MapInc(p, k, v, ..) => {
                let p_op = self.lower_map_place(p);
                let k_op = self.lower_operand(k);
                let v_op = self.lower_operand(v);
                ("map_inc", vec![p_op, k_op, v_op])
            }
            Expr::MapKeys(p, ..) => ("map_keys", vec![self.lower_map_place(p)]),
            Expr::MapValues(p, ..) => ("map_values", vec![self.lower_map_place(p)]),
            Expr::RunCommand(prog, vid, ..) => {
                let prog_op = self.lower_operand(prog);
                let vec_ty = vector_ty(self.ctx, Type::String, false);
                let (local, _) = self.ensure_var(*vid, vec_ty);
                (
                    "run_command",
                    vec![prog_op, Operand::Copy(Place::from_local(local))],
                )
            }
            Expr::Lines(e, ..) => ("lines", vec![self.lower_operand(e)]),
            Expr::CountLinesWith(t, p, ..) => {
                let t_op = self.lower_operand(t);
                let p_op = self.lower_operand(p);
                ("count_lines_with", vec![t_op, p_op])
            }
            Expr::TryListDir(p, ..) => ("list_dir", vec![self.lower_operand(p)]),
            Expr::PathExists(p, ..) => ("path_exists", vec![self.lower_operand(p)]),
            Expr::PathIsDir(p, ..) => ("path_is_dir", vec![self.lower_operand(p)]),
            Expr::ParseInt(t, ..) => ("parse_int", vec![self.lower_operand(t)]),
            Expr::ParseF64(t, ..) => ("parse_f64", vec![self.lower_operand(t)]),
            Expr::PathJoin(a, b, ..) => {
                let a_op = self.lower_operand(a);
                let b_op = self.lower_operand(b);
                ("path_join", vec![a_op, b_op])
            }
            Expr::PathName(p, ..) => ("path_name", vec![self.lower_operand(p)]),
            Expr::PathParent(p, ..) => ("path_parent", vec![self.lower_operand(p)]),
            Expr::TryFileInfo(p, ..) => ("file_info", vec![self.lower_operand(p)]),
            Expr::TryCopyFile(a, b, ..) => {
                let a_op = self.lower_operand(a);
                let b_op = self.lower_operand(b);
                ("copy_file", vec![a_op, b_op])
            }
            Expr::TryRenamePath(a, b, ..) => {
                let a_op = self.lower_operand(a);
                let b_op = self.lower_operand(b);
                ("rename_path", vec![a_op, b_op])
            }
            Expr::TryRemoveFile(p, ..) => ("remove_file", vec![self.lower_operand(p)]),
            Expr::TryRemoveDir(p, ..) => ("remove_dir", vec![self.lower_operand(p)]),
            Expr::TryCreateDir(p, ..) => ("create_dir", vec![self.lower_operand(p)]),
            Expr::SetCwd(p, ..) => ("set_cwd", vec![self.lower_operand(p)]),
            Expr::Utf8Len(e, ..) => ("utf8_len", vec![self.lower_operand(e)]),
            Expr::Utf8Prefix(e, n, line, column) => {
                let e_op = self.lower_operand(e);
                let n_op = self.lower_operand(n);
                // A negative count is a runtime failure; it reports the call
                // site, so the runtime's "character index out of bounds"
                // carries the same line:column the interpreter reports.
                self.pending_span = Some(self.span_at(*line, *column));
                ("utf8_prefix", vec![e_op, n_op])
            }
            Expr::Trim(e, ..) => ("trim", vec![self.lower_operand(e)]),
            Expr::StartsWith(a, b) => {
                let a_op = self.lower_operand(a);
                let b_op = self.lower_operand(b);
                ("starts_with", vec![a_op, b_op])
            }
            Expr::EndsWith(a, b) => {
                let a_op = self.lower_operand(a);
                let b_op = self.lower_operand(b);
                ("ends_with", vec![a_op, b_op])
            }
            Expr::TryAppendFile(p, t, ..) => {
                let p_op = self.lower_operand(p);
                let t_op = self.lower_operand(t);
                ("append_file", vec![p_op, t_op])
            }
            Expr::Env(n, ..) => ("env", vec![self.lower_operand(n)]),
            Expr::JsonGet(s, k, ..) => {
                let s_op = self.lower_operand(s);
                let k_op = self.lower_operand(k);
                ("json_get", vec![s_op, k_op])
            }
            Expr::JsonInt(s, k, ..) => {
                let s_op = self.lower_operand(s);
                let k_op = self.lower_operand(k);
                ("json_int", vec![s_op, k_op])
            }
            Expr::JsonBool(s, k, ..) => {
                let s_op = self.lower_operand(s);
                let k_op = self.lower_operand(k);
                ("json_bool", vec![s_op, k_op])
            }
            Expr::JsonLen(s, k, ..) => {
                let s_op = self.lower_operand(s);
                let k_op = self.lower_operand(k);
                ("json_len", vec![s_op, k_op])
            }
            Expr::JsonHas(s, k, ..) => {
                let s_op = self.lower_operand(s);
                let k_op = self.lower_operand(k);
                ("json_has", vec![s_op, k_op])
            }
            Expr::Find(t, p, ..) => {
                let t_op = self.lower_operand(t);
                let p_op = self.lower_operand(p);
                ("find", vec![t_op, p_op])
            }
            Expr::ReadStdin(..) => ("read_stdin", Vec::new()),
            Expr::ReadLine(..) => ("read_stdin_line", Vec::new()),
            Expr::Cwd(..) => ("cwd", Vec::new()),
            Expr::StrVecNew(..) => ("strvec_new", Vec::new()),
            Expr::F64VecNew(..) => ("f64vec_new", Vec::new()),
            Expr::NowMs => ("now_ms", Vec::new()),
            Expr::NowS => ("now_s", Vec::new()),
            Expr::MathCall(index, args, ..) => {
                let name = MATH_FNS[*index as usize].0;
                let ops = args.iter().map(|a| self.lower_operand(a)).collect();
                (name, ops)
            }
            Expr::IntMathCall(kind, a, b, line, column, ..) => {
                // Integer math builtins (min/max/abs) on i64, distinct from
                // the f64 MathCall surface.
                let name = kind.name();
                let mut ops = vec![self.lower_operand(a)];
                if let Some(b) = b {
                    ops.push(self.lower_operand(b));
                }
                self.pending_span = Some(self.span_at(*line, *column));
                (name, ops)
            }
            Expr::IntMethod(kind, recv, arg, ..) => {
                let mut ops = vec![self.lower_operand(recv)];
                if let Some(arg) = arg {
                    ops.push(self.lower_operand(arg));
                }
                (kind.mir_name(), ops)
            }
            Expr::Spawn(slots, callable, _, line, column) => {
                self.pending_span = Some(self.span_at(*line, *column));
                let mut ops: Vec<Operand> =
                    slots.iter().map(|s| self.lower_operand_moving(s)).collect();
                // A spawned closure may also read parent storage: its lifted
                // function takes those borrow-capture views/refs after the
                // moved captures, and the join keeps the storage alive.
                self.append_spawn_borrows(&mut ops, callable);
                ops.push(self.lower_operand(callable));
                ("thread_spawn", ops)
            }
            Expr::Wait(handle, ..) => ("thread_wait", vec![self.lower_operand_moving(handle)]),
            Expr::AtomicNew(v) => ("atomic_new", vec![self.lower_operand(v)]),
            Expr::AtomicLoad(h) => ("atomic_load", vec![self.lower_operand(h)]),
            Expr::AtomicAdd(h, v) => {
                let h_op = self.lower_operand(h);
                let v_op = self.lower_operand(v);
                ("atomic_add", vec![h_op, v_op])
            }
            Expr::AtomicCas(h, e, d) => {
                let h_op = self.lower_operand(h);
                let e_op = self.lower_operand(e);
                let d_op = self.lower_operand(d);
                ("atomic_cas", vec![h_op, e_op, d_op])
            }
            Expr::SharedNew(v, _) => ("shared_new", vec![self.lower_operand(v)]),
            Expr::SharedGet(h, _) => ("shared_get", vec![self.lower_operand(h)]),
            Expr::MutexNew => ("mutex_new", Vec::new()),
            Expr::MutexLock(h) => ("mutex_lock", vec![self.lower_operand(h)]),
            Expr::ChanNew(c) => ("chan_new", vec![self.lower_operand(c)]),
            Expr::ChanSend(h, v) => {
                let h_op = self.lower_operand(h);
                let v_op = self.lower_operand(v);
                ("chan_send", vec![h_op, v_op])
            }
            Expr::ChanTrySend(h, v) => {
                let h_op = self.lower_operand(h);
                let v_op = self.lower_operand(v);
                ("chan_try_send", vec![h_op, v_op])
            }
            Expr::ChanRecv(h) => ("chan_recv", vec![self.lower_operand(h)]),
            Expr::ChanSelect(a, b) => {
                let a_op = self.lower_operand(a);
                let b_op = self.lower_operand(b);
                ("chan_select", vec![a_op, b_op])
            }
            Expr::ExecNew => ("exec_new", Vec::new()),
            Expr::ExecRun(h) => ("exec_run", vec![self.lower_operand(h)]),
            Expr::ScopeNew => ("scope_new", Vec::new()),
            Expr::PoolNew(n) => ("pool_new", vec![self.lower_operand(n)]),
            Expr::PoolJoin(h) => ("pool_join", vec![self.lower_operand(h)]),
            Expr::PtrOffset(p, c, bytewise, ..) => {
                let p_op = self.lower_operand(p);
                let c_op = self.lower_operand(c);
                (
                    if *bytewise {
                        "byte_offset"
                    } else {
                        "ptr_offset"
                    },
                    vec![p_op, c_op],
                )
            }
            Expr::PtrCast(p, mutable, ..) => (
                if *mutable { "ptr_cast_mut" } else { "ptr_cast" },
                vec![self.lower_operand(p)],
            ),
            Expr::PtrDropInPlace(p, ..) => ("ptr_drop_in_place", vec![self.lower_operand(p)]),
            Expr::PtrNull(..) => ("ptr_null", Vec::new()),
            Expr::PtrIsNull(p) => ("ptr_is_null", vec![self.lower_operand(p)]),
            Expr::PtrWrite(p, v, ..) => {
                let p_op = self.lower_operand(p);
                // The written slot becomes the owner of the value, so this is
                // a moving position: a temporary the caller materialized must
                // not also be dropped at scope exit.
                let v_op = self.lower_operand_moving(v);
                ("ptr_write", vec![p_op, v_op])
            }
            // All other expressions are handled directly in `lower_expr`.
            _ => ("unknown_expr", Vec::new()),
        };
        if let Some((line, column)) = net_span {
            self.pending_span = Some(self.span_at(line, column));
        }
        result
    }
}
