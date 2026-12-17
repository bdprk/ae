use super::*;

impl<'a> Parser<'a> {
    pub(super) fn lower_resolved_builtin_network(
        &mut self,
        name: &str,
        expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
        line: usize,
        column: usize,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        match name {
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
                    "json_get" => Expr::JsonGet(Box::new(doc), Box::new(path), ty, line, column),
                    "json_int" => Expr::JsonInt(Box::new(doc), Box::new(path), ty, line, column),
                    "json_bool" => {
                        Expr::JsonBool(Box::new(doc), Box::new(path), ty, line, column)
                    }
                    "json_len" => Expr::JsonLen(Box::new(doc), Box::new(path), ty, line, column),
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
    }
}
