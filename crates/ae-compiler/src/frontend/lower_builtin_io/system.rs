use super::*;

impl<'a> Parser<'a> {
    pub(super) fn lower_resolved_builtin_system(
        &mut self,
        name: &str,
        expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_hir::DefId, (usize, Type)>,
        line: usize,
        column: usize,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        let runtime = |op, args, ty| (Expr::RuntimeCall(op, args, ty, line, column), ty);
        match name {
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
                Ok(runtime("tcp_recv_queued", vec![arg], Type::Int(IntTy::I64)))
            }
            "tcp_listen" | "tcp_accept" | "tcp_close" | "tcp_port" => {
                self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                let (arg, arg_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                if arg_ty != Type::Int(IntTy::I64) {
                    self.seek_scalar_offset(arguments[0].range.end);
                    return Err(self.fail(&format!("{name} expects an i64")));
                }
                self.seek_scalar_offset(expression.range.end);
                let op = match name {
                    "tcp_listen" => "tcp_listen",
                    "tcp_accept" => "tcp_accept",
                    "tcp_close" => "tcp_close",
                    _ => "tcp_port",
                };
                Ok(runtime(op, vec![arg], Type::Int(IntTy::I64)))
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
                Ok(runtime("tcp_connect", vec![host, port], Type::Int(IntTy::I64)))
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
                Ok(runtime("tcp_send", vec![handle, data], Type::Int(IntTy::I64)))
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
                Ok(runtime("tls_connect", vec![host, port], Type::Int(IntTy::I64)))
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
                Ok(runtime("tls_send", vec![handle, data], Type::Int(IntTy::I64)))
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
                Ok(runtime("tls_recv", vec![handle, limit], Type::String))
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
                Ok(runtime("tls_close", vec![handle], Type::Int(IntTy::I64)))
            }
            "term_raw_on" | "term_raw_off" | "term_cols" | "term_rows" => {
                self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                self.seek_scalar_offset(expression.range.end);
                let op = match name {
                    "term_raw_on" => "term_raw_on",
                    "term_raw_off" => "term_raw_off",
                    "term_cols" => "term_cols",
                    _ => "term_rows",
                };
                Ok(runtime(op, vec![], Type::Int(IntTy::I64)))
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
                Ok(runtime("term_read_key", vec![timeout], Type::String))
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
                Ok(runtime("proc_spawn", vec![command], Type::Int(IntTy::I64)))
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
                Ok(runtime("proc_spawn_pty", vec![command], Type::Int(IntTy::I64)))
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
                Ok(runtime("proc_pty_resize", vec![handle, rows, cols], Type::Int(IntTy::I64)))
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
                Ok(runtime("proc_read", vec![handle, which, limit], Type::String))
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
                Ok(runtime("proc_write", vec![handle, data], Type::Int(IntTy::I64)))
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
                let op = match name {
                    "proc_wait" => "proc_wait",
                    "proc_kill" => "proc_kill",
                    _ => "proc_close",
                };
                Ok(runtime(op, vec![handle], Type::Int(IntTy::I64)))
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
                Ok(runtime("plugin_open", vec![path], Type::Int(IntTy::I64)))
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
                Ok(runtime("plugin_call", vec![handle, symbol, input], Type::String))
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
                Ok(runtime("plugin_close", vec![handle], Type::Int(IntTy::I64)))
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
                Ok(runtime("lock_file", vec![path, exclusive, wait], Type::Int(IntTy::I64)))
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
                Ok(runtime("unlock_file", vec![handle], Type::Int(IntTy::I64)))
            }
            _ => unreachable!("resolved builtin dispatch"),
        }
    }
}
