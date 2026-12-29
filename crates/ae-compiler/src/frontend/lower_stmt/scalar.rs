use super::*;

impl<'a> Parser<'a> {
    pub(in crate::frontend) fn lower_scalar_statement(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        slots: &mut HashMap<ae_hir::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        use ae_syntax::statement::StatementKind;
        let lowered = match &statement.kind {
            StatementKind::If {
                condition,
                then_body,
                else_body,
            } => self.lower_if_statement(condition, then_body, else_body, slots)?,
            StatementKind::While { condition, body } => {
                self.lower_while_statement(statement, condition, body, slots)?
            }
            StatementKind::Defer(body) => {
                self.seek_scalar_offset(statement.range.start);
                self.cursor.pos += 1;
                let moved = self.legacy_borrow.moved.clone();
                let partial = self.legacy_borrow.partial_moves.clone();
                let inner = self.lower_scalar_statements(body, slots)?;
                self.legacy_borrow.moved = moved;
                self.legacy_borrow.partial_moves = partial;
                if escapes_cleanup(&inner, false) {
                    return Err(self.error_at(statement.range.start, "control flow cannot leave a defer block"));
                }
                Statement::Defer(inner)
            }
            StatementKind::Unsafe(body) => self.lower_unsafe_statement(statement, body, slots)?,
            _ => return self.lower_leaf_statement(statement, slots),
        };
        self.seek_scalar_offset(statement.range.end);
        Ok(lowered)
    }

    fn lower_leaf_statement(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        slots: &mut HashMap<ae_hir::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        use ae_syntax::statement::StatementKind;
        let lowered = match &statement.kind {
            StatementKind::Binding {
                name,
                name_range,
                mutable,
                ty: annotation_range,
                initializer,
            } => self.lower_binding_statement(
                name,
                name_range,
                *mutable,
                annotation_range,
                initializer,
                slots,
            )?,
            StatementKind::Assign {
                target,
                operator,
                value,
            } => {
                let stmt = self.lower_assign_statement(statement, target, operator, value, slots)?;
                if matches!(
                    target.kind,
                    ae_syntax::expression::ExpressionKind::Field { .. }
                        | ae_syntax::expression::ExpressionKind::Index { .. }
                ) {
                    return Ok(stmt);
                }
                stmt
            }
            StatementKind::PointerStore {
                pointer,
                pointer_range,
                value,
            } => self.lower_pointer_store_statement(statement, pointer, pointer_range, value, slots)?,
            StatementKind::Print(argument) => {
                // A literal prints as `Printed::Text`, the same statement
                // the typed route emits for it (byte parity).
                if let ae_syntax::expression::ExpressionKind::Atom(Kind::Text(text)) =
                    &argument.kind
                {
                    self.seek_scalar_offset(statement.range.end);
                    return Ok(Statement::Print(Printed::Text(text.clone())));
                }
                let (value, ty) = self.lower_scalar_body_expression(argument, slots)?;
                if !matches!(
                    ty,
                    Type::Int(_)
                        | Type::Bool
                        | Type::Float(_)
                        | Type::Char
                        | Type::String
                        | Type::StrView
                ) {
                    self.seek_scalar_offset(argument.range.end);
                    return Err(self
                        .fail(&format!("cannot print a value of type {}", ty.name(self.tables.ctx)))
                        .with_code("E0206"));
                }
                Statement::Print(Printed::Expr(value))
            }
            StatementKind::Assert(argument) => {
                self.seek_scalar_offset(statement.range.start);
                let (line, column) = self.position();
                let (condition, ty) = self.lower_scalar_body_expression(argument, slots)?;
                if ty != Type::Bool {
                    self.seek_scalar_offset(argument.range.end);
                    return Err(self.fail("assert requires a boolean condition"));
                }
                Statement::Assert(condition, line, column)
            }
            StatementKind::Return(value) => {
                // A return path's moves only shape that statement's frees
                // list; a later statement on another path must not see them.
                let moved_before = self.legacy_borrow.moved.clone();
                let result = self.lower_return_statement(statement, value, slots);
                if result.is_ok() {
                    let newly: Vec<usize> = self.legacy_borrow.moved.difference(&moved_before).copied().collect();
                    for slot in newly {
                        self.legacy_borrow.moved.remove(&slot);
                    }
                }
                return result;
            }
            StatementKind::Expr { .. } if is_task_yield(statement) => {
                let StatementKind::Expr { value, .. } = &statement.kind else {
                    unreachable!("task_yield statement")
                };
                self.seek_scalar_offset(value.range.end);
                self.take(Kind::Semi)?;
                return Ok(Statement::TaskYield);
            }
            StatementKind::Expr {
                propagates: false, ..
            } if vector_statement_builtin(statement, self.resolved_expressions()).is_some() => {
                return self.lower_vector_builtin_statement(statement, slots);
            }
            StatementKind::Expr {
                propagates: false, ..
            } if handle_statement_builtin(statement).is_some() => {
                return self.lower_handle_builtin_statement(statement, slots);
            }
            StatementKind::Expr {
                propagates: true, ..
            } => {
                let operand = propagation_call(statement).expect("resolved propagation eligibility");
                self.seek_scalar_offset(operand.range.start);
                self.lower_propagating_call(operand, slots)?
            }
            StatementKind::Expr { .. } if bare_call_statement(statement).is_some() => {
                let StatementKind::Expr { value, .. } = &statement.kind else {
                    unreachable!("unknown call statement")
                };
                self.seek_scalar_offset(value.range.start);
                // The name answers nowhere, so the callee resolution fails
                // with the typed route's E0207 (the error precedes the
                // statement-level "must end with '?'" check). Unit-returning
                // calls are valid bare statements; all others must end with '?'.
                let (expr, ty) = self.lower_scalar_body_expression(value, slots)?;
                if ty == Type::Unit {
                    let slot = self.bindings.next_var;
                    self.bindings.next_var += 1;
                    Statement::Declare(slot, expr)
                } else {
                    self.tables.ctx.defer_stmt_error(self.error_at(
                        statement.range.start,
                        "a statement that only calls a function must end with '?' to propagate its result",
                    ));
                    let slot = self.bindings.next_var;
                    self.bindings.next_var += 1;
                    Statement::Declare(slot, expr)
                }
            }
            StatementKind::Expr { .. } => {
                // Not `exit` and not a bare call the earlier arm took (a bare
                // method call, say): the typed route's statement rule.
                let Some(status) = exit_status_operand(statement) else {
                    let StatementKind::Expr { value, .. } = &statement.kind else {
                        unreachable!("expression statement")
                    };
                    self.seek_scalar_offset(value.range.start);
                    let (expr, _) = self.lower_scalar_body_expression(value, slots)?;
                    self.tables.ctx.defer_stmt_error(self.error_at(
                        statement.range.start,
                        "a statement that only calls a function must end with '?' to propagate its result",
                    ));
                    let slot = self.bindings.next_var;
                    self.bindings.next_var += 1;
                    return Ok(Statement::Declare(slot, expr));
                };
                let (code, ty) = self.lower_scalar_body_expression(status, slots)?;
                self.seek_scalar_offset(status.range.end);
                self.finish_exit(code, ty)?
            }
            StatementKind::Match { subject, arms } => {
                let (value, ty) = self.lower_scalar_body_expression(subject, slots)?;
                self.seek_scalar_offset(subject.range.end);
                self.lower_match_arms(value, ty, arms, slots)?
            }
            StatementKind::Break | StatementKind::Continue => {
                let is_break = matches!(statement.kind, StatementKind::Break);
                if self.guards.loop_depth == 0 {
                    self.seek_scalar_offset(statement.range.start);
                    let keyword = if is_break { "break" } else { "continue" };
                    return Err(self.fail(&format!("'{keyword}' outside of a loop")));
                }
                if is_break {
                    Statement::Break
                } else {
                    Statement::Continue(self.guards.loop_labels.last().copied().flatten())
                }
            }
            _ => {
                return Err(self.error_at(
                    statement.range.start,
                    "this statement is not supported by the body route",
                ));
            }
        };
        self.seek_scalar_offset(statement.range.end);
        Ok(lowered)
    }
}

fn escapes_cleanup(body: &[Statement], in_loop: bool) -> bool {
    body.iter().any(|stmt| match stmt {
        Statement::Return(..) | Statement::ReturnField { .. } | Statement::Propagate(..)
        | Statement::Exit(..) => true,
        Statement::Break | Statement::Continue(_) => !in_loop,
        Statement::If(_, yes, no) => escapes_cleanup(yes, in_loop) || escapes_cleanup(no, in_loop),
        Statement::Match(_, _, arms) => arms.iter().any(|arm| escapes_cleanup(&arm.body, in_loop)),
        Statement::Unsafe(inner) => escapes_cleanup(inner, in_loop),
        Statement::While(_, body) | Statement::For(_, _, body, ..)
        | Statement::ForTokens(_, _, body, ..) => escapes_cleanup(body, true),
        _ => false,
    })
}
