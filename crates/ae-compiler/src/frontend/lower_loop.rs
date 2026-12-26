//! Lowering module: loop (P1.4 parser split).
use super::*;

impl<'a> Parser<'a> {
    pub(super) fn lower_scalar_range(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
        statements: &mut Vec<Statement>,
    ) -> Result<(), ae_span::Diagnostic> {
        let ae_syntax::statement::StatementKind::ForRange { binding, binding_range, start, end, body } = &statement.kind else {
            unreachable!("scalar range eligibility");
        };
        self.seek_scalar_offset(binding_range.end);
        if RESERVED.contains(&binding.as_str()) {
            return Err(self.fail(&format!("'{binding}' is a built-in name and cannot be a loop variable")));
        }
        if self.bindings.names.contains_key(binding) {
            return Err(self.duplicate_binding_error(binding));
        }
        let start = self.lower_scalar_range_bound(start, slots)?;
        let end = self.lower_scalar_range_bound(end, slots)?;
        if self.guards.loop_depth >= 64 {
            return Err(self.fail("loop nesting limit exceeded (64)"));
        }
        let (line, column) = self.position();
        let end_slot = self.bindings.next_var;
        let slot = end_slot + 1;
        self.bindings.next_var += 2;
        let label = self.guards.next_label;
        self.guards.next_label += 1;
        let def = self.resolved_definition(
            self.resolved_expressions().scalar_definitions.get(&binding_range.start),
            binding_range.start, binding)?;
        slots.insert(def, (slot, Type::Int(IntTy::I64)));
        self.remember_slot_name(slot, binding);
        self.bindings.names.insert(binding.clone(), (slot, false, Type::Int(IntTy::I64)));
        let base = self.bindings.scopes.len();
        let moved_before = self.legacy_borrow.moved.clone();
        let body = self.lower_scalar_loop_body(body, slots, Some(label));
        slots.remove(&def);
        self.bindings.names.remove(binding);
        let body = body?;
        // The body runs again: a value moved out of an outer variable must be
        // re-initialized before the body ends (the typed route's ADR-20 rule,
        // the same close the while loop applies).
        self.close_loop_moves(base, moved_before, statement.range.start)?;
        statements.push(Statement::Declare(slot, start));
        statements.push(Statement::Declare(end_slot, end));
        statements.push(Statement::For(slot, end_slot, body, label, line, column));
        Ok(())
    }

    pub(super) fn lower_scalar_for_in(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
        result: &mut Vec<Statement>,
    ) -> Result<(), ae_span::Diagnostic> {
        let ae_syntax::statement::StatementKind::ForIn { binding, binding_range, iterable, body } = &statement.kind else {
            unreachable!("resolved for-in eligibility");
        };
        self.seek_scalar_offset(binding_range.end);
        if RESERVED.contains(&binding.as_str()) {
            return Err(self.fail(&format!("'{binding}' is a built-in name and cannot be a loop variable")));
        }
        if self.bindings.names.contains_key(binding) {
            return Err(self.duplicate_binding_error(binding));
        }
        let (iterable_value, ty) = self.lower_scalar_body_expression(iterable, slots)?;
        self.seek_scalar_offset(iterable.range.end);
        let def = self.resolved_definition(
            self.resolved_expressions().scalar_definitions.get(&binding_range.start),
            binding_range.start, binding)?;
        let lower_body = |parser: &mut Self, slot, elem_ty| {
            slots.insert(def, (slot, elem_ty));
            let result = parser.lower_scalar_statements(body, slots);
            slots.remove(&def);
            result
        };
        if ty == Type::Tokens {
            self.lower_token_loop(binding, iterable_value, statement.range.start, result, lower_body)
        } else if matches!(ty, Type::Struct(_) | Type::StructMut(_))
            && self.trait_impl_method("Iterator", ty, "next").is_some()
        {
            self.lower_iterator_value_loop(binding, iterable_value, ty, statement.range.start, result, lower_body)
        } else if matches!(ty, Type::Struct(_)) && self.resolve_inherent_method("next_value", ty).is_some() {
            self.lower_range_value_loop(binding, iterable_value, ty, statement.range.start, result, lower_body)
        } else {
            self.lower_vector_loop(binding, iterable_value, ty, statement.range.start, result, lower_body)
        }
    }

    /// `for x in iterator` over a struct implementing the `Iterator` trait:
    /// desugars to repeated `Iterator::next(&mut iterator)` calls, binding
    /// `x` to the `Some` payload and ending on `None`. A mutable bare
    /// variable is borrowed and advanced in place; any other shape moves
    /// into a compiler-generated mutable slot. The synthetic `match` reuses
    /// the ordinary match lowering, so payload binding, drops and all three
    /// backends see the same tree.
    pub(super) fn lower_iterator_value_loop(
        &mut self,
        var_name: &str,
        iterable: Expr,
        range_ty: Type,
        loop_offset: usize,
        result: &mut Vec<Statement>,
        lower_body: impl FnOnce(&mut Self, usize, Type) -> Result<Vec<Statement>, ae_span::Diagnostic>,
    ) -> Result<(), ae_span::Diagnostic> {
        let signature = self.trait_impl_method("Iterator", range_ty, "next")
            .ok_or_else(|| self.fail("for-in over a struct needs an 'Iterator' impl with 'next(&mut self)'"))?;
        if !matches!(signature.params.first(), Some(Type::StructMut(_))) {
            return Err(self.fail("'Iterator::next' must borrow its receiver mutably ('&mut self')"));
        }
        if signature.params.len() != 1 {
            return Err(self.fail("'Iterator::next' must take no arguments"));
        }
        self.lower_next_value_loop(var_name, iterable, range_ty, loop_offset, result, lower_body, signature, "Iterator::next")
    }

    /// `for x in range` over `Range`: the inherent `next_value(&mut range)`
    /// spelling of the same loop. A mutable bare variable is borrowed and
    /// advanced in place; any other shape moves into a compiler-generated
    /// mutable slot (Range has no `Copy` derive, so the loop owns that slot).
    pub(super) fn lower_range_value_loop(
        &mut self,
        var_name: &str,
        iterable: Expr,
        range_ty: Type,
        loop_offset: usize,
        result: &mut Vec<Statement>,
        lower_body: impl FnOnce(&mut Self, usize, Type) -> Result<Vec<Statement>, ae_span::Diagnostic>,
    ) -> Result<(), ae_span::Diagnostic> {
        let (signature, receiver, _) = self.resolve_inherent_method("next_value", range_ty)
            .ok_or_else(|| self.fail("for-in over a struct needs an inherent 'next_value(&mut self)' method"))?;
        if !matches!(receiver, Some(Type::StructMut(_))) {
            return Err(self.fail("'next_value' must borrow its receiver mutably ('&mut self')"));
        }
        if signature.params.len() != 1 {
            return Err(self.fail("'next_value' must take no arguments"));
        }
        self.lower_next_value_loop(var_name, iterable, range_ty, loop_offset, result, lower_body, signature, "next_value")
    }

    #[allow(clippy::too_many_arguments)]
    fn lower_next_value_loop(
        &mut self,
        var_name: &str,
        iterable: Expr,
        range_ty: Type,
        loop_offset: usize,
        result: &mut Vec<Statement>,
        lower_body: impl FnOnce(&mut Self, usize, Type) -> Result<Vec<Statement>, ae_span::Diagnostic>,
        signature: Signature,
        method_label: &str,
    ) -> Result<(), ae_span::Diagnostic> {
        let option_ty = signature.ret;
        let Type::Enum(_, eid) = option_ty else {
            return Err(self.fail(&format!("'{method_label}' must return Option[i64]")));
        };
        let item_ty = Type::Int(IntTy::I64);
        let option_ok = self.tables.enums.get(eid).is_some_and(|def| {
            def.variants.len() == 2
                && def.variants[0].0 == "Some"
                && matches!(def.variants[0].1.as_slice(), [Type::Int(IntTy::I64)])
                && def.variants[1].0 == "None"
                && def.variants[1].1.is_empty()
        });
        if !option_ok {
            return Err(self.fail(&format!("'{method_label}' must return Option[i64]")));
        }
        if self.guards.loop_depth >= 64 { return Err(self.fail("loop nesting limit exceeded (64)")); }
        // A mutable bare variable is the iterator itself; anything else
        // moves into a compiler-generated mutable slot.
        let source_slot = match &iterable {
            Expr::Variable(id, ty, _, _) if *ty == range_ty
                && self.bindings.names.values().any(|&(slot, mutable, _)| slot == *id && mutable) => Some(*id),
            _ => None,
        };
        let range_slot = match source_slot {
            Some(id) => id,
            None => {
                let slot = self.bindings.next_var;
                self.bindings.next_var += 1;
                let moved_source = match &iterable {
                    Expr::Variable(id, ty, ..) if self.is_owned(*ty) => Some(*id),
                    _ => None,
                };
                result.push(Statement::Declare(slot, iterable));
                if let Some(id) = moved_source { self.legacy_borrow.moved.insert(id); }
                slot
            }
        };
        let item_slot = self.bindings.next_var; self.bindings.next_var += 1;
        let var = self.bindings.next_var; self.bindings.next_var += 1;
        self.guards.loop_depth += 1;
        let base = self.bindings.scopes.len();
        let moved_before = self.legacy_borrow.moved.clone();
        self.bindings.scopes.push(vec![(item_slot, option_ty), (var, item_ty)]);
        self.guards.loop_scopes.push(self.bindings.scopes.len());
        self.guards.loop_labels.push(None);
        self.remember_slot_name(var, var_name);
        self.bindings.names.insert(var_name.to_owned(), (var, false, item_ty));
        if let Some(id) = source_slot {
            self.legacy_borrow.borrows.push((id, self.bindings.scopes.len(), BorrowKind::Container));
        }
        let body = lower_body(self, var, item_ty);
        self.guards.loop_labels.pop();
        self.guards.loop_scopes.pop();
        self.bindings.scopes.pop().unwrap();
        self.guards.loop_depth -= 1;
        self.bindings.names.remove(var_name);
        if let Some(id) = source_slot { self.legacy_borrow.borrows.retain(|&(bid, _, _)| bid != id); }
        let body = body?;
        self.close_loop_moves(base, moved_before, loop_offset)?;
        let call = Expr::Call(signature.id, vec![Argument::Borrow(range_slot, matches!(range_ty, Type::Struct(_)))], option_ty, 0, 0);
        let arms = vec![
            MatchArm {
                pattern: CompiledPattern::Variant {
                    eid,
                    variant: 0,
                    fields: vec![(0, item_ty, CompiledPattern::Binding)],
                },
                bindings: vec![(var, item_ty, vec![(0, 0)])],
                body,
            },
            MatchArm {
                pattern: CompiledPattern::Variant { eid, variant: 1, fields: Vec::new() },
                bindings: Vec::new(),
                body: vec![Statement::Break],
            },
        ];
        let loop_body = vec![
            Statement::Declare(item_slot, call),
            Statement::Match(item_slot, option_ty, arms),
        ];
        result.push(Statement::While(Expr::BoolLit(true), loop_body));
        Ok(())
    }

    pub(super) fn lower_token_loop(
        &mut self, var_name: &str, first: Expr, loop_offset: usize,
        result: &mut Vec<Statement>,
        lower_body: impl FnOnce(&mut Self, usize, Type) -> Result<Vec<Statement>, ae_span::Diagnostic>,
    ) -> Result<(), ae_span::Diagnostic> {
        // `for token in cursor` streams the tokens as read-only
        // views: no vector, no per-token allocation, and the
        // loop body sees one token at a time (ADR-53). Each
        // loop restarts at the beginning of the base text.
        let cursor = match &first {
            Expr::Variable(id, Type::Tokens, _, _) => *id,
            _ => return Err(self.fail("for-in over a token cursor needs a bare cursor variable: bind it first, e.g. let toks = tokens(text, \" \");")),
        };
        if self.guards.loop_depth >= 64 { return Err(self.fail("loop nesting limit exceeded (64)")); }
        let (line, col) = self.position();
        let var = self.bindings.next_var; self.bindings.next_var += 1;
        let label = self.guards.next_label; self.guards.next_label += 1;
        self.guards.loop_depth += 1;
        let base = self.bindings.scopes.len();
        let moved_before = self.legacy_borrow.moved.clone();
        self.bindings.scopes.push(vec![(var, Type::StrView)]);
        self.guards.loop_scopes.push(self.bindings.scopes.len());
        self.guards.loop_labels.push(Some(label));
        self.remember_slot_name(var, var_name);
        self.bindings.names.insert(var_name.to_owned(), (var, false, Type::StrView));
        let body = lower_body(self, var, Type::StrView);
        self.guards.loop_labels.pop();
        self.guards.loop_scopes.pop();
        self.bindings.scopes.pop().unwrap();
        self.guards.loop_depth -= 1;
        self.bindings.names.remove(var_name);
        let body = body?;
        self.close_loop_moves(base, moved_before, loop_offset)?;
        let guard = self.bindings.next_var;
        self.bindings.next_var += 1;
        result.push(Statement::LoopBorrow(
            guard,
            Expr::Variable(cursor, Type::Tokens, line, col),
            line,
            col,
        ));
        result.push(Statement::ForTokens(cursor, var, body, label, line, col));
        result.push(Statement::LoopRelease(guard));
        Ok(())
    }

    pub(super) fn lower_vector_loop(
        &mut self, var_name: &str, first: Expr, first_ty: Type, loop_offset: usize,
        result: &mut Vec<Statement>,
        lower_body: impl FnOnce(&mut Self, usize, Type) -> Result<Vec<Statement>, ae_span::Diagnostic>,
    ) -> Result<(), ae_span::Diagnostic> {
        // `for x in vec-variable` iterates owned elements by
        // value: desugars to a hidden range loop plus an
        // immutable element declaration per iteration.
        // Borrowed string vectors iterate the same way, with
        // element access going through the pointer.
        let (v_id, elem_ty, by_ref, storage_elem, array_len, field) = match (&first, first_ty) {
            (Expr::Variable(id, Type::Vector(vid), _, _), Type::Vector(tid)) if *vid == tid => {
                let elem = self.tables.ctx.vector_elem(tid);
                let loop_elem = self.loop_element_binding(elem);
                (*id, loop_elem, false, elem, None, None)
            }
            (Expr::Variable(id, Type::VectorRef(vid), _, _), Type::VectorRef(tid)) if *vid == tid => {
                let elem = self.tables.ctx.vector_elem(tid);
                let loop_elem = self.loop_element_binding(elem);
                (*id, loop_elem, elem == Type::String, elem, None, None)
            }
            // `for x in slice` iterates a `&[T]` parameter (ADR-0236).
            (Expr::Variable(id, Type::Slice(vid), _, _), Type::Slice(tid)) if *vid == tid => {
                let elem = self.tables.ctx.slice_elem(tid);
                let loop_elem = self.loop_element_binding(elem);
                (*id, loop_elem, false, elem, None, None)
            }
            // The same loop reads a mutable slice (`&mut [T]`, rung 4); the
            // loop variable is a copy/view, so iteration itself never writes.
            (Expr::Variable(id, Type::SliceMut(vid), _, _), Type::SliceMut(tid)) if *vid == tid => {
                let elem = self.tables.ctx.slice_elem(tid);
                let loop_elem = self.loop_element_binding(elem);
                (*id, loop_elem, false, elem, None, None)
            }
            // A fixed array iterates too: the length is the type's constant,
            // and the element is a Copy value read by index.
            (Expr::Variable(id, Type::ArrayOf(aid, alen), _, _), Type::ArrayOf(tid, tlen))
                if *aid == tid && *alen == tlen =>
            {
                let elem = self.tables.ctx.array_elem(tid);
                let loop_elem = self.loop_element_binding(elem);
                (*id, loop_elem, false, elem, Some(*alen), None)
            }
            // `for x in self.parts` (a vector field, ADR-0245's container
            // surface): the root binding is borrowed for the loop and each
            // element reads through the field receiver (`VecIndexOf`).
            (Expr::Field(base, fname, fty), Type::Vector(tid))
                if matches!(*fty, Type::Vector(v) if v == tid) =>
            {
                let root = match &**base {
                    Expr::Variable(id, ..) => *id,
                    _ => return Err(self.fail("for-in over a field needs a variable-rooted field (bind the base first)")),
                };
                let elem = self.tables.ctx.vector_elem(tid);
                let loop_elem = self.loop_element_binding(elem);
                (root, loop_elem, false, elem, None, Some((base.clone(), fname.clone(), *fty)))
            }
            _ => return Err(self.fail("for-in needs a bare vec, slice or array variable or an int range (start..end)")),
        };
        if self.guards.loop_depth >= 64 { return Err(self.fail("loop nesting limit exceeded (64)")); }
        let (line, col) = self.position();
        let end_var = self.bindings.next_var; self.bindings.next_var += 1;
        let counter = self.bindings.next_var; self.bindings.next_var += 1;
        let var = self.bindings.next_var; self.bindings.next_var += 1;
        let label = self.guards.next_label; self.guards.next_label += 1;
        self.guards.loop_depth += 1;
        let base = self.bindings.scopes.len();
        let moved_before = self.legacy_borrow.moved.clone();
        self.bindings.scopes.push(vec![(var, elem_ty), (counter, Type::Int(IntTy::I64)), (end_var, Type::Int(IntTy::I64))]);
        self.guards.loop_scopes.push(self.bindings.scopes.len());
        self.guards.loop_labels.push(Some(label));
        self.remember_slot_name(var, var_name);
        self.bindings.names.insert(var_name.to_owned(), (var, false, elem_ty));
        // The container is borrowed for the whole loop.
        let container_depth = self.bindings.scopes.len();
        self.legacy_borrow.borrows.push((v_id, container_depth, BorrowKind::Container));
        let body = lower_body(self, var, elem_ty);
        self.guards.loop_labels.pop();
        self.guards.loop_scopes.pop();
        self.bindings.scopes.pop().unwrap();
        self.guards.loop_depth -= 1;
        self.bindings.names.remove(var_name);
        self.legacy_borrow.borrows.retain(|&(id, _, _)| id != v_id);
        let mut body = body?;
        if self.parser_owns_borrows() && self.legacy_borrow.moved.contains(&v_id) { return Err(self.fail("cannot move the vector being iterated (a move of it happens in this loop)")); }
        self.close_loop_moves(base, moved_before, loop_offset)?;
        // Per-iteration element binding, then the user's body.
        let element = match elem_ty {
            // A field-receiver element (`self.parts[i]`): the VecIndexOf
            // expression form, view-typed for strings (slice 121).
            _ if field.is_some() => {
                let (base, fname, fty) = field.clone().expect("the field form carries its pieces");
                let core = Expr::VecIndexOf(
                    Box::new(Expr::Field(base, fname, fty)),
                    Box::new(Expr::Variable(counter, Type::Int(IntTy::I64), line, col)),
                    line, col, storage_elem,
                );
                match elem_ty {
                    Type::VectorRef(_) | Type::StructRef(_) => Expr::BorrowAs(Box::new(core), false, line, col),
                    _ => core,
                }
            }
            // A fixed-array element is a Copy value read by the loop counter;
            // the length is the type's constant, not a runtime len().
            _ if array_len.is_some() => {
                let len = array_len.expect("an array loop carries its length");
                Expr::Index(v_id, len, Box::new(Expr::Variable(counter, Type::Int(IntTy::I64), line, col)), line, col, storage_elem)
            }
            // A slice element reads through the fat pointer; the storage
            // element comes from the slice type, not the binding's view type.
            // An owned slice element binds through the same in-place address
            // the vector loop uses; string elements stay value-shaped views.
            _ if matches!(first_ty, Type::Slice(_) | Type::SliceMut(_)) => {
                let index = Expr::SliceIndex(v_id, Box::new(Expr::Variable(counter, Type::Int(IntTy::I64), line, col)), line, col, storage_elem);
                if matches!(elem_ty, Type::VectorRef(_) | Type::StructRef(_)) {
                    Expr::BorrowAs(Box::new(index), false, line, col)
                } else {
                    index
                }
            }
            Type::StrView => Expr::StrVecIndex(v_id, Box::new(Expr::Variable(counter, Type::Int(IntTy::I64), line, col)), line, col, by_ref),
            // An owned element binds as a reference to the element's storage
            // (`&vec` for a nested vector): the loop variable never owns or
            // releases the inner value, and mutation through it is rejected
            // by the binding's type.
            Type::VectorRef(inner) => Expr::BorrowAs(
                Box::new(Expr::VecIndex(v_id, Box::new(Expr::Variable(counter, Type::Int(IntTy::I64), line, col)), line, col, matches!(first_ty, Type::VectorRef(_)), Type::Vector(inner))),
                false, line, col,
            ),
            // An owned struct element binds the same way (`&Struct`).
            Type::StructRef(sid) => Expr::BorrowAs(
                Box::new(Expr::VecIndex(v_id, Box::new(Expr::Variable(counter, Type::Int(IntTy::I64), line, col)), line, col, matches!(first_ty, Type::VectorRef(_)), Type::Struct(sid))),
                false, line, col,
            ),
            _ => Expr::VecIndex(v_id, Box::new(Expr::Variable(counter, Type::Int(IntTy::I64), line, col)), line, col, matches!(first_ty, Type::VectorRef(_)), elem_ty),
        };
        body.insert(0, Statement::Declare(var, element));
        let guard_container = first.clone();
        let end_init = match array_len {
            Some(len) => Expr::Number(len as i64),
            None => Expr::Len(Box::new(first), line, col),
        };
        result.push(Statement::Declare(end_var, end_init));
        result.push(Statement::Declare(counter, Expr::Number(0)));
        let guard = self.bindings.next_var;
        self.bindings.next_var += 1;
        result.push(Statement::LoopBorrow(guard, guard_container, line, col));
        result.push(Statement::For(counter, end_var, body, label, line, col));
        result.push(Statement::LoopRelease(guard));
        Ok(())
    }

    pub(super) fn lower_scalar_loop_body(
        &mut self,
        body: &[ae_syntax::statement::Statement],
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
        label: Option<usize>,
    ) -> Result<Vec<Statement>, ae_span::Diagnostic> {
        self.guards.loop_depth += 1;
        self.guards.loop_labels.push(label);
        let base = self.bindings.scopes.len();
        self.guards.loop_scopes.push(base);
        let result = self.lower_scalar_statements(body, slots);
        self.guards.loop_scopes.pop();
        self.guards.loop_labels.pop();
        self.guards.loop_depth -= 1;
        result
    }

    pub(super) fn lower_scalar_range_bound(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Expr, ae_span::Diagnostic> {
        let (value, ty) = self.lower_scalar_body_expression(expression, slots)?;
        self.seek_scalar_offset(expression.range.end);
        if ty != Type::Int(IntTy::I64) {
            return Err(self.fail("range bounds must be i64"));
        }
        Ok(value)
    }

    pub(super) fn lower_scalar_condition(
        &mut self,
        condition: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Expr, ae_span::Diagnostic> {
        let (value, ty) = self.lower_scalar_body_expression(condition, slots)?;
        self.seek_scalar_offset(condition.range.end);
        if ty != Type::Bool {
            return Err(self.fail("condition must be a boolean expression").with_code("E0205"));
        }
        Ok(value)
    }

    // A loop body runs again, so a value moved out of a variable declared
    // outside the loop must be re-initialized before the body ends; otherwise
    // the next iteration would read a moved-from handle. Without a fixed point
    // over the body (ADR-20) the move is rejected instead of guessed at.
    pub(super) fn close_loop_moves(&mut self, _base: usize, before: std::collections::HashSet<usize>, _offset: usize) -> Result<(), ae_span::Diagnostic> {
        // Loop-carried moves are rejected by `ae-mir::borrowck` on the second
        // iteration; restore the pre-loop move set so later statements lower.
        self.legacy_borrow.moved = before;
        Ok(())
    }

    // break/continue leave the loop body: only owned values declared inside it die.
    pub(super) fn loop_local_owned(&self) -> Vec<(usize, Type)> {
        let base = *self.guards.loop_scopes.last().unwrap_or(&0);
        self.bindings.scopes[base.min(self.bindings.scopes.len())..].iter().rev().flat_map(|s| s.iter().rev()).filter(|(_, ty)| self.is_owned(*ty)).map(|&(id, ty)| (id, ty)).collect()
    }

}

/// The type a `for` variable takes for an element: a string, an owned nested
/// vector and an owned struct bind as views (the container keeps the
/// storage), every other element binds as its value.
impl Parser<'_> {
    fn loop_element_binding(&self, elem: Type) -> Type {
        match elem {
            Type::String => Type::StrView,
            Type::Vector(inner) => Type::VectorRef(inner),
            Type::Struct(sid) if !self.tables.structs[sid].is_copy => Type::StructRef(sid),
            other => other,
        }
    }
}
