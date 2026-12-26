//! Lowering module: builtin stmt (P1.4 parser split).
use super::*;
use super::parser::moved_value_hint;
use super::route_body_stmt::*;

impl<'a> Parser<'a> {
    pub(super) fn lower_handle_builtin_statement(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let (builtin, call) = handle_statement_builtin(statement).expect("handle builtin eligibility");
        // The spawn statement forms share the typed parser's helper (cursor on
        // the name); it consumes the arguments and the semicolon.
        if matches!(builtin, "task_spawn" | "scope_spawn" | "pool_spawn") {
            self.seek_scalar_offset(call.range.start);
            return self.spawn_statement(builtin, call, slots);
        }
        let ExpressionKind::Call { callee, arguments } = &call.kind else { unreachable!("handle builtin call") };
        self.seek_scalar_offset(callee.range.start);
        if builtin == "chan_close" {
            let Some(argument) = arguments.first() else {
                self.seek_scalar_offset(call.range.end);
                self.cursor.pos = self.cursor.pos.saturating_sub(1);
                return Err(self.fail("expected expression").with_code("E0011"));
            };
            let (handle, handle_ty) = self.lower_scalar_body_expression(argument, slots)?;
            if handle_ty != Type::Chan {
                self.seek_scalar_offset(argument.range.end);
                return Err(self.fail("chan_close expects a chan handle").with_code("E0601"));
            }
            self.seek_scalar_offset(call.range.end);
            self.take(Kind::Semi)?;
            return Ok(Statement::ChanClose(Box::new(handle)));
        }
        if arguments.len() < 2 {
            self.seek_scalar_offset(call.range.end);
            self.cursor.pos = self.cursor.pos.saturating_sub(1);
            return Err(self.fail("expected expression").with_code("E0011"));
        }
        let (handle, handle_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
        if builtin == "cell_store" {
            if handle_ty != Type::Atomic {
                self.seek_scalar_offset(arguments[0].range.end);
                return Err(self.fail("cell_store expects an atomic handle").with_code("E0601"));
            }
            let (value, value_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
            if value_ty != Type::Int(IntTy::I64) {
                self.seek_scalar_offset(arguments[1].range.end);
                return Err(self.fail("cell_store expects an i64 value"));
            }
            self.seek_scalar_offset(call.range.end);
            self.take(Kind::Semi)?;
            return Ok(Statement::AtomicStore(Box::new(handle), Box::new(value)));
        }
        // `shared_set(m, v);` — the typed route's seq_cst store, guarded by a
        // live mutex guard from `mutex_lock(...)` in the same body.
        let sid = match handle_ty {
            Type::Shared(sid) => sid,
            _ => {
                self.seek_scalar_offset(arguments[0].range.end);
                return Err(self.fail("shared_set expects a shared handle").with_code("E0601"));
            }
        };
        let (value, value_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
        let expected = self.tables.ctx.shared_types_get(sid);
        if value_ty != expected {
            self.seek_scalar_offset(arguments[1].range.end);
            return Err(self.fail(&format!("shared_set expects {}, found {}", expected.name(self.tables.ctx), value_ty.name(self.tables.ctx))));
        }
        self.seek_scalar_offset(call.range.end);
        self.take(Kind::Semi)?;
        if !self.live_owned().iter().any(|(_, ty)| *ty == Type::Guard) {
            return Err(self.fail("shared_set requires a live mutex guard in scope; call mutex_lock(...) first").with_code("E0601"));
        }
        Ok(Statement::SharedSet(Box::new(handle), Box::new(value), sid))
    }

    pub(super) fn lower_vector_builtin_statement(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let resolved_cell = Rc::clone(&self.bindings.resolved_expressions);
        let resolved = resolved_cell.get_or_init(|| self.build_resolved_expressions());
        let (builtin, value) = vector_statement_builtin(statement, resolved).expect("vector builtin eligibility");
        let ae_syntax::statement::StatementKind::Expr { value: call, .. } = &statement.kind else { unreachable!("vector builtin statement") };
        let ExpressionKind::Call { callee, arguments } = &call.kind else { unreachable!("vector builtin call") };
        let expected = match builtin {
            "push" | "remove_at" => 2,
            "pop" | "sort" | "reverse" => 1,
            "swap" | "insert" => 3,
            _ => unreachable!("vector builtin name"),
        };
        if arguments.len() != expected {
            self.seek_scalar_offset(call.range.end);
            return Err(self.fail(&format!("{builtin} expects {expected} argument(s)")));
        }
        self.seek_scalar_offset(callee.range.start);
        let (line, column) = self.position();
        // The receiver is a vector binding or a named struct's vector field
        // (`push(r.cells, x)`); a field target keeps (field, root type) for the
        // field-statement forms.
        let (target_name, slot, ty, field_target) = match &arguments[0].kind {
            ExpressionKind::Atom(Kind::Ident(target)) => {
                let (slot, ty) = self.resolved_slot(
                    resolved.scalar_reads.get(&arguments[0].range.start),
                    slots, arguments[0].range.start, target)?;
                (target.clone(), slot, ty, None)
            }
            ExpressionKind::Field { .. } => {
                let super::lower_expr::FieldChain { root: root_name, slot, root_ty, path } = super::lower_expr::resolve_field_chain(self, &arguments[0])?;
                let field_ty = path.last().map(|(_, ty)| *ty).expect("a field chain has a field");
                (root_name, slot, field_ty, Some((path, root_ty)))
            }
            _ => return Err(self.error_at(arguments[0].range.start, "a vector builtin needs a named vector binding or field")),
        };
        if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&slot) {
            return Err(moved_value_hint(self.binding_label(
                self.fail(&format!("cannot use '{target_name}' because it was moved")).with_code("E0102"), slot)));
        }
        let Type::Vector(vec_id) = ty else {
            self.seek_scalar_offset(arguments[0].range.end);
            return Err(self.fail(&format!("{builtin} expects a vec, found {}", ty.name(self.tables.ctx))));
        };
        let elem_ty = self.tables.ctx.vector_elem(vec_id);
        if self.parser_owns_borrows() && self.is_borrowed(slot) {
            self.seek_scalar_offset(arguments[0].range.end);
            return Err(self.fail(&format!("cannot modify '{target_name}' while it is borrowed")));
        }
        // The immutability diagnostic is emitted per branch: the typed route
        // reports a `push` target at the value's token (the shared expression
        // path lowers the value first) and the others at the closing paren.
        // Ordering happens in place: i64 numerically, strings by byte order, and
        // f64 by the documented total order (NaN sorts after every number and
        // -0.0 before +0.0), which is why the element type rides the statement.
        if matches!(builtin, "sort" | "reverse") {
            if !self.bindings.names[&target_name].1 {
                self.seek_scalar_offset(arguments[0].range.end);
                return Err(self.immutable_binding_error(
                    self.fail(&format!("cannot modify immutable variable '{target_name}'")).with_code("E0103"), slot));
            }
            if !matches!(elem_ty, Type::Int(IntTy::I64) | Type::String | Type::Float(FloatTy::F64)) {
                self.seek_scalar_offset(arguments[0].range.end);
                return Err(self.fail(&format!("{builtin} is not supported for vec[{}]", elem_ty.name(self.tables.ctx))));
            }
            self.seek_scalar_offset(call.range.end);
            self.take(Kind::Semi)?;
            if let Some((path, base_ty)) = field_target.clone() {
                return Ok(Statement::VecSortField(slot, path, base_ty, elem_ty, builtin == "reverse", line, column));
            }
            return Ok(if builtin == "sort" { Statement::Sort(slot, elem_ty, line, column) } else { Statement::Reverse(slot, elem_ty, line, column) });
        }
        // `swap(v, i, j)`: exchange two elements in place. Any element kind
        // works — the operation compares nothing and moves no ownership, the
        // two slots simply exchange their bytes (a string element's buffer
        // travels with its header).
        if builtin == "swap" {
            if !self.bindings.names[&target_name].1 {
                self.seek_scalar_offset(arguments[0].range.end);
                return Err(self.immutable_binding_error(
                    self.fail(&format!("cannot modify immutable variable '{target_name}'")).with_code("E0103"), slot));
            }
            if field_target.is_some() {
                self.seek_scalar_offset(arguments[0].range.end);
                return Err(self.fail("swap needs a bare vector binding, not a field"));
            }
            let (first, first_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
            if first_ty != Type::Int(IntTy::I64) {
                self.seek_scalar_offset(arguments[1].range.end);
                return Err(self.fail("swap expects an i64 index"));
            }
            let (second, second_ty) = self.lower_scalar_body_expression(&arguments[2], slots)?;
            if second_ty != Type::Int(IntTy::I64) {
                self.seek_scalar_offset(arguments[2].range.end);
                return Err(self.fail("swap expects an i64 index"));
            }
            self.seek_scalar_offset(call.range.end);
            self.take(Kind::Semi)?;
            return Ok(Statement::VecSwap(slot, elem_ty, first, second, line, column));
        }
        // `insert(v, i, value)`: a new element at index `i` (the open slot
        // after the last element is a valid index, like push).
        if builtin == "insert" {
            if !self.bindings.names[&target_name].1 {
                self.seek_scalar_offset(arguments[0].range.end);
                return Err(self.immutable_binding_error(
                    self.fail(&format!("cannot modify immutable variable '{target_name}'")).with_code("E0103"), slot));
            }
            if field_target.is_some() {
                self.seek_scalar_offset(arguments[0].range.end);
                return Err(self.fail("insert needs a bare vector binding, not a field"));
            }
            let (index, index_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
            if index_ty != Type::Int(IntTy::I64) {
                self.seek_scalar_offset(arguments[1].range.end);
                return Err(self.fail("insert expects an i64 index"));
            }
            let (lowered, value_ty) = self.lower_scalar_body_expression(&arguments[2], slots)?;
            let ok = if elem_ty == Type::String {
                matches!(value_ty, Type::String | Type::StrView)
            } else {
                value_ty == elem_ty
            };
            if !ok {
                self.seek_scalar_offset(arguments[2].range.end);
                return Err(self.fail(&format!("vector elements must be {}", elem_ty.name(self.tables.ctx))));
            }
            // The same ownership rules as push: an owned element moves into
            // the vector; a field cannot be moved out of its struct, and a
            // vector cannot be inserted into itself.
            if self.is_owned(elem_ty) && elem_ty != Type::String {
                if matches!(&arguments[2].kind, ae_syntax::expression::ExpressionKind::Field { .. }) {
                    self.seek_scalar_offset(arguments[2].range.end);
                    return Err(self.fail("cannot move a field out of a struct; use it where a borrow works").with_code("E0106"));
                }
                if let Expr::Variable(source, ..) = &lowered {
                    if *source == slot {
                        self.seek_scalar_offset(arguments[2].range.end);
                        return Err(self.fail("cannot insert a vector into itself"));
                    }
                    self.legacy_borrow.moved.insert(*source);
                }
            }
            self.seek_scalar_offset(call.range.end);
            self.take(Kind::Semi)?;
            return Ok(Statement::VecInsert(slot, index, lowered, elem_ty, line, column));
        }
        // `remove_at(v, i)`: drop the element at `i` (its release runs) and
        // close the hole. A bare statement: the removed value is not handed
        // out, so a caller cannot alias storage the vector just released.
        if builtin == "remove_at" {
            if !self.bindings.names[&target_name].1 {
                self.seek_scalar_offset(arguments[0].range.end);
                return Err(self.immutable_binding_error(
                    self.fail(&format!("cannot modify immutable variable '{target_name}'")).with_code("E0103"), slot));
            }
            if field_target.is_some() {
                self.seek_scalar_offset(arguments[0].range.end);
                return Err(self.fail("remove_at needs a bare vector binding, not a field"));
            }
            let (index, index_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
            if index_ty != Type::Int(IntTy::I64) {
                self.seek_scalar_offset(arguments[1].range.end);
                return Err(self.fail("remove_at expects an i64 index"));
            }
            self.seek_scalar_offset(call.range.end);
            self.take(Kind::Semi)?;
            return Ok(Statement::VecRemoveAt(slot, index, elem_ty, line, column));
        }
        if builtin == "push" {
            // The immutability diagnostic points just past the target name
            // (the `,`), the token the typed parser's cursor ends on.
            if !self.bindings.names[&target_name].1 {
                self.seek_scalar_offset(arguments[0].range.end);
                return Err(self.immutable_binding_error(
                    self.fail(&format!("cannot modify immutable variable '{target_name}'")).with_code("E0103"), slot));
            }
            let (lowered, value_ty) = self.lower_scalar_body_expression(value, slots)?;
            let ok = if elem_ty == Type::String {
                matches!(value_ty, Type::String | Type::StrView)
            } else {
                value_ty == elem_ty
            };
            if !ok {
                self.seek_scalar_offset(value.range.end);
                return Err(self.fail(&format!("vector elements must be {}", elem_ty.name(self.tables.ctx))));
            }
            // An owned element moves into the vector. A field cannot be
            // moved out of its struct, and a vector cannot be pushed into
            // itself (the byte copy would alias the vector's own storage).
            if self.is_owned(elem_ty) && elem_ty != Type::String {
                if matches!(&value.kind, ae_syntax::expression::ExpressionKind::Field { .. }) {
                    self.seek_scalar_offset(value.range.end);
                    return Err(self.fail("cannot move a field out of a struct; use it where a borrow works").with_code("E0106"));
                }
                if let Expr::Variable(source, ..) = &lowered {
                    if *source == slot {
                        self.seek_scalar_offset(value.range.end);
                        return Err(self.fail("cannot push a vector into itself"));
                    }
                    self.legacy_borrow.moved.insert(*source);
                }
            }
            self.seek_scalar_offset(call.range.end);
            self.take(Kind::Semi)?;
            if let Some((path, base_ty)) = field_target.clone() {
                let view = value_ty == Type::StrView || super::expr_type::string_expr_is_view(&lowered);
                return Ok(Statement::VecPushField(slot, path, base_ty, lowered, elem_ty, view, line, column));
            }
            return Ok(match elem_ty {
                Type::String => Statement::StrVecPush(slot, lowered, line, column, value_ty == Type::StrView),
                // Every non-string element rides the generic vector header.
                _ => Statement::GVecPush(slot, lowered, elem_ty, line, column),
            });
        }
        if !self.bindings.names[&target_name].1 {
            self.seek_scalar_offset(arguments[0].range.end);
            return Err(self.immutable_binding_error(
                self.fail(&format!("cannot modify immutable variable '{target_name}'")).with_code("E0103"), slot));
        }
        self.seek_scalar_offset(call.range.end);
        self.take(Kind::Semi)?;
        if let Some((path, base_ty)) = field_target {
            return Ok(Statement::VecPopField(slot, path, base_ty, elem_ty, line, column));
        }
        Ok(match elem_ty {
            Type::String => Statement::StrVecPop(slot, line, column),
            _ => Statement::GVecPop(slot, elem_ty, line, column),
        })
    }

}
