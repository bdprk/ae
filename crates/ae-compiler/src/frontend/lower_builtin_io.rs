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
                _ => self.lower_resolved_builtin_system(name, expression, arguments, slots, line, column),
            }
        })()
    }
}

mod system;
