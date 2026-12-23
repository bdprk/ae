use super::*;

// The named intrinsic for a built-in read or conversion, with one operand
// per input. Every arm mirrors what the C backend computes for the shape.
pub(super) fn expr_intrinsic(
    expr: &Expr,
    bindings: &mut Vec<MirBinding>,
    lowering: &mut MirLowering,
) -> (&'static str, Vec<MirOperand>) {
    match expr {
        // M2.12 slice 2: the raw-pointer shapes ride the intrinsic path like
        // the built-in reads.
        Expr::BorrowAs(e, ..) => ("borrow_as_ptr", vec![lower_operand(e, bindings, lowering)]),
        Expr::DerefPtr(e, ..) => ("deref_ptr", vec![lower_operand(e, bindings, lowering)]),
        Expr::PtrOffset(e, c, bytewise, ..) => (
            if *bytewise {
                "byte_offset"
            } else {
                "ptr_offset"
            },
            vec![
                lower_operand(e, bindings, lowering),
                lower_operand(c, bindings, lowering),
            ],
        ),
        Expr::ScalarCast(e, ..) => ("scalar_cast", vec![lower_operand(e, bindings, lowering)]),
        Expr::IntMethod(kind, recv, arg, ..) => {
            let mut operands = vec![lower_operand(recv, bindings, lowering)];
            if let Some(arg) = arg {
                operands.push(lower_operand(arg, bindings, lowering));
            }
            (kind.mir_name(), operands)
        }
        Expr::PtrCast(e, mutable, _pointee_id, ..) => (
            if *mutable { "ptr_cast_mut" } else { "ptr_cast" },
            vec![lower_operand(e, bindings, lowering)],
        ),
        Expr::PtrNull(..) => ("ptr_null", vec![]),
        Expr::PtrIsNull(e) => ("ptr_is_null", vec![lower_operand(e, bindings, lowering)]),
        Expr::PtrDropInPlace(e, ..) => (
            "ptr_drop_in_place",
            vec![lower_operand(e, bindings, lowering)],
        ),
        Expr::PtrWrite(p, v, ..) => (
            "ptr_write",
            vec![
                lower_operand(p, bindings, lowering),
                lower_operand(v, bindings, lowering),
            ],
        ),
        Expr::Len(e, ..) => ("len", vec![lower_operand(e, bindings, lowering)]),
        Expr::Index(id, len, index, _, _, elem_ty) => (
            "index",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    Type::ArrayOf(lowering.ctx.find_array_elem(*elem_ty).unwrap_or(0), *len),
                )),
                lower_operand(index, bindings, lowering),
            ],
        ),
        Expr::VecIndex(id, index, _, _, borrowed, element) => {
            let vector = vector_type(lowering.ctx, *element, *borrowed);
            (
                "index",
                vec![
                    MirOperand::Place(MirPlace::Local(*id, vector)),
                    lower_operand(index, bindings, lowering),
                ],
            )
        }
        Expr::StrVecIndex(id, index, _, _, borrowed) => {
            let vector = vector_type(lowering.ctx, Type::String, *borrowed);
            (
                "index",
                vec![
                    MirOperand::Place(MirPlace::Local(*id, vector)),
                    lower_operand(index, bindings, lowering),
                ],
            )
        }
        Expr::VecIndexOf(base, index, _, _, _) => (
            "index_of",
            vec![
                lower_operand(base, bindings, lowering),
                lower_operand(index, bindings, lowering),
            ],
        ),
        Expr::SliceOf(slot, source, elem, ..) => (
            "slice_of",
            vec![MirOperand::Place(MirPlace::Local(
                *slot,
                match *source {
                    Type::Slice(_) => Type::Slice(lowering.ctx.find_slice_elem(*elem).unwrap_or(0)),
                    other => other,
                },
            ))],
        ),
        Expr::SliceIndex(slot, index, _, _, elem) => (
            "slice_index",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *slot,
                    Type::Slice(lowering.ctx.find_slice_elem(*elem).unwrap_or(0)),
                )),
                lower_operand(index, bindings, lowering),
            ],
        ),
        Expr::SliceRange(slot, source, elem, start, end, ..) => (
            "slice_range",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *slot,
                    match *source {
                        Type::Slice(_) => {
                            Type::Slice(lowering.ctx.find_slice_elem(*elem).unwrap_or(0))
                        }
                        other => other,
                    },
                )),
                lower_operand(start, bindings, lowering),
                lower_operand(end, bindings, lowering),
            ],
        ),
        Expr::Join(id, sep, ..) => (
            "join",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    vector_type(lowering.ctx, Type::String, false),
                )),
                lower_operand(sep, bindings, lowering),
            ],
        ),
        Expr::Split(base, sep, ..) => (
            "split",
            vec![
                lower_operand(base, bindings, lowering),
                lower_operand(sep, bindings, lowering),
            ],
        ),
        Expr::StrReplace(s, from, to, ..) => (
            "replace",
            vec![
                lower_operand(s, bindings, lowering),
                lower_operand(from, bindings, lowering),
                lower_operand(to, bindings, lowering),
            ],
        ),
        Expr::StrRepeat(s, n, ..) => (
            "repeat",
            vec![
                lower_operand(s, bindings, lowering),
                lower_operand(n, bindings, lowering),
            ],
        ),
        Expr::Args(..) => ("args", vec![]),
        Expr::ReadFile(path, ..) => ("read_file", vec![lower_operand(path, bindings, lowering)]),
        Expr::ReadFileBytes(path, offset, limit, ..) => (
            "read_file_bytes",
            vec![
                lower_operand(path, bindings, lowering),
                lower_operand(offset, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::WriteFile(path, text, ..) => (
            "write_file",
            vec![
                lower_operand(path, bindings, lowering),
                lower_operand(text, bindings, lowering),
            ],
        ),
        Expr::WriteStdout(text) => {
            ("write_stdout", vec![lower_operand(text, bindings, lowering)])
        }
        Expr::WriteStderr(text) => {
            ("write_stderr", vec![lower_operand(text, bindings, lowering)])
        }
        Expr::SleepMs(ms) => ("sleep_ms", vec![lower_operand(ms, bindings, lowering)]),
        Expr::Bytes(e, ..) => ("bytes", vec![lower_operand(e, bindings, lowering)]),
        Expr::Contains(haystack, needle, ..) => (
            "contains",
            vec![
                lower_operand(haystack, bindings, lowering),
                lower_operand(needle, bindings, lowering),
            ],
        ),
        Expr::Slice(base, start, end, ..) => (
            "slice",
            vec![
                lower_operand(base, bindings, lowering),
                lower_operand(start, bindings, lowering),
                lower_operand(end, bindings, lowering),
            ],
        ),
        Expr::SliceView(id, field, start, end, ..) => (
            "slice_view",
            vec![
                string_base_operand(*id, field),
                lower_operand(start, bindings, lowering),
                lower_operand(end, bindings, lowering),
            ],
        ),
        Expr::Tokens(id, field, sep, ..) => (
            "tokens",
            vec![
                string_base_operand(*id, field),
                lower_operand(sep, bindings, lowering),
            ],
        ),
        Expr::ToF64(e, ..) => ("to_f64", vec![lower_operand(e, bindings, lowering)]),
        Expr::ToI64(e, ..) => ("to_i64", vec![lower_operand(e, bindings, lowering)]),
        Expr::FloatToString(e, ..) => (
            "float_to_string",
            vec![lower_operand(e, bindings, lowering)],
        ),
        Expr::StrEq(a, b, negated) => (
            if *negated { "str_ne" } else { "str_eq" },
            vec![
                lower_operand(a, bindings, lowering),
                lower_operand(b, bindings, lowering),
            ],
        ),
        Expr::MapKeys(place, ..) => ("keys", vec![map_place_operand(place, bindings, lowering)]),
        Expr::MapValues(place, ..) => {
            ("values", vec![map_place_operand(place, bindings, lowering)])
        }
        // Native TCP (M4.4 first rung): the runtime owns the socket layer;
        // these intrinsics carry plain operands.
        Expr::TcpListen(port, ..) => ("tcp_listen", vec![lower_operand(port, bindings, lowering)]),
        Expr::TcpAccept(handle, ..) => (
            "tcp_accept",
            vec![lower_operand(handle, bindings, lowering)],
        ),
        Expr::TcpConnect(host, port, ..) => (
            "tcp_connect",
            vec![
                lower_operand(host, bindings, lowering),
                lower_operand(port, bindings, lowering),
            ],
        ),
        Expr::TlsConnect(host, port, ..) => (
            "tls_connect",
            vec![
                lower_operand(host, bindings, lowering),
                lower_operand(port, bindings, lowering),
            ],
        ),
        Expr::TlsSend(handle, data, ..) => (
            "tls_send",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(data, bindings, lowering),
            ],
        ),
        Expr::TlsRecv(handle, limit, ..) => (
            "tls_recv",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::TlsClose(handle, ..) => {
            ("tls_close", vec![lower_operand(handle, bindings, lowering)])
        }
        Expr::TcpSend(handle, data, ..) => (
            "tcp_send",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(data, bindings, lowering),
            ],
        ),
        Expr::TcpRecv(handle, limit, ..) => (
            "tcp_recv",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::TcpRecvExact(handle, limit, ..) => (
            "tcp_recv_exact",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::TcpRecvTimeout(handle, limit, wait, ..) => (
            "tcp_recv_timeout",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
                lower_operand(wait, bindings, lowering),
            ],
        ),
        Expr::TcpSetNonblocking(handle, on, ..) => (
            "tcp_set_nonblocking",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(on, bindings, lowering),
            ],
        ),
        Expr::TcpAcceptTimeout(handle, wait, ..) => (
            "tcp_accept_timeout",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(wait, bindings, lowering),
            ],
        ),
        Expr::TcpShutdownWrite(handle, ..) => (
            "tcp_shutdown_write",
            vec![lower_operand(handle, bindings, lowering)],
        ),
        Expr::UdpBind(port, ..) => ("udp_bind", vec![lower_operand(port, bindings, lowering)]),
        Expr::UdpPort(handle, ..) => ("udp_port", vec![lower_operand(handle, bindings, lowering)]),
        Expr::UdpSendTo(handle, host, port, text, ..) => (
            "udp_send_to",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(host, bindings, lowering),
                lower_operand(port, bindings, lowering),
                lower_operand(text, bindings, lowering),
            ],
        ),
        Expr::UdpRecvFrom(handle, limit, ..) => (
            "udp_recv_from",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::UdpRecvTimeout(handle, limit, wait, ..) => (
            "udp_recv_timeout",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
                lower_operand(wait, bindings, lowering),
            ],
        ),
        Expr::TcpWaitRead(handle, wait, ..) => (
            "tcp_wait_read",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(wait, bindings, lowering),
            ],
        ),
        Expr::TcpTryRecv(handle, limit, ..) => (
            "tcp_try_recv",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::TcpClose(handle, ..) => {
            ("tcp_close", vec![lower_operand(handle, bindings, lowering)])
        }
        Expr::TcpPort(handle, ..) => ("tcp_port", vec![lower_operand(handle, bindings, lowering)]),
        Expr::TcpRecvQueued(handle, ..) => (
            "tcp_recv_queued",
            vec![lower_operand(handle, bindings, lowering)],
        ),
        Expr::RunCommand(program, vid, ..) => (
            "run_command",
            vec![
                lower_operand(program, bindings, lowering),
                MirOperand::Place(MirPlace::Local(
                    *vid,
                    vector_type(lowering.ctx, Type::String, false),
                )),
            ],
        ),
        Expr::ToString(e, ..) | Expr::BoolToString(e, ..) => ("to_string", vec![lower_operand(e, bindings, lowering)]),
        Expr::Lines(e, ..) => ("lines", vec![lower_operand(e, bindings, lowering)]),
        Expr::CountLinesWith(text, pattern, ..) => (
            "count_lines_with",
            vec![
                lower_operand(text, bindings, lowering),
                lower_operand(pattern, bindings, lowering),
            ],
        ),
        Expr::TryReadFile(path, ..) => ("read_file", vec![lower_operand(path, bindings, lowering)]),
        Expr::TryReadLink(path, ..) => ("read_link", vec![lower_operand(path, bindings, lowering)]),
        Expr::TryRealPath(path, ..) => ("real_path", vec![lower_operand(path, bindings, lowering)]),
        Expr::TryListDir(path, ..) => ("list_dir", vec![lower_operand(path, bindings, lowering)]),
        Expr::PathExists(path, ..) => {
            ("path_exists", vec![lower_operand(path, bindings, lowering)])
        }
        Expr::PathIsDir(path, ..) => ("path_is_dir", vec![lower_operand(path, bindings, lowering)]),
        Expr::TryWriteFile(path, text, ..) => (
            "write_file",
            vec![
                lower_operand(path, bindings, lowering),
                lower_operand(text, bindings, lowering),
            ],
        ),
        Expr::ParseInt(text, ..) => ("parse_int", vec![lower_operand(text, bindings, lowering)]),
        Expr::ParseF64(text, ..) => ("parse_f64", vec![lower_operand(text, bindings, lowering)]),
        Expr::PathJoin(a, b, ..) => (
            "path_join",
            vec![
                lower_operand(a, bindings, lowering),
                lower_operand(b, bindings, lowering),
            ],
        ),
        Expr::PathName(path, ..) => ("path_name", vec![lower_operand(path, bindings, lowering)]),
        Expr::PathParent(path, ..) => {
            ("path_parent", vec![lower_operand(path, bindings, lowering)])
        }
        Expr::TryFileInfo(path, ..) => ("file_info", vec![lower_operand(path, bindings, lowering)]),
        Expr::TryCopyFile(a, b, ..) => (
            "copy_file",
            vec![
                lower_operand(a, bindings, lowering),
                lower_operand(b, bindings, lowering),
            ],
        ),
        Expr::TryRenamePath(a, b, ..) => (
            "rename_path",
            vec![
                lower_operand(a, bindings, lowering),
                lower_operand(b, bindings, lowering),
            ],
        ),
        Expr::TryRemoveFile(path, ..) => {
            ("remove_file", vec![lower_operand(path, bindings, lowering)])
        }
        Expr::TryRemoveDir(path, ..) => {
            ("remove_dir", vec![lower_operand(path, bindings, lowering)])
        }
        Expr::TryCreateDir(path, ..) => {
            ("create_dir", vec![lower_operand(path, bindings, lowering)])
        }
        Expr::TrySymlink(target, link, ..) => (
            "symlink",
            vec![
                lower_operand(target, bindings, lowering),
                lower_operand(link, bindings, lowering),
            ],
        ),
        Expr::SetCwd(path, ..) => ("set_cwd", vec![lower_operand(path, bindings, lowering)]),
        Expr::MapNew(..) => ("map_new", vec![]),
        Expr::MapGet(place, key, ..) => (
            "map_get",
            vec![
                map_place_operand(place, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::MapHas(place, key, ..) => (
            "map_has",
            vec![
                map_place_operand(place, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::MapRemove(place, key, ..) => (
            "map_remove",
            vec![
                map_place_operand(place, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::MapInc(place, key, value, ..) => (
            "map_inc",
            vec![
                map_place_operand(place, bindings, lowering),
                lower_operand(key, bindings, lowering),
                lower_operand(value, bindings, lowering),
            ],
        ),
        Expr::Utf8Len(e, ..) => ("utf8_len", vec![lower_operand(e, bindings, lowering)]),
        Expr::Utf8Prefix(e, n, ..) => (
            "utf8_prefix",
            vec![
                lower_operand(e, bindings, lowering),
                lower_operand(n, bindings, lowering),
            ],
        ),
        Expr::Trim(e, ..) => ("trim", vec![lower_operand(e, bindings, lowering)]),
        Expr::StartsWith(a, b, ..) => (
            "starts_with",
            vec![
                lower_operand(a, bindings, lowering),
                lower_operand(b, bindings, lowering),
            ],
        ),
        Expr::EndsWith(a, b, ..) => (
            "ends_with",
            vec![
                lower_operand(a, bindings, lowering),
                lower_operand(b, bindings, lowering),
            ],
        ),
        Expr::TryAppendFile(path, text, ..) => (
            "append_file",
            vec![
                lower_operand(path, bindings, lowering),
                lower_operand(text, bindings, lowering),
            ],
        ),
        Expr::Env(name, ..) => ("env", vec![lower_operand(name, bindings, lowering)]),
        Expr::JsonGet(src, key, ..) => (
            "json_get",
            vec![
                lower_operand(src, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::JsonInt(src, key, ..) => (
            "json_int",
            vec![
                lower_operand(src, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::JsonBool(src, key, ..) => (
            "json_bool",
            vec![
                lower_operand(src, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::JsonLen(src, key, ..) => (
            "json_len",
            vec![
                lower_operand(src, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::JsonHas(src, key, ..) => (
            "json_has",
            vec![
                lower_operand(src, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::Find(text, pattern, ..) => (
            "find",
            vec![
                lower_operand(text, bindings, lowering),
                lower_operand(pattern, bindings, lowering),
            ],
        ),
        Expr::ReadStdin(..) => ("read_stdin", vec![]),
        Expr::ReadLine(..) => ("read_stdin_line", vec![]),
        Expr::Cwd(..) => ("cwd", vec![]),
        Expr::StrVecNew(..) => ("strvec_new", vec![]),
        Expr::F64VecNew(..) => ("f64vec_new", vec![]),
        Expr::TermRawOn(..) => ("term_raw_on", vec![]),
        Expr::TermRawOff(..) => ("term_raw_off", vec![]),
        Expr::TermCols(..) => ("term_cols", Vec::new()),
        Expr::TermRows(..) => ("term_rows", Vec::new()),
        Expr::TermReadKey(timeout, ..) => (
            "term_read_key",
            vec![lower_operand(timeout, bindings, lowering)],
        ),
        Expr::ProcSpawn(command, ..) => (
            "proc_spawn",
            vec![lower_operand(command, bindings, lowering)],
        ),
        Expr::ProcSpawnPty(command, ..) => (
            "proc_spawn_pty",
            vec![lower_operand(command, bindings, lowering)],
        ),
        Expr::ProcPtyResize(handle, rows, cols, ..) => (
            "proc_pty_resize",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(rows, bindings, lowering),
                lower_operand(cols, bindings, lowering),
            ],
        ),
        Expr::ProcRead(handle, which, limit, ..) => (
            "proc_read",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(which, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::ProcWrite(handle, data, ..) => (
            "proc_write",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(data, bindings, lowering),
            ],
        ),
        Expr::ProcWait(handle, ..) => {
            ("proc_wait", vec![lower_operand(handle, bindings, lowering)])
        }
        Expr::ProcKill(handle, ..) => {
            ("proc_kill", vec![lower_operand(handle, bindings, lowering)])
        }
        Expr::ProcClose(handle, ..) => (
            "proc_close",
            vec![lower_operand(handle, bindings, lowering)],
        ),
        Expr::PluginOpen(path, ..) => {
            ("plugin_open", vec![lower_operand(path, bindings, lowering)])
        }
        Expr::PluginCall(handle, symbol, input, ..) => (
            "plugin_call",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(symbol, bindings, lowering),
                lower_operand(input, bindings, lowering),
            ],
        ),
        Expr::PluginClose(handle, ..) => (
            "plugin_close",
            vec![lower_operand(handle, bindings, lowering)],
        ),
        Expr::LockFile(path, exclusive, wait, ..) => (
            "lock_file",
            vec![
                lower_operand(path, bindings, lowering),
                lower_operand(exclusive, bindings, lowering),
                lower_operand(wait, bindings, lowering),
            ],
        ),
        Expr::UnlockFile(handle, ..) => (
            "unlock_file",
            vec![lower_operand(handle, bindings, lowering)],
        ),
        Expr::NowMs => ("now_ms", vec![]),
        Expr::NowS => ("now_s", vec![]),
        Expr::Neg(e, ..) => ("neg", vec![lower_operand(e, bindings, lowering)]),
        Expr::Not(e, ..) => ("not", vec![lower_operand(e, bindings, lowering)]),
        // The math calls are indexed into a name table; the printed name is
        // the source spelling, and the operands are the call's arguments.
        Expr::MathCall(index, args, ..) => {
            let mut operands: Vec<MirOperand> = args
                .iter()
                .map(|a| lower_operand(a, bindings, lowering))
                .collect();
            operands.insert(
                0,
                MirOperand::Str(Rc::from(MATH_FNS[*index as usize].0), 0, 0),
            );
            ("math", operands)
        }
        Expr::IntMathCall(kind, a, b, ..) => {
            // Integer math builtins (min/max/abs) on i64, distinct from the
            // f64 MathCall surface.
            let mut operands = vec![lower_operand(a, bindings, lowering)];
            if let Some(b) = b {
                operands.push(lower_operand(b, bindings, lowering));
            }
            (kind.name(), operands)
        }
        _ => ("expr", vec![]),
    }
}
