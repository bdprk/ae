//! Lowering module: builtin surface, the I/O, encoding, conversion,
//! JSON and math builtins (P1.4 parser split).
use super::*;

impl<'a> Parser<'a> {
    /// The I/O, encoding, conversion, JSON and math builtins. The name is
    /// known to be one of these when `lower_resolved_builtin` forwards it.
    pub(super) fn lower_resolved_builtin_surface(
        &mut self,
        name: &str,
        expression: &ae_syntax::expression::Expression,
        callee: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        (|| -> Result<(Expr, Type), ae_span::Diagnostic> {
            self.seek_scalar_offset(callee.range.start);
            let (line, column) = self.position();
            match name {
                "utf8_len" | "utf8_prefix" => {
                    let arity = if name == "utf8_len" { 1 } else { 2 };
                    self.expect_resolved_builtin_arity(expression, arguments, arity)?;
                    let (text, text_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(text_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a string or string view")));
                    }
                    if name == "utf8_len" {
                        self.seek_scalar_offset(expression.range.end);
                        return Ok((
                            Expr::Utf8Len(Box::new(text), line, column),
                            Type::Int(IntTy::I64),
                        ));
                    }
                    let (count, count_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if count_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("utf8_prefix expects an i64 character count"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::Utf8Prefix(Box::new(text), Box::new(count), line, column),
                        Type::String,
                    ))
                }
                "count_lines_with" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (text, text_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(text_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("count_lines_with expects a string or string view"));
                    }
                    let (pattern, pattern_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(pattern_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(
                            self.fail("count_lines_with expects a string or string view pattern")
                        );
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::CountLinesWith(Box::new(text), Box::new(pattern), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "run_command" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let ty = self.prelude_type("CommandResult");
                    let (program, program_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(program_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("run_command expects a string program name"));
                    }
                    let (arguments_value, arguments_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    let vector = match (&arguments_value, arguments_ty) {
                        (Expr::Variable(id, Type::Vector(vid), ..), Type::Vector(tid))
                            if *vid == tid && self.tables.ctx.vector_elem(tid) == Type::String =>
                        {
                            *id
                        }
                        _ => {
                            self.seek_scalar_offset(arguments[1].range.end);
                            return Err(self.fail(
                                "run_command expects a bare vec[string] variable for its arguments",
                            ));
                        }
                    };
                    if self.legacy_borrow.moved.contains(&vector) {
                        return Err(self.binding_label(
                            self.fail("cannot use a moved vector in run_command")
                                .with_code("E0102"),
                            vector,
                        ));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::RunCommand(Box::new(program), vector, ty, line, column),
                        ty,
                    ))
                }
                "strvec_new" | "f64vec_new" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    self.seek_scalar_offset(expression.range.end);
                    Ok(if name == "f64vec_new" {
                        let ty = Type::Vector(
                            self.tables
                                .ctx
                                .intern_vector_elem(Type::Float(FloatTy::F64)),
                        );
                        (Expr::F64VecNew(line, column), ty)
                    } else {
                        let ty = Type::Vector(self.tables.ctx.intern_vector_elem(Type::String));
                        (Expr::StrVecNew(line, column), ty)
                    })
                }
                "lines" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (text, text_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(text_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("lines expects a string or string view"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    let ty = Type::Vector(self.tables.ctx.intern_vector_elem(Type::String));
                    Ok((Expr::Lines(Box::new(text), line, column), ty))
                }
                "join" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    // join borrows a bare string-vector variable — owned, or
                    // a `&vec[string]` parameter forwarding its pointer.
                    let (parts, parts_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    let (vid, by_ref) = match (&parts, parts_ty) {
                        (Expr::Variable(id, Type::Vector(vid), ..), Type::Vector(tid))
                            if *vid == tid && self.tables.ctx.vector_elem(tid) == Type::String =>
                        {
                            (*id, false)
                        }
                        (Expr::Variable(id, Type::VectorRef(vid), ..), Type::VectorRef(tid))
                            if *vid == tid && self.tables.ctx.vector_elem(tid) == Type::String =>
                        {
                            (*id, true)
                        }
                        _ => {
                            self.seek_scalar_offset(arguments[0].range.end);
                            return Err(self.fail("join expects a bare vec[string] variable or a &vec[string] parameter"));
                        }
                    };
                    if self.legacy_borrow.moved.contains(&vid) {
                        return Err(self.binding_label(
                            self.fail("cannot use a moved vector in join")
                                .with_code("E0102"),
                            vid,
                        ));
                    }
                    let (sep, sep_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(sep_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("join expects a string or string view separator"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::Join(vid, Box::new(sep), by_ref, line, column),
                        Type::String,
                    ))
                }
                "slice_view" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 3)?;
                    let (base, base_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    // The view borrows its base: a bare string variable, or a
                    // string field of a struct *variable* (the whole variable
                    // is what the borrow protects — ADR-52). Mirrors the typed
                    // route's checks and messages.
                    let (vid, field) = match (&base, base_ty) {
                        (Expr::Variable(id, Type::String, ..), Type::String) => (*id, None),
                        (Expr::Field(inner, fname, Type::String), Type::String) => match **inner {
                            Expr::Variable(id, Type::Struct(_), ..) => (id, Some(fname.clone())),
                            _ => {
                                self.seek_scalar_offset(arguments[0].range.end);
                                return Err(self.fail("slice_view can follow a string field only on a struct variable, not on a nested expression"));
                            }
                        },
                        _ => {
                            self.seek_scalar_offset(arguments[0].range.end);
                            return Err(self.fail("slice_view expects a string variable or a string field of a struct variable (views borrow their base)"));
                        }
                    };
                    if self.legacy_borrow.moved.contains(&vid) {
                        return Err(self.binding_label(
                            self.fail("cannot use a moved string in slice_view")
                                .with_code("E0102"),
                            vid,
                        ));
                    }
                    let (start, start_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if start_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("slice_view start must be i64"));
                    }
                    let (end, end_ty) = self.lower_scalar_body_expression(&arguments[2], slots)?;
                    if end_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[2].range.end);
                        return Err(self.fail("slice_view end must be i64"));
                    }
                    let depth = self.bindings.scopes.len();
                    if !self
                        .legacy_borrow
                        .borrows
                        .iter()
                        .any(|&(id, _, _)| id == vid)
                    {
                        self.legacy_borrow
                            .borrows
                            .push((vid, depth, BorrowKind::View));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::SliceView(vid, field, Box::new(start), Box::new(end), line, column),
                        Type::StrView,
                    ))
                }
                "to_i64" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (value, actual) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if actual != Type::Float(FloatTy::F64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("to_i64 expects an f64"));
                    }
                    let ty = self.prelude_type("IntResult");
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::ToI64(Box::new(value), ty, line, column), ty))
                }
                // Native TCP (M4.4 first rung): opaque i64 socket handles.
                // The calls block; failure traps with the call's position.
                // `tcp_send`/`tcp_connect` accept an owned string or a view
                // (the runtime only reads the bytes), and `tcp_recv` returns
                // an owned string (empty when the peer closed).
                // Bytes currently readable in the socket's receive queue
                // (FIONREAD): the backpressure bound's language-visible half.
                "tcp_recv_queued" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (arg, arg_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if arg_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tcp_recv_queued expects an i64 handle"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TcpRecvQueued(Box::new(arg), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "tcp_listen" | "tcp_accept" | "tcp_close" | "tcp_port" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (arg, arg_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if arg_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects an i64")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    let value = match name {
                        "tcp_listen" => Expr::TcpListen(Box::new(arg), line, column),
                        "tcp_accept" => Expr::TcpAccept(Box::new(arg), line, column),
                        "tcp_close" => Expr::TcpClose(Box::new(arg), line, column),
                        _ => Expr::TcpPort(Box::new(arg), line, column),
                    };
                    Ok((value, Type::Int(IntTy::I64)))
                }
                "tcp_connect" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (host, host_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(host_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tcp_connect expects a host string"));
                    }
                    let (port, port_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if port_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("tcp_connect expects an i64 port"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TcpConnect(Box::new(host), Box::new(port), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "tcp_send" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tcp_send expects an i64 handle"));
                    }
                    let (data, data_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(data_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("tcp_send expects a string or string view"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TcpSend(Box::new(handle), Box::new(data), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "tls_connect" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (host, host_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(host_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tls_connect expects a string host"));
                    }
                    let (port, port_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if port_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("tls_connect expects an i64 port"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TlsConnect(Box::new(host), Box::new(port), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "tls_send" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tls_send expects an i64 handle"));
                    }
                    let (data, data_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(data_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("tls_send expects a string or string view"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TlsSend(Box::new(handle), Box::new(data), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "tls_recv" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tls_recv expects an i64 handle"));
                    }
                    let (limit, limit_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if limit_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("tls_recv expects an i64 limit"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TlsRecv(Box::new(handle), Box::new(limit), line, column),
                        Type::String,
                    ))
                }
                "tls_close" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tls_close expects an i64 handle"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TlsClose(Box::new(handle), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "term_raw_on" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::TermRawOn(line, column), Type::Int(IntTy::I64)))
                }
                "term_raw_off" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::TermRawOff(line, column), Type::Int(IntTy::I64)))
                }
                "term_cols" | "term_rows" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    self.seek_scalar_offset(expression.range.end);
                    let value = if name == "term_cols" {
                        Expr::TermCols(line, column)
                    } else {
                        Expr::TermRows(line, column)
                    };
                    Ok((value, Type::Int(IntTy::I64)))
                }
                "term_read_key" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (timeout, timeout_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if timeout_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(
                            self.fail("term_read_key expects an i64 timeout in milliseconds")
                        );
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TermReadKey(Box::new(timeout), line, column),
                        Type::String,
                    ))
                }
                "proc_spawn" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (command, command_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(command_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("proc_spawn expects a string command"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::ProcSpawn(Box::new(command), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "proc_spawn_pty" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (command, command_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(command_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("proc_spawn_pty expects a string command"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::ProcSpawnPty(Box::new(command), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "proc_pty_resize" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 3)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("proc_pty_resize expects an i64 handle"));
                    }
                    let (rows, rows_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if rows_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("proc_pty_resize expects i64 rows"));
                    }
                    let (cols, cols_ty) =
                        self.lower_scalar_body_expression(&arguments[2], slots)?;
                    if cols_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[2].range.end);
                        return Err(self.fail("proc_pty_resize expects i64 columns"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::ProcPtyResize(
                            Box::new(handle),
                            Box::new(rows),
                            Box::new(cols),
                            line,
                            column,
                        ),
                        Type::Int(IntTy::I64),
                    ))
                }
                "proc_read" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 3)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("proc_read expects an i64 handle"));
                    }
                    let (which, which_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if which_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("proc_read expects 1 (stdout) or 2 (stderr)"));
                    }
                    let (limit, limit_ty) =
                        self.lower_scalar_body_expression(&arguments[2], slots)?;
                    if limit_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[2].range.end);
                        return Err(self.fail("proc_read expects an i64 limit"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::ProcRead(
                            Box::new(handle),
                            Box::new(which),
                            Box::new(limit),
                            line,
                            column,
                        ),
                        Type::String,
                    ))
                }
                "proc_write" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("proc_write expects an i64 handle"));
                    }
                    let (data, data_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(data_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("proc_write expects a string or string view"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::ProcWrite(Box::new(handle), Box::new(data), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "proc_wait" | "proc_kill" | "proc_close" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects an i64 handle")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    let value = if name == "proc_wait" {
                        Expr::ProcWait(Box::new(handle), line, column)
                    } else if name == "proc_kill" {
                        Expr::ProcKill(Box::new(handle), line, column)
                    } else {
                        Expr::ProcClose(Box::new(handle), line, column)
                    };
                    Ok((value, Type::Int(IntTy::I64)))
                }
                "plugin_open" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (path, path_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("plugin_open expects a string path"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::PluginOpen(Box::new(path), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "plugin_call" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 3)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("plugin_call expects an i64 handle"));
                    }
                    let (symbol, symbol_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(symbol_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("plugin_call expects a string export name"));
                    }
                    let (input, input_ty) =
                        self.lower_scalar_body_expression(&arguments[2], slots)?;
                    if !matches!(input_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[2].range.end);
                        return Err(self.fail("plugin_call expects a string input"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::PluginCall(
                            Box::new(handle),
                            Box::new(symbol),
                            Box::new(input),
                            line,
                            column,
                        ),
                        Type::String,
                    ))
                }
                "plugin_close" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("plugin_close expects an i64 handle"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::PluginClose(Box::new(handle), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "lock_file" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 3)?;
                    let (path, path_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("lock_file expects a string path"));
                    }
                    let (exclusive, exclusive_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if exclusive_ty != Type::Bool {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("lock_file expects a bool 'exclusive'"));
                    }
                    let (wait, wait_ty) =
                        self.lower_scalar_body_expression(&arguments[2], slots)?;
                    if wait_ty != Type::Bool {
                        self.seek_scalar_offset(arguments[2].range.end);
                        return Err(self.fail("lock_file expects a bool 'wait'"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::LockFile(
                            Box::new(path),
                            Box::new(exclusive),
                            Box::new(wait),
                            line,
                            column,
                        ),
                        Type::Int(IntTy::I64),
                    ))
                }
                "unlock_file" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("unlock_file expects an i64 handle"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::UnlockFile(Box::new(handle), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "tcp_recv" | "tcp_recv_exact" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tcp_recv expects an i64 handle"));
                    }
                    let (limit, limit_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if limit_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("tcp_recv expects an i64 limit"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    let value = if name == "tcp_recv_exact" {
                        Expr::TcpRecvExact(Box::new(handle), Box::new(limit), line, column)
                    } else {
                        Expr::TcpRecv(Box::new(handle), Box::new(limit), line, column)
                    };
                    Ok((value, Type::String))
                }
                // UDP datagrams: bind loopback, send to a host/port, and
                // receive one datagram (blocking; an empty datagram is legal,
                // so there is no EOF value).
                "udp_bind" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (port, port_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if port_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("udp_bind expects an i64 port"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::UdpBind(Box::new(port), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "udp_port" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("udp_port expects an i64 handle"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::UdpPort(Box::new(handle), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "udp_send_to" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 4)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("udp_send_to expects an i64 handle"));
                    }
                    let (host, host_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(host_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("udp_send_to expects a host string"));
                    }
                    let (port, port_ty) =
                        self.lower_scalar_body_expression(&arguments[2], slots)?;
                    if port_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[2].range.end);
                        return Err(self.fail("udp_send_to expects an i64 port"));
                    }
                    let (text, text_ty) =
                        self.lower_scalar_body_expression(&arguments[3], slots)?;
                    if !matches!(text_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[3].range.end);
                        return Err(self.fail("udp_send_to expects a string or string view"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::UdpSendTo(
                            Box::new(handle),
                            Box::new(host),
                            Box::new(port),
                            Box::new(text),
                            line,
                            column,
                        ),
                        Type::Int(IntTy::I64),
                    ))
                }
                "udp_recv_from" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("udp_recv_from expects an i64 handle"));
                    }
                    let (limit, limit_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if limit_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("udp_recv_from expects an i64 limit"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::UdpRecvFrom(Box::new(handle), Box::new(limit), line, column),
                        Type::String,
                    ))
                }
                // A datagram receive with a deadline: Ok(data) or
                // Err("timed out"); the timeout applies to this call only.
                "udp_recv_timeout" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 3)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("udp_recv_timeout expects an i64 handle"));
                    }
                    let (limit, limit_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if limit_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("udp_recv_timeout expects an i64 limit"));
                    }
                    let (wait, wait_ty) =
                        self.lower_scalar_body_expression(&arguments[2], slots)?;
                    if wait_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[2].range.end);
                        return Err(
                            self.fail("udp_recv_timeout expects an i64 millisecond deadline")
                        );
                    }
                    let ty = self.prelude_type("ReadResult");
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::UdpRecvTimeout(
                            Box::new(handle),
                            Box::new(limit),
                            Box::new(wait),
                            ty,
                            line,
                            column,
                        ),
                        ty,
                    ))
                }
                // Half-close: stop sending while the peer may still reply.
                "tcp_shutdown_write" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tcp_shutdown_write expects an i64 handle"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TcpShutdownWrite(Box::new(handle), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                // A server-side deadline: IntResult::Ok(handle) when a
                // connection arrived inside the budget, Err("timed out")
                // when it did not. Only this call is bounded.
                "tcp_accept_timeout" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tcp_accept_timeout expects an i64 handle"));
                    }
                    let (wait, wait_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if wait_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(
                            self.fail("tcp_accept_timeout expects an i64 millisecond deadline")
                        );
                    }
                    let ty = self.prelude_type("IntResult");
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TcpAcceptTimeout(Box::new(handle), Box::new(wait), ty, line, column),
                        ty,
                    ))
                }
                // Non-blocking mode and readiness (M4.4.02 application
                // surface): set the socket nonblocking, wait for readability
                // with a millisecond budget, and try one nonblocking receive
                // (Err("would block") when nothing is queued, Ok("") at EOF).
                "tcp_set_nonblocking" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tcp_set_nonblocking expects an i64 handle"));
                    }
                    let (on, on_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if on_ty != Type::Bool {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("tcp_set_nonblocking expects a bool"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TcpSetNonblocking(Box::new(handle), Box::new(on), line, column),
                        Type::Int(IntTy::I64),
                    ))
                }
                "tcp_wait_read" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tcp_wait_read expects an i64 handle"));
                    }
                    let (wait, wait_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if wait_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("tcp_wait_read expects an i64 millisecond budget"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TcpWaitRead(Box::new(handle), Box::new(wait), line, column),
                        Type::Bool,
                    ))
                }
                "tcp_try_recv" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tcp_try_recv expects an i64 handle"));
                    }
                    let (limit, limit_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if limit_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("tcp_try_recv expects an i64 limit"));
                    }
                    let ty = self.prelude_type("ReadResult");
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TcpTryRecv(Box::new(handle), Box::new(limit), ty, line, column),
                        ty,
                    ))
                }
                // A receive with a deadline: Ok(data) (empty = EOF) or
                // Err("timed out"); the timeout applies to this call only.
                "tcp_recv_timeout" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 3)?;
                    let (handle, handle_ty) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("tcp_recv_timeout expects an i64 handle"));
                    }
                    let (limit, limit_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if limit_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("tcp_recv_timeout expects an i64 limit"));
                    }
                    let (wait, wait_ty) =
                        self.lower_scalar_body_expression(&arguments[2], slots)?;
                    if wait_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[2].range.end);
                        return Err(
                            self.fail("tcp_recv_timeout expects an i64 millisecond deadline")
                        );
                    }
                    let ty = self.prelude_type("ReadResult");
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::TcpRecvTimeout(
                            Box::new(handle),
                            Box::new(limit),
                            Box::new(wait),
                            ty,
                            line,
                            column,
                        ),
                        ty,
                    ))
                }
                "parse_int" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (value, actual) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(actual, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("parse_int expects a string or string view"));
                    }
                    let ty = self.prelude_type("IntResult");
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::ParseInt(Box::new(value), ty, line, column), ty))
                }
                "parse_f64" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (value, actual) =
                        self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(actual, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("parse_f64 expects a string or string view"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::ParseF64(Box::new(value), line, column),
                        Type::Float(FloatTy::F64),
                    ))
                }
                "find" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (doc, doc_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(doc_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("find expects a string to search in"));
                    }
                    let (needle, needle_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(needle_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("find expects a string to search for"));
                    }
                    let ty = self.prelude_type("IntResult");
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::Find(Box::new(doc), Box::new(needle), ty, line, column),
                        ty,
                    ))
                }
                "json_get" | "json_int" | "json_bool" | "json_len" | "json_has" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (doc, doc_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if !matches!(doc_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a JSON document string")));
                    }
                    let (path, path_ty) =
                        self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if !matches!(path_ty, Type::String | Type::StrView) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail(&format!("{name} expects a string path")));
                    }
                    let ty = match name {
                        "json_get" => self.prelude_type("ReadResult"),
                        "json_has" => Type::Bool,
                        "json_bool" => self.prelude_type("BoolResult"),
                        _ => self.prelude_type("IntResult"),
                    };
                    let value = match name {
                        "json_get" => {
                            Expr::JsonGet(Box::new(doc), Box::new(path), ty, line, column)
                        }
                        "json_int" => {
                            Expr::JsonInt(Box::new(doc), Box::new(path), ty, line, column)
                        }
                        "json_bool" => {
                            Expr::JsonBool(Box::new(doc), Box::new(path), ty, line, column)
                        }
                        "json_len" => {
                            Expr::JsonLen(Box::new(doc), Box::new(path), ty, line, column)
                        }
                        _ => Expr::JsonHas(Box::new(doc), Box::new(path), line, column),
                    };
                    self.seek_scalar_offset(expression.range.end);
                    Ok((value, ty))
                }
                _ => {
                    // Integer math builtins (min/max/abs) on i64, distinct from
                    // the f64 MathCall surface: the i64 forms have no libm
                    // dependency.
                    if matches!(name, "abs" | "min" | "max") {
                        let arity = match name {
                            "abs" => 1,
                            _ => 2,
                        };
                        if arguments.len() == arity {
                            let mut args = Vec::with_capacity(arity);
                            let mut all_int = true;
                            for argument in arguments {
                                self.seek_scalar_offset(argument.range.start);
                                let (value, ty) =
                                    self.lower_scalar_body_expression(argument, slots)?;
                                if ty != Type::Int(IntTy::I64) {
                                    all_int = false;
                                    break;
                                }
                                args.push(value);
                            }
                            if all_int {
                                let kind = match name {
                                    "abs" => IntMathKind::Abs,
                                    "min" => IntMathKind::Min,
                                    _ => IntMathKind::Max,
                                };
                                let value = if kind == IntMathKind::Abs {
                                    let arg = args.pop().unwrap();
                                    Expr::IntMathCall(kind, Box::new(arg), None, line, column)
                                } else {
                                    let b = args.pop().unwrap();
                                    let a = args.pop().unwrap();
                                    Expr::IntMathCall(
                                        kind,
                                        Box::new(a),
                                        Some(Box::new(b)),
                                        line,
                                        column,
                                    )
                                };
                                self.seek_scalar_offset(expression.range.end);
                                return Ok((value, Type::Int(IntTy::I64)));
                            }
                        }
                    }
                    // A math builtin: fixed arity, every argument already f64.
                    let Some((index, _, arity)) =
                        MATH_FNS
                            .iter()
                            .enumerate()
                            .find_map(|(index, (math, _, arity))| {
                                (*math == name).then_some((index, *math, *arity))
                            })
                    else {
                        unreachable!("resolved builtin dispatch");
                    };
                    if arguments.len() < arity {
                        self.seek_scalar_offset(expression.range.end);
                        self.cursor.pos = self.cursor.pos.saturating_sub(1);
                        return Err(self.fail(&format!("{name} expects {arity} f64 argument(s)")));
                    }
                    if arguments.len() > arity {
                        self.seek_scalar_offset(arguments[arity - 1].range.end);
                        return Err(self.fail(&format!("{name} takes {arity} argument(s)")));
                    }
                    let mut values = Vec::with_capacity(arity);
                    for argument in arguments {
                        self.seek_scalar_offset(argument.range.start);
                        let (value, ty) = self.lower_scalar_body_expression(argument, slots)?;
                        if ty != Type::Float(FloatTy::F64) {
                            self.seek_scalar_offset(argument.range.end);
                            return Err(self.fail(&format!("{name} expects an f64 argument; convert integers explicitly with to_f64")));
                        }
                        values.push(value);
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((
                        Expr::MathCall(index as u8, values, line, column),
                        Type::Float(FloatTy::F64),
                    ))
                }
            }
        })()
    }
}
