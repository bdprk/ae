use crate::frontend::*;

impl<'a> Parser<'a> {
    pub(super) fn try_lower_builtin_concurrency(
        &mut self,
        name: &str,
        expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
        line: usize,
        column: usize,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        let result: Result<(Expr, Type), ae_span::Diagnostic> = match name {
                "cell_new" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (seed, seed_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if seed_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("cell_new expects an i64 seed"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::AtomicNew(Box::new(seed)), Type::Atomic))
                }
                "cell_load" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (handle, handle_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Atomic {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("cell_load expects an atomic handle").with_code("E0601"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::AtomicLoad(Box::new(handle)), Type::Int(IntTy::I64)))
                }
                "cell_add" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (handle, handle_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Atomic {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("cell_add expects an atomic handle").with_code("E0601"));
                    }
                    let (value, value_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if value_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("cell_add expects an i64 delta"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::AtomicAdd(Box::new(handle), Box::new(value)), Type::Int(IntTy::I64)))
                }
                "cell_cas" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 3)?;
                    let (handle, handle_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Atomic {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("cell_cas expects an atomic handle").with_code("E0601"));
                    }
                    let (expect, expect_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if expect_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("cell_cas expects an i64 expected value"));
                    }
                    let (new, new_ty) = self.lower_scalar_body_expression(&arguments[2], slots)?;
                    if new_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[2].range.end);
                        return Err(self.fail("cell_cas expects an i64 new value"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::AtomicCas(Box::new(handle), Box::new(expect), Box::new(new)), Type::Bool))
                }
                "shared_new" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (value, value_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if matches!(value_ty, Type::Shared(_)) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("shared_new cannot wrap another shared handle (no handle towers)").with_code("E0601"));
                    }
                    if !matches!(value_ty, Type::Int(IntTy::I64) | Type::Bool | Type::Float(FloatTy::F64) | Type::Atomic) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("shared_new in v1 expects a copy-semantics value (i64, bool, f64, or atomic)").with_code("E0601"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    let sid = self.tables.ctx.intern_shared(value_ty);
                    Ok((Expr::SharedNew(Box::new(value), sid), Type::Shared(sid)))
                }
                "shared_get" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (handle, handle_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    let sid = match handle_ty {
                        Type::Shared(sid) => sid,
                        _ => {
                            self.seek_scalar_offset(arguments[0].range.end);
                            return Err(self.fail("shared_get expects a shared handle").with_code("E0601"));
                        }
                    };
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::SharedGet(Box::new(handle), sid), self.tables.ctx.shared_types_get(sid)))
                }
                "mutex_new" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::MutexNew, Type::Mutex))
                }
                "mutex_lock" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (handle, handle_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Mutex {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("mutex_lock expects a mutex handle").with_code("E0601"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::MutexLock(Box::new(handle)), Type::Guard))
                }
                "chan_new" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (capacity, capacity_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if capacity_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("chan_new expects an i64 capacity"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::ChanNew(Box::new(capacity)), Type::Chan))
                }
                "chan_send" | "chan_try_send" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (channel, channel_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if channel_ty != Type::Chan {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail(&format!("{name} expects a chan handle")).with_code("E0601"));
                    }
                    let (value, value_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if value_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail(&format!("{name} expects an i64 value")));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok(if name == "chan_send" {
                        (Expr::ChanSend(Box::new(channel), Box::new(value)), Type::Bool)
                    } else {
                        (Expr::ChanTrySend(Box::new(channel), Box::new(value)), Type::Bool)
                    })
                }
                "chan_recv" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (channel, channel_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if channel_ty != Type::Chan {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("chan_recv expects a chan handle").with_code("E0601"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::ChanRecv(Box::new(channel)), Type::Int(IntTy::I64)))
                }
                "chan_select" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 2)?;
                    let (first, first_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if first_ty != Type::Chan {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("chan_select expects chan handles").with_code("E0601"));
                    }
                    let (second, second_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                    if second_ty != Type::Chan {
                        self.seek_scalar_offset(arguments[1].range.end);
                        return Err(self.fail("chan_select expects chan handles").with_code("E0601"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::ChanSelect(Box::new(first), Box::new(second)), Type::Int(IntTy::I64)))
                }
                "exec_new" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::ExecNew, Type::Exec))
                }
                "exec_run" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (handle, handle_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Exec {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("exec_run expects an exec handle").with_code("E0601"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::ExecRun(Box::new(handle)), Type::Int(IntTy::I64)))
                }
                "scope_new" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 0)?;
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::ScopeNew, Type::TaskScope))
                }
                "pool_new" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (workers, workers_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if workers_ty != Type::Int(IntTy::I64) {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("pool_new expects an i64 worker count"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::PoolNew(Box::new(workers)), Type::Pool))
                }
                "pool_join" => {
                    self.expect_resolved_builtin_arity(expression, arguments, 1)?;
                    let (handle, handle_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                    if handle_ty != Type::Pool {
                        self.seek_scalar_offset(arguments[0].range.end);
                        return Err(self.fail("pool_join expects a pool handle").with_code("E0601"));
                    }
                    self.seek_scalar_offset(expression.range.end);
                    Ok((Expr::PoolJoin(Box::new(handle)), Type::Int(IntTy::I64)))
                }
                "c_size_of" | "c_align_of" | "c_offset_of" => {
                    // Only the bracketed form exists; the bracket path is
                    // intercepted before this arm, so a plain call lands here.
                    Err(self.fail(&format!("{name} is a layout query; write {name}[Type](..)")))
                }
                "spawn" => {
                    // Cursor after the name: the typed spawn helper parses the
                    // callable, moves its captures, and interns the thread.
                    self.cursor.pos += 1;
                    let (value, ty) = self.spawn_expr_with(line, column, arguments.first(), slots)?;
                    self.seek_scalar_offset(expression.range.end);
                    Ok((value, ty))
                }
                "wait" => {
                    let Some(handle) = arguments.first() else {
                        self.seek_scalar_offset(expression.range.end);
                        self.cursor.pos = self.cursor.pos.saturating_sub(1);
                        return Err(self.fail("expected expression").with_code("E0011"));
                    };
                    let (value, handle_ty) = self.lower_scalar_body_expression(handle, slots)?;
                    // `wait` consumes the handle: the typed reader parsed it
                    // with the moving flag, so the same slot bookkeeping
                    // applies here.
                    if self.is_owned(handle_ty)
                        && let Expr::Variable(slot, ..) = &value {
                            self.check_variable_move(*slot)?;
                            self.legacy_borrow.moved.insert(*slot);
                        }
                    self.seek_scalar_offset(expression.range.end);
                    let Type::Thread(tid) = handle_ty else {
                        return Err(self.fail("wait expects a thread handle").with_code("E0601"));
                    };
                    let ret = self.tables.generics.threads[tid];
                    Ok((Expr::Wait(Box::new(value), ret, line, column), ret))
                }
            _ => return Ok(None),
        };
        Ok(Some(result?))
    }
}
