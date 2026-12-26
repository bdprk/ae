//! Assignment lowering (field stores, container/array index stores, and variable assignment).

use std::collections::HashMap;
use std::ops::Range;

use crate::frontend::context::TypeDisplay;
use crate::frontend::lower_expr::{FieldChain, resolve_field_chain};
use crate::frontend::parser::moved_self_assignment_hint;
use crate::frontend::route_body_stmt::compound_assignment_operator;
use crate::frontend::{
    Expr, FieldMove, IntTy, Kind, MapKind, MapPlace, Parser, Statement, Type,
    map_element_ty, map_kind_of,
};

impl<'a> Parser<'a> {
    pub(super) fn lower_pointer_store_statement(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        pointer: &str,
        pointer_range: &Range<usize>,
        value: &ae_syntax::expression::Expression,
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        self.seek_scalar_offset(statement.range.start);
        let (line, column) = self.position();
        let (slot, ty) = self.resolved_slot(
            self.resolved_expressions()
                .scalar_writes
                .get(&pointer_range.start),
            slots,
            pointer_range.start,
            pointer,
        )?;
        self.seek_scalar_offset(pointer_range.end);
        let pointee = self.pointer_store_pointee(pointer, Some(ty), line)?;
        let (lowered, actual) = self.lower_scalar_body_expression(value, slots)?;
        self.seek_scalar_offset(value.range.end);
        self.check_pointer_store_value(actual, pointee)?;
        self.take(Kind::Semi)?;
        Ok(Statement::PtrStore(slot, lowered, line, column))
    }

    pub(super) fn lower_assign_statement(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        target: &ae_syntax::expression::Expression,
        operator: &Kind,
        value: &ae_syntax::expression::Expression,
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        if matches!(
            target.kind,
            ae_syntax::expression::ExpressionKind::Field { .. }
        ) {
            // A field store writes through a `&mut` receiver or into
            // an owned local struct; the receiver may be a nested
            // field chain (`a.m.x = 2`). Codegen picks `.`/`->` from
            // the root type at every level.
            let FieldChain {
                root: root_name,
                slot,
                root_ty,
                path,
            } = resolve_field_chain(self, target)?;
            // Writing into a moved value is a use of it, exactly like
            // reading it (the whole-variable assignment above is the
            // re-initialization form and stays allowed).
            let (last_name, field) = path.last().cloned().expect("a field chain has a field");
            if let Type::StructRef(_) = root_ty {
                if !self
                    .bindings
                    .names
                    .get(&root_name)
                    .is_some_and(|&(_, mutable, _)| mutable)
                {
                    self.seek_scalar_offset(target.range.start);
                    let diagnostic = self
                        .fail(&format!("cannot assign to immutable variable '{root_name}'"))
                        .with_code("E0103");
                    return Err(self.immutable_binding_error(diagnostic, slot));
                }
                // Point at the end of the root name, the cursor
                // position the typed store's rejection used.
                let mut root_node = target;
                while let ae_syntax::expression::ExpressionKind::Field { base, .. } =
                    &root_node.kind
                {
                    root_node = base;
                }
                self.seek_scalar_offset(root_node.range.end);
                return Err(self.fail(&format!(
                    "cannot write through '{root_name}': struct borrows are read-only in this version"
                )).with_code("E0105"));
            }
            if matches!(root_ty, Type::Struct(_)) && !self.bindings.names[&root_name].1 {
                self.seek_scalar_offset(target.range.start);
                let diagnostic = self
                    .fail(&format!("cannot assign to immutable variable '{root_name}'"))
                    .with_code("E0103");
                return Err(self.immutable_binding_error(diagnostic, slot));
            }
            let compound = compound_assignment_operator(operator);
            if let Some(op) = &compound {
                self.check_compound_assignment(field, op)?;
            }
            self.seek_scalar_offset(value.range.start);
            let (line, column) = self.position();
            let previous_probe = self.legacy_borrow.field_move_probe;
            self.legacy_borrow.field_move_probe = true;
            let lowered = self.lower_scalar_body_expression(value, slots);
            self.legacy_borrow.field_move_probe = previous_probe;
            let (lowered_value, actual) = lowered?;
            // An owned value moves into the field; the source slot is
            // forfeited, exactly like a struct literal field.
            if self.is_owned(actual)
                && let Expr::Variable(source, ..) = &lowered_value
            {
                self.legacy_borrow.moved.insert(*source);
            }
            // ADR-0250 assignment rung: an owned field on the right side
            // moves into the written field; only that leaf leaves the
            // source struct.
            let field_move = if compound.is_none()
                && self.is_owned(actual)
                && matches!(
                    &value.kind,
                    ae_syntax::expression::ExpressionKind::Field { .. }
                ) {
                match Self::field_move_place(&lowered_value) {
                    Some((source, source_ty, move_path)) => {
                        self.validate_field_move(source_ty, &move_path, value.range.start)?;
                        self.validate_field_move_destination(
                            slot,
                            &path,
                            source,
                            &move_path,
                            value.range.start,
                        )?;
                        self.legacy_borrow.partial_moves.record_path(source, &move_path);
                        Some(FieldMove {
                            source,
                            path: move_path,
                        })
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
            self.seek_scalar_offset(statement.range.end);
            self.check_field_value_type(&last_name, field, actual, None)?;
            // `c.n += 5` stores `c.n + 5`: the field read is applied
            // in place, walking the same chain.
            let stored = match compound {
                Some(op) => {
                    let mut place = Expr::Variable(slot, root_ty, line, column);
                    for (name, fty) in &path {
                        place = Expr::Field(Box::new(place), name.clone(), *fty);
                    }
                    Expr::Binary(Box::new(place), op, Box::new(lowered_value), line, column, field)
                }
                None => lowered_value,
            };
            return Ok(Statement::FieldStore(
                slot,
                path,
                field,
                stored,
                root_ty,
                field_move,
            ));
        }
        if let ae_syntax::expression::ExpressionKind::Index { base, index } = &target.kind {
            return self.lower_index_assign_statement(statement, base, index, value, slots);
        }
        let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(name)) = &target.kind else {
            unreachable!("scalar assignment eligibility");
        };
        let (slot, ty) = self.resolved_slot(
            self.resolved_expressions()
                .scalar_writes
                .get(&target.range.start),
            slots,
            target.range.start,
            name,
        )?;
        if !self.bindings.names[name].1 {
            self.seek_scalar_offset(target.range.start);
            let diagnostic = self
                .fail(&format!("cannot assign to immutable variable '{name}'"))
                .with_code("E0103");
            return Err(self.immutable_binding_error(diagnostic, slot));
        }
        // A `&mut` borrow is a view of the caller's storage: writing
        // the binding itself would re-point the view. Fields are the
        // writable surface, exactly as the typed route says.
        if matches!(ty, Type::StructMut(_)) {
            // The typed route points at the `=` after the name.
            self.seek_scalar_offset(target.range.end);
            return Err(self.fail(&format!(
                "cannot assign to '{name}' itself through a '&mut' borrow; write its fields instead"
            )).with_code("E0105"));
        }
        // Writing an owned value while a view of it may still be read
        // frees the bytes the view points at. A string's view
        // conflicts defer to the graph's ordered adjudication (the
        // typed rule); every other owned type rejects on sight.
        self.seek_scalar_offset(target.range.start);
        let (target_line, target_column) = self.position();
        self.seek_scalar_offset(target.range.end);
        let compound = compound_assignment_operator(operator);
        if let Some(op) = &compound {
            self.check_compound_assignment(ty, op)?;
        }
        self.seek_scalar_offset(value.range.start);
        let (line, column) = self.position();
        // The right-hand side may not consume the target itself.
        // Assigning to an already-moved variable is a legal
        // re-initialization, so the flag clears either way.
        let moved_before = self.legacy_borrow.moved.contains(&slot);
        // B2: an empty vector literal assigned to a typed vector
        // takes its element type from the target binding.
        let (raw, raw_ty) = if let ae_syntax::expression::ExpressionKind::Vector(elements) =
            &value.kind
            && elements.is_empty()
            && let Type::Vector(_) = ty
        {
            (Expr::VecLit(Vec::new(), ty, line, column), ty)
        } else {
            let previous_probe = self.legacy_borrow.field_move_probe;
            self.legacy_borrow.field_move_probe = true;
            let lowered = self.lower_scalar_body_expression(value, slots);
            self.legacy_borrow.field_move_probe = previous_probe;
            lowered?
        };
        let (rhs, rhs_ty) = self.coerce_to_fn(raw, raw_ty, ty, &format!("cannot assign to '{name}'"))?;
        // An owned right-hand side moves into the target: the source
        // slot's Frees is trimmed, and assigning the target to itself
        // fails as a same-statement move (the typed rule).
        if self.is_owned(rhs_ty)
            && let Expr::Variable(source, ..) = &rhs
        {
            self.seek_scalar_offset(value.range.end);
            self.legacy_borrow.moved.insert(*source);
        }
        // ADR-0250 assignment rung: `dest = source.path` moves one owned
        // field out of a local struct into the existing binding. Only that
        // leaf is forfeited; the source's remaining fields release at scope
        // exit and the binding itself may not move afterwards.
        let field_move = if compound.is_none()
            && self.is_owned(rhs_ty)
            && matches!(
                &value.kind,
                ae_syntax::expression::ExpressionKind::Field { .. }
            ) {
            match Self::field_move_place(&rhs) {
                Some((source, source_ty, move_path)) => {
                    self.validate_field_move(source_ty, &move_path, value.range.start)?;
                    self.validate_field_move_destination(
                        slot,
                        &[],
                        source,
                        &move_path,
                        value.range.start,
                    )?;
                    self.legacy_borrow.partial_moves.record_path(source, &move_path);
                    Some(FieldMove {
                        source,
                        path: move_path,
                    })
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
        self.seek_scalar_offset(statement.range.end);
        // `s += view` concatenates the view's bytes: the concat copies a
        // non-owned operand, so the target keeps its ownership rules.
        let compound_plus_view = matches!(compound, Some(Kind::Plus))
            && ty == Type::String
            && rhs_ty == Type::StrView;
        if !compound_plus_view {
            self.check_assignment_type(name, ty, rhs_ty, Some(&value.range))?;
        }
        let consumed_target = self.legacy_borrow.moved.contains(&slot) && !moved_before;
        if consumed_target {
            return Err(moved_self_assignment_hint(self.binding_label(
                self.error_at(
                    target.range.start,
                    &format!("cannot assign to '{name}' because it was moved in the same statement"),
                )
                .with_code("E0102"),
                slot,
            )));
        }
        self.legacy_borrow.moved.remove(&slot);
        // The fresh value owns all its places again: a reassigned
        // vector/struct has no moved fields or elements left.
        self.legacy_borrow.partial_moves.clear(slot);
        let value = if let Some(op) = compound {
            let lhs = Expr::Variable(slot, ty, line, column);
            Expr::Binary(Box::new(lhs), op, Box::new(rhs), line, column, ty)
        } else {
            rhs
        };
        // Overwriting an owned value releases the old one first (the
        // Assign codegen's flag); scalars need no release.
        match field_move {
            Some(field_move) => Ok(Statement::AssignFromField {
                dest: slot,
                value,
                field_move,
            }),
            None => Ok(Statement::Assign(
                slot,
                value,
                self.is_owned(ty),
                target_line,
                target_column,
            )),
        }
    }


}

mod index;
