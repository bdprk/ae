//! Control-flow statement lowering (`return`, `if`, `while`, `unsafe`, `match`).

use std::collections::HashMap;

use crate::frontend::context::TypeDisplay;
use crate::frontend::{Argument, CallableKind, Expr, FieldMove, Function, Kind, Parser, Statement, Type};

impl<'a> Parser<'a> {
    pub(super) fn lower_return_statement(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        value: &ae_syntax::expression::Expression,
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        if self.sig.in_main {
            if matches!(&value.kind, ae_syntax::expression::ExpressionKind::Unit) {
                self.seek_scalar_offset(statement.range.end);
                let frees = self.live_owned();
                return Ok(Statement::Return(Expr::Number(0), frees));
            }
            self.seek_scalar_offset(statement.range.start);
            return Err(self.fail("return is not supported in main"));
        }
        if matches!(&value.kind, ae_syntax::expression::ExpressionKind::Closure { .. })
            && !matches!(self.sig.return_type, Type::Fn(_))
            && self.sig.impl_fn_id.is_none()
        {
            self.seek_scalar_offset(statement.range.end);
            return Err(self.fail(
                "a closure cannot be returned: it has no storage, and its captures live in this frame",
            ).with_code("E0501"));
        }
        // B2: a returned empty vector literal takes its element type
        // from the declared return type (`fn f() -> Vec[string] { return Vec[]; }`).
        if let ae_syntax::expression::ExpressionKind::Vector(elements) = &value.kind
            && elements.is_empty()
            && let Type::Vector(_) = self.sig.return_type
        {
            self.seek_scalar_offset(value.range.start);
            let (line, column) = self.position();
            self.seek_scalar_offset(statement.range.end);
            return Ok(Statement::Return(
                Expr::VecLit(Vec::new(), self.sig.return_type, line, column),
                self.live_owned(),
            ));
        }
        let previous_probe = self.legacy_borrow.field_move_probe;
        self.legacy_borrow.field_move_probe = true;
        // A bare prelude variant takes its type arguments from the declared
        // return type: `return Option::None;`.
        let annotated = self.lower_annotation_enum_construction(value, self.sig.return_type, slots);
        let lowered = match annotated {
            Ok(Some(pair)) => Ok(pair),
            Ok(None) => self.lower_scalar_body_expression(value, slots),
            Err(error) => Err(error),
        };
        self.legacy_borrow.field_move_probe = previous_probe;
        let (lowered, ty) = lowered?;
        if let Some(impl_fn_id) = self.sig.impl_fn_id
            && let Some(info) = self.tables.generics.impl_fns.get(&impl_fn_id).cloned()
        {
            if let Some(cid) = match (&lowered, ty) {
                (Expr::ClosureLit(cid), _) => Some(*cid),
                (_, Type::Closure(cid)) => Some(cid),
                _ => None,
            } {
                let (struct_lit, actual_info) = self.materialize_closure_struct_lit(
                    cid,
                    Some((info.env_sid, info.wrapper_fn_id)),
                    value.range.start,
                )?;
                if actual_info.sig != info.sig || !actual_info.kind.satisfies(info.kind) {
                    return Err(self.error_at(
                        value.range.start,
                        "returned closure does not match declared 'impl Fn' signature or kind",
                    ));
                }
                self.seek_scalar_offset(statement.range.end);
                return Ok(Statement::Return(struct_lit, self.live_owned()));
            }
            if let Type::Fn(actual_sig) = ty {
                if actual_sig != info.sig {
                    return Err(self.error_at(
                        value.range.start,
                        "returned function does not match declared 'impl Fn' signature",
                    ));
                }
                let fn_ty = Type::Fn(actual_sig);
                self.tables.structs[info.env_sid].fields = vec![("f".to_owned(), fn_ty)];
                self.tables.structs[info.env_sid].is_copy = true;
                let (params_sig, ret_sig) = self.tables.ctx.fn_sig(info.sig);
                let env_param_ty = match info.kind {
                    CallableKind::Fn => Type::StructRef(info.env_sid),
                    CallableKind::FnMut => Type::StructMut(info.env_sid),
                    CallableKind::FnOnce => Type::Struct(info.env_sid),
                };
                let mut wparams = Vec::with_capacity(1 + params_sig.len());
                wparams.push((0, env_param_ty));
                let mut wargs = Vec::with_capacity(params_sig.len());
                for (i, &pty) in params_sig.iter().enumerate() {
                    wparams.push((1 + i, pty));
                    wargs.push(Argument::Value(Expr::Variable(1 + i, pty, 0, 0)));
                }
                let callee_field = Expr::Field(
                    Box::new(Expr::Variable(0, env_param_ty, 0, 0)),
                    "f".to_owned(),
                    fn_ty,
                );
                let call_expr =
                    Expr::FnExprCall(Box::new(callee_field), wargs, ret_sig, actual_sig);
                self.tables.pending.push(Function {
                    id: info.wrapper_fn_id,
                    params: wparams,
                    returns: ret_sig,
                    body: vec![Statement::Return(call_expr, Vec::new())],
                    is_main: false,
                });
                self.seek_scalar_offset(statement.range.end);
                return Ok(Statement::Return(
                    Expr::StructLit(info.env_sid, vec![lowered]),
                    self.live_owned(),
                ));
            }
        }
        let (lowered, ty) =
            self.coerce_to_fn(lowered, ty, self.sig.return_type, "cannot return closure")?;
        // Returning an owned value moves it out of the body: the
        // caller owns it, so the drops pass must trim this slot's
        // Frees and later reads are rejected (E0102). This covers
        // `return self;` and `return binding;` for structs, strings
        // and vectors alike.
        // ADR-0250: `return p.text;` moves the owned field into the
        // caller instead of being rejected; the source's remaining
        // fields release at return through the trimmed frees list.
        let field_move = if self.is_owned(ty)
            && matches!(
                &value.kind,
                ae_syntax::expression::ExpressionKind::Field { .. }
            ) {
            match Self::field_move_place(&lowered) {
                Some((source, source_ty, path)) => {
                    self.validate_field_move(source, source_ty, &path, value.range.start)?;
                    self.legacy_borrow.partial_moves.record_path(source, &path);
                    Some(FieldMove { source, path })
                }
                None => {
                    self.seek_scalar_offset(value.range.end);
                    return Err(self.fail(
                        "cannot move a field out of a struct; use it where a borrow works",
                    ).with_code("E0106"));
                }
            }
        } else {
            None
        };
        if let Expr::Variable(slot, ty, ..) = &lowered
            && self.is_owned(*ty)
        {
            self.seek_scalar_offset(value.range.end);
            self.check_variable_move(*slot)?;
            self.legacy_borrow.moved.insert(*slot);
        }
        self.seek_scalar_offset(statement.range.end);
        self.check_return_type(ty, Some(&value.range))?;
        let returned = match field_move {
            Some(field_move) => Statement::ReturnField {
                value: lowered,
                field_move,
                frees: self.live_owned(),
            },
            None => Statement::Return(lowered, self.live_owned()),
        };
        // The return path exits the function, so the move it records only
        // shapes this statement's frees list. Restoring the flag keeps a
        // later statement on another path (`if bad { return doc; } use(doc)`)
        // from seeing a move that never reaches it.
        if let Statement::Return(Expr::Variable(slot, ..), _) = &returned {
            self.legacy_borrow.moved.remove(slot);
        }
        Ok(returned)
    }

    pub(super) fn lower_if_statement(
        &mut self,
        condition: &ae_syntax::expression::Expression,
        then_body: &[ae_syntax::statement::Statement],
        else_body: &Option<ae_syntax::statement::ElseBranch>,
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        use ae_syntax::statement::ElseBranch;
        let value = self.lower_scalar_condition(condition, slots)?;
        let before = self.legacy_borrow.moved.clone();
        let partial_before = self.legacy_borrow.partial_moves.clone();
        let yes = self.lower_scalar_statements(then_body, slots)?;
        let after_yes = std::mem::replace(&mut self.legacy_borrow.moved, before);
        let partial_yes = std::mem::replace(&mut self.legacy_borrow.partial_moves, partial_before);
        let no = if let Some(branch) = else_body {
            self.cursor.pos += 1;
            match branch {
                ElseBranch::Block(body) => self.lower_scalar_statements(body, slots)?,
                ElseBranch::If(statement) => vec![self.lower_scalar_statement(statement, slots)?],
            }
        } else {
            Vec::new()
        };
        self.legacy_borrow.moved.extend(after_yes);
        self.legacy_borrow.partial_moves.merge(partial_yes);
        Ok(Statement::If(value, yes, no))
    }

    pub(super) fn lower_while_statement(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        condition: &ae_syntax::expression::Expression,
        body: &[ae_syntax::statement::Statement],
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        let condition = self.lower_scalar_condition(condition, slots)?;
        if self.guards.loop_depth >= 64 {
            return Err(self.fail("loop nesting limit exceeded (64)"));
        }
        let base = self.bindings.scopes.len();
        let moved_before = self.legacy_borrow.moved.clone();
        let loop_body = self.lower_scalar_loop_body(body, slots, None)?;
        self.close_loop_moves(base, moved_before, statement.range.start)?;
        Ok(Statement::While(condition, loop_body))
    }

    pub(super) fn lower_unsafe_statement(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        body: &[ae_syntax::statement::Statement],
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        // An `unsafe { ... }` block is a scoping container; mirror
        // the typed route's depth tracking and the W0702 note for
        // blocks with no unchecked operation.
        self.seek_scalar_offset(statement.range.start);
        self.cursor.pos += 1;
        let block_line = self.cursor.tokens[self.cursor.pos].line;
        let block_column = self.cursor.tokens[self.cursor.pos].column;
        self.guards.unsafe_depth += 1;
        let inner = self.lower_scalar_statements(body, slots);
        self.guards.unsafe_depth -= 1;
        let inner = inner?;
        if !self.block_has_unchecked_operation(&inner) {
            eprintln!(
                "ae: {}:{}: warning: unnecessary unsafe block (W0702): the body contains no unchecked operation",
                block_line, block_column
            );
        }
        Ok(Statement::Unsafe(inner))
    }

    /// The arm-body closure shared by both match entry points: a bare
    /// variable subject and a materialized value subject lower their arms the
    /// same way (a payload binding joins the arm's slot table for the body).
    pub(in crate::frontend) fn lower_match_arms(
        &mut self,
        subject: Expr,
        subject_ty: Type,
        arms: &[ae_syntax::statement::MatchArm],
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        self.lower_match(subject, subject_ty, |parser, index, names| {
            let definitions = names
                .iter()
                .map(|(_, offset)| {
                    parser
                        .resolved_expressions()
                        .scalar_definitions
                        .get(offset)
                        .copied()
                })
                .collect::<Option<Vec<_>>>();
            let (Some(arm), Some(definitions)) = (arms.get(index), definitions) else {
                // The arm's payload bindings have no resolved identity:
                // a permissive match subject that the subject check
                // will reject; report the shape instead of parsing the
                // body with the removed typed parser.
                return Err(parser.fail(
                    "this match arm's payload bindings are not on the resolved route",
                ));
            };
            for ((name, _), &def) in names.iter().zip(&definitions) {
                let (slot, _, ty) = parser.bindings.names[name];
                slots.insert(def, (slot, ty));
            }
            let body = parser.lower_scalar_statements(&arm.body, slots);
            for def in definitions {
                slots.remove(&def);
            }
            body
        })
    }

    /// `match <value> { … }` where the subject is not a bare variable: the
    /// match reads a slot, so the value is materialized into a hidden local
    /// (`let __m = f(); match __m { … }`). The local joins the enclosing block
    /// scope, so a `return` in an arm releases it through `live_owned` and the
    /// block's exit `Frees` releases it on the fall-through path — the same
    /// ownership shape a user-written `let` binding has.
    pub(in crate::frontend) fn lower_match_temporary(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Option<Vec<Statement>>, ae_span::Diagnostic> {
        use ae_syntax::statement::StatementKind;
        let StatementKind::Match { subject, arms } = &statement.kind else {
            return Ok(None);
        };
        // A bare variable already names a slot; the ordinary statement arm
        // lowers it and keeps its "bare enum variable" diagnostic for a
        // non-enum subject.
        if matches!(
            subject.kind,
            ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(_))
        ) {
            return Ok(None);
        }
        let (value, ty) = self.lower_scalar_body_expression(subject, slots)?;
        if !matches!(ty, Type::Enum(..)) {
            return Err(self.error_at(
                subject.range.start,
                &format!(
                    "match needs an enum value as its subject, found {}",
                    ty.name(self.tables.ctx)
                ),
            ));
        }
        self.seek_scalar_offset(subject.range.start);
        let (line, column) = self.position();
        let slot = self.bindings.next_var;
        self.bindings.next_var += 1;
        self.bindings.scopes
            .last_mut()
            .expect("a body has a block scope")
            .push((slot, ty));
        self.seek_scalar_offset(subject.range.end);
        let matched =
            self.lower_match_arms(Expr::Variable(slot, ty, line, column), ty, arms, slots)?;
        Ok(Some(vec![Statement::Declare(slot, value), matched]))
    }
}
