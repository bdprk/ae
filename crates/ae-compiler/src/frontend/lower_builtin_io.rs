//! Lowering module: builtin surface, the I/O, encoding, conversion,
//! JSON and math builtins (P1.4 parser split).
use super::*;

mod network;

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
            if !matches!(
                name,
                "utf8_len"
                    | "utf8_prefix"
                    | "count_lines_with"
                    | "run_command"
                    | "strvec_new"
                    | "f64vec_new"
                    | "lines"
                    | "join"
                    | "slice_view"
                    | "to_i64"
                    | "tcp_recv_queued"
                    | "tcp_listen"
                    | "tcp_accept"
                    | "tcp_close"
                    | "tcp_port"
                    | "tcp_connect"
                    | "tcp_send"
                    | "tls_connect"
                    | "tls_send"
                    | "tls_recv"
                    | "tls_close"
                    | "term_raw_on"
                    | "term_raw_off"
                    | "term_cols"
                    | "term_rows"
                    | "term_read_key"
                    | "proc_spawn"
                    | "proc_spawn_pty"
                    | "proc_pty_resize"
                    | "proc_read"
                    | "proc_write"
                    | "proc_wait"
                    | "proc_kill"
                    | "proc_close"
                    | "plugin_open"
                    | "plugin_call"
                    | "plugin_close"
                    | "lock_file"
                    | "unlock_file"
            ) {
                return self.lower_resolved_builtin_network(
                    name, expression, arguments, slots, line, column,
                );
            }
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
                    if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&vector) {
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
                    if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&vid) {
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
                    if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&vid) {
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
                _ => unreachable!("resolved builtin dispatch"),
            }
        })()
    }
}
