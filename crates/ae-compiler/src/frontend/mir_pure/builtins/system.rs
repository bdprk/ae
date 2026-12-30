use super::*;

impl PureMirBuilder<'_> {
    pub(super) fn lower_system_args(
        &mut self,
        expr: &Expr,
    ) -> (&'static str, Vec<Operand>) {
        match expr {
            Expr::RuntimeCall(name, args, ..) => (
                *name,
                args.iter().map(|arg| self.lower_operand(arg)).collect(),
            ),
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
        }
    }
}
