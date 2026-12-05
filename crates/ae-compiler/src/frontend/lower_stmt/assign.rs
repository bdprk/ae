//! Assignment lowering (field stores, container/array index stores, and variable assignment).

use std::collections::HashMap;
use std::ops::Range;

use crate::frontend::context::TypeDisplay;
use crate::frontend::lower_expr::{FieldChain, resolve_field_chain};
use crate::frontend::parser::{moved_self_assignment_hint, moved_value_hint};
use crate::frontend::route_body_stmt::compound_assignment_operator;
use crate::frontend::{
    Expr, IntTy, Kind, MapKind, MapPlace, Parser, Statement, Type, codegen, map_element_ty,
    map_kind_of,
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
            if self.legacy_borrow.moved.contains(&slot) {
                return Err(moved_value_hint(self.binding_label(
                    self.fail(&format!("cannot use '{root_name}' because it was moved"))
                        .with_code("E0102"),
                    slot,
                )));
            }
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
            let (value, actual) = self.lower_scalar_body_expression(value, slots)?;
            // An owned value moves into the field; the source slot is
            // forfeited, exactly like a struct literal field.
            if self.is_owned(actual)
                && let Expr::Variable(source, ..) = &value
            {
                self.check_variable_move(*source)?;
                self.legacy_borrow.moved.insert(*source);
            }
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
                    Expr::Binary(Box::new(place), op, Box::new(value), line, column, field)
                }
                None => value,
            };
            return Ok(Statement::FieldStore(slot, path, field, stored, root_ty));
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
        if self.is_owned(ty) && self.is_borrowed(slot) {
            if !(matches!(ty, Type::String) && self.all_borrows_are_views(slot)) {
                self.seek_scalar_offset(target.range.end);
                return Err(self.fail(&format!("cannot assign to '{name}' while it is borrowed")).with_code("E0105"));
            }
            self.legacy_borrow.deferred_write_conflicts
                .push((slot, target.range.start, name.clone(), "assign to", None));
        }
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
            self.lower_scalar_body_expression(value, slots)?
        };
        let (rhs, rhs_ty) = self.coerce_to_fn(raw, raw_ty, ty, &format!("cannot assign to '{name}'"))?;
        // An owned right-hand side moves into the target: the source
        // slot's Frees is trimmed, and assigning the target to itself
        // fails as a same-statement move (the typed rule).
        if self.is_owned(rhs_ty)
            && let Expr::Variable(source, ..) = &rhs
        {
            self.seek_scalar_offset(value.range.end);
            self.check_variable_move(*source)?;
            self.legacy_borrow.moved.insert(*source);
        }
        self.seek_scalar_offset(statement.range.end);
        self.check_assignment_type(name, ty, rhs_ty, Some(&value.range))?;
        if self.legacy_borrow.moved.contains(&slot) && !moved_before {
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
        Ok(Statement::Assign(slot, value, self.is_owned(ty)))
    }

    fn lower_index_assign_statement(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        base: &ae_syntax::expression::Expression,
        index: &ae_syntax::expression::Expression,
        value: &ae_syntax::expression::Expression,
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Statement, ae_span::Diagnostic> {
        // An array element store (`a[i] = v`): eligibility
        // confirmed a resolved array binding and the plain
        // operator. The checks mirror the typed store: the
        // binding must be mutable (E0103), the index and the
        // element must be i64 (E0201 for the index). A container
        // held in a struct field (`p.table[k] = v`) resolves the
        // field's declared type and keeps the field as the place.
        let (slot, ty, root_name, field_place, field_base_ty) =
            if let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(name)) = &base.kind {
                let def = self
                    .resolved_expressions()
                    .scalar_writes
                    .get(&base.range.start)
                    .or_else(|| self.resolved_expressions().scalar_reads.get(&base.range.start))
                    .copied()
                    .ok_or_else(|| {
                        self.error_at(base.range.start, &format!("unknown variable '{name}'"))
                            .with_code("E0101")
                    })?;
                let (slot, ty) = self.resolved_slot(Some(&def), slots, base.range.start, name)?;
                (slot, ty, name.clone(), None, None)
            } else if matches!(base.kind, ae_syntax::expression::ExpressionKind::Field { .. }) {
                let FieldChain {
                    root: root_name,
                    slot,
                    root_ty,
                    path,
                } = resolve_field_chain(self, base)?;
                let field_ty = path
                    .last()
                    .map(|(_, ty)| *ty)
                    .expect("a field chain has a field");
                (slot, field_ty, root_name, Some(path), Some(root_ty))
            } else {
                return Err(self.error_at(base.range.start, "an index store needs a named container"));
            };
        // `m[key] = v` inserts or overwrites in a map: the key is
        // copied by the runtime, the value must match the map's
        // element type, and the store is statement-scoped.
        if matches!(ty, Type::MapOf(_)) {
            let kind = map_kind_of(ty, self.tables.ctx);
            if !self.bindings.names[&root_name].1 {
                self.seek_scalar_offset(base.range.start);
                let diagnostic = self
                    .fail(&format!("cannot assign to immutable variable '{root_name}'"))
                    .with_code("E0103");
                return Err(self.immutable_binding_error(diagnostic, slot));
            }
            if self.is_borrowed(slot) {
                self.seek_scalar_offset(base.range.end);
                return Err(self.fail(&format!("cannot modify '{root_name}' while it is borrowed")));
            }
            self.seek_scalar_offset(base.range.end);
            let (line, column) = self.position();
            let (key, key_ty) = self.lower_scalar_body_expression(index, slots)?;
            let declared_key = match ty {
                Type::MapOf(id) => self.tables.ctx.map_types(id).0,
                _ => Type::String,
            };
            let key_ok = match declared_key {
                Type::String => matches!(key_ty, Type::String | Type::StrView),
                Type::Int(IntTy::I64) => key_ty == Type::Int(IntTy::I64),
                _ => false,
            };
            if !key_ok {
                self.seek_scalar_offset(index.range.end);
                let expected = if matches!(declared_key, Type::Int(_)) { "i64" } else { "string" };
                return Err(self.fail(&format!("map keys must be {expected}")));
            }
            let (stored, value_ty) = self.lower_scalar_body_expression(value, slots)?;
            // A view is an acceptable string value: the runtime
            // copies it into the map's own storage.
            let accepted = if matches!(kind, MapKind::Str | MapKind::IStr) {
                matches!(value_ty, Type::String | Type::StrView)
            } else {
                value_ty == map_element_ty(kind)
            };
            if !accepted {
                self.seek_scalar_offset(value.range.end);
                return Err(self.fail(&format!(
                    "map values must be {}",
                    map_element_ty(kind).name(self.tables.ctx)
                )));
            }
            self.seek_scalar_offset(value.range.end);
            self.take(Kind::Semi)?;
            let place = match field_place {
                // A one-field map place keeps its dedicated C spelling. A
                // deeper chain (`a.m.counts[k] = v`) is a field path: the
                // lowering already resolved every step's declared type, and
                // the C text joins the names (`v0.m.counts`).
                Some(field)
                    if field.len() == 1
                        && matches!(field_base_ty, Some(Type::StructMut(_) | Type::StructRef(_))) =>
                {
                    MapPlace::FieldPtr(slot, field[0].0.clone(), kind)
                }
                Some(field) if field.len() == 1 => MapPlace::Field(slot, field[0].0.clone(), kind),
                Some(field) => {
                    let pointer_root = matches!(field_base_ty, Some(Type::StructMut(_) | Type::StructRef(_)));
                    MapPlace::FieldPath(slot, field.iter().map(|(name, _)| name.clone()).collect(), pointer_root, kind)
                }
                None => MapPlace::Var(slot, kind),
            };
            return Ok(Statement::MapPut(place, key, stored, line, column));
        }
        if let Type::Vector(vec_id) = ty {
            let elem_ty = self.tables.ctx.vector_elem(vec_id);

            // A vector element store: overwriting a string element
            // releases the old one, so a live borrow blocks it
            // (the typed store's rule).
            if !self.bindings.names[&root_name].1 {
                self.seek_scalar_offset(base.range.start);
                let diagnostic = self
                    .fail(&format!("cannot assign to immutable variable '{root_name}'"))
                    .with_code("E0103");
                return Err(self.immutable_binding_error(diagnostic, slot));
            }
            if self.is_borrowed(slot) {
                self.seek_scalar_offset(base.range.end);
                return Err(self.fail(&format!("cannot modify '{root_name}' while it is borrowed")));
            }
            self.seek_scalar_offset(base.range.end);
            let (line, column) = self.position();
            let (element_index, index_ty) = self.lower_scalar_body_expression(index, slots)?;
            if index_ty != Type::Int(IntTy::I64) {
                self.seek_scalar_offset(index.range.end);
                return Err(self.fail("vector index must be an integer"));
            }
            let (stored, value_ty) = self.lower_scalar_body_expression(value, slots)?;
            let matches_element = if elem_ty == Type::String {
                matches!(value_ty, Type::String | Type::StrView)
            } else {
                value_ty == elem_ty
            };
            if !matches_element {
                self.seek_scalar_offset(value.range.end);
                let expected = elem_ty.name(self.tables.ctx);
                return Err(self.fail(&format!("vector elements must be {expected}")));
            }
            // A value store moves an owned string into the slot;
            // a view store only borrows it.
            if self.is_owned(value_ty)
                && let Expr::Variable(source, ..) = &stored
            {
                if *source == slot {
                    self.seek_scalar_offset(value.range.end);
                    return Err(self.fail("cannot assign a vector into its own element"));
                }
                self.legacy_borrow.moved.insert(*source);
            }
            // An owned field cannot be moved out of its struct.
            if self.is_owned(value_ty)
                && matches!(
                    &value.kind,
                    ae_syntax::expression::ExpressionKind::Field { .. }
                ) {
                self.seek_scalar_offset(value.range.end);
                return Err(self.fail("cannot move a field out of a struct; use it where a borrow works").with_code("E0106"));
            }
            self.seek_scalar_offset(value.range.end);
            self.take(Kind::Semi)?;
            if let Some(field) = &field_place {
                let view = value_ty == Type::StrView || codegen::string_expr_is_view(&stored);
                let base_ty = field_base_ty.expect("a field place carries its root type");
                return Ok(Statement::VecStoreField(
                    slot,
                    field.clone(),
                    base_ty,
                    element_index,
                    stored,
                    elem_ty,
                    view,
                    line,
                    column,
                ));
            }
            return Ok(match elem_ty {
                Type::String => Statement::StrVecStore(
                    slot,
                    element_index,
                    stored,
                    line,
                    column,
                    value_ty == Type::StrView,
                ),
                _ => Statement::GVecStore(slot, element_index, stored, elem_ty, line, column),
            });
        }
        // A store through a mutable slice parameter (`m[i] = x`, ADR-0236
        // rung 4). The parameter is already an exclusive borrow,
        // so the owner's mutability was checked at the call site;
        // only Copy elements are writable in this rung.
        if let Type::SliceMut(slice_id) = ty {
            let elem_ty = self.tables.ctx.slice_elem(slice_id);
            if self.is_owned(elem_ty) {
                self.seek_scalar_offset(base.range.start);
                return Err(self.fail(
                    "storing through a mutable slice of owned elements is not supported yet",
                ));
            }
            self.seek_scalar_offset(base.range.end);
            let (line, column) = self.position();
            let (element_index, index_ty) = self.lower_scalar_body_expression(index, slots)?;
            if index_ty != Type::Int(IntTy::I64) {
                self.seek_scalar_offset(index.range.end);
                return Err(self.fail("vector index must be an integer"));
            }
            let (stored, value_ty) = self.lower_scalar_body_expression(value, slots)?;
            if value_ty != elem_ty {
                self.seek_scalar_offset(value.range.end);
                return Err(self.fail(&format!(
                    "slice elements must be {}",
                    elem_ty.name(self.tables.ctx)
                )));
            }
            self.seek_scalar_offset(value.range.end);
            self.take(Kind::Semi)?;
            return Ok(Statement::SliceStore(
                slot,
                element_index,
                stored,
                elem_ty,
                line,
                column,
            ));
        }
        if matches!(ty, Type::Slice(_)) {
            self.seek_scalar_offset(base.range.start);
            return Err(self.fail(
                "a read-only slice cannot be written; take the parameter as '&mut [T]'",
            ));
        }
        let Type::ArrayOf(elem_id, len) = ty else {
            unreachable!("resolved array store");
        };
        let expected_ty = self.tables.ctx.array_elem(elem_id);
        if !self.bindings.names[&root_name].1 {
            self.seek_scalar_offset(base.range.start);
            let diagnostic = self
                .fail(&format!("cannot assign to immutable variable '{root_name}'"))
                .with_code("E0103");
            return Err(self.immutable_binding_error(diagnostic, slot));
        }
        // An array being iterated (`for x in a`) or borrowed for a
        // call is borrowed for the store's duration too: the same
        // rule the vector store applies.
        if self.is_borrowed(slot) {
            self.seek_scalar_offset(base.range.end);
            return Err(self.fail(&format!("cannot modify '{root_name}' while it is borrowed")));
        }
        self.seek_scalar_offset(base.range.end);
        let (line, column) = self.position();
        let element_index = self.lower_scalar_array_index(index, slots)?;
        self.seek_scalar_offset(value.range.start);
        let (element, element_ty) = self.lower_scalar_body_expression(value, slots)?;
        if element_ty != expected_ty {
            self.seek_scalar_offset(value.range.end);
            return Err(self.fail(&format!(
                "array element type mismatch: expected {}, found {}",
                expected_ty.name(self.tables.ctx),
                element_ty.name(self.tables.ctx)
            )));
        }
        self.seek_scalar_offset(statement.range.end);
        Ok(Statement::Store(
            slot,
            len,
            element_index,
            element,
            line,
            column,
            expected_ty,
        ))
    }

    /// A fixed array is a Copy value: `a = b;` and `a = [..];` copy it
    /// element by element, and `a[i] += v;` is a read-modify-write with the
    /// index evaluated once. Returning `None` leaves the statement to the
    /// ordinary scalar path.
    pub(in crate::frontend) fn lower_array_assignment(
        &mut self,
        statement: &ae_syntax::statement::Statement,
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Option<Vec<Statement>>, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        use ae_syntax::statement::StatementKind;
        let StatementKind::Assign {
            target,
            operator,
            value,
        } = &statement.kind
        else {
            return Ok(None);
        };
        if let ExpressionKind::Atom(Kind::Ident(name)) = &target.kind {
            let Some(&(slot, ty)) = self
                .resolved_expressions()
                .scalar_writes
                .get(&target.range.start)
                .and_then(|def| slots.get(def))
            else {
                return Ok(None);
            };
            let Type::ArrayOf(elem_id, len) = ty else {
                return Ok(None);
            };
            if !self.bindings.names.get(name).is_some_and(|&(_, mutable, _)| mutable) {
                self.seek_scalar_offset(target.range.start);
                let diagnostic = self
                    .fail(&format!("cannot assign to immutable variable '{name}'"))
                    .with_code("E0103");
                return Err(self.immutable_binding_error(diagnostic, slot));
            }
            if self.is_borrowed(slot) {
                self.seek_scalar_offset(target.range.end);
                return Err(self.fail(&format!("cannot modify '{name}' while it is borrowed")));
            }
            let elem_ty = self.tables.ctx.array_elem(elem_id);
            self.seek_scalar_offset(value.range.start);
            let (line, column) = self.position();
            let mut statements = Vec::with_capacity(len + 1);
            let mut stores = Vec::with_capacity(len);
            match &value.kind {
                ExpressionKind::Atom(Kind::Ident(_)) => {
                    let Some(&(source_slot, source_ty)) = self
                        .resolved_expressions()
                        .scalar_reads
                        .get(&value.range.start)
                        .and_then(|def| slots.get(def))
                    else {
                        return Ok(None);
                    };
                    let Type::ArrayOf(source_elem, source_len) = source_ty else {
                        self.seek_scalar_offset(value.range.start);
                        return Err(self.fail(&format!(
                            "cannot assign {} to an array",
                            source_ty.name(self.tables.ctx)
                        )));
                    };
                    if source_elem != elem_id || source_len != len {
                        self.seek_scalar_offset(value.range.start);
                        return Err(self.fail(&format!(
                            "array type mismatch: expected {}, found {}",
                            ty.name(self.tables.ctx),
                            source_ty.name(self.tables.ctx)
                        )));
                    }
                    for index in 0..len {
                        stores.push(Statement::Store(
                            slot,
                            len,
                            Expr::Number(index as i64),
                            Expr::Index(
                                source_slot,
                                len,
                                Box::new(Expr::Number(index as i64)),
                                line,
                                column,
                                elem_ty,
                            ),
                            line,
                            column,
                            elem_ty,
                        ));
                    }
                }
                ExpressionKind::Array(elements) => {
                    if elements.len() != len {
                        self.seek_scalar_offset(value.range.start);
                        return Err(self.fail(&format!(
                            "array length mismatch: expected {len}, found {}",
                            elements.len()
                        )));
                    }
                    // Evaluate every element before the first store:
                    // `a = [a[1], a[0]]` must not observe a half-written array.
                    let mut temps = Vec::with_capacity(elements.len());
                    for element in elements {
                        let end = element.range.end;
                        let (element, element_ty) =
                            self.lower_scalar_body_expression(element, slots)?;
                        if element_ty != elem_ty {
                            self.seek_scalar_offset(end);
                            return Err(self.fail(&format!(
                                "array element type mismatch: expected {}, found {}",
                                elem_ty.name(self.tables.ctx),
                                element_ty.name(self.tables.ctx)
                            )));
                        }
                        let temp = self.bindings.next_var;
                        self.bindings.next_var += 1;
                        statements.push(Statement::Declare(temp, element));
                        temps.push(temp);
                    }
                    for (index, temp) in temps.into_iter().enumerate() {
                        stores.push(Statement::Store(
                            slot,
                            len,
                            Expr::Number(index as i64),
                            Expr::Variable(temp, elem_ty, line, column),
                            line,
                            column,
                            elem_ty,
                        ));
                    }
                }
                _ => return Ok(None),
            }
            statements.extend(stores);
            self.seek_scalar_offset(statement.range.end);
            return Ok(Some(statements));
        }
        let ExpressionKind::Index { base, index } = &target.kind else {
            return Ok(None);
        };
        let ExpressionKind::Atom(Kind::Ident(name)) = &base.kind else {
            return Ok(None);
        };
        let Some(op) = compound_assignment_operator(operator) else {
            return Ok(None);
        };
        let Some(&(slot, ty)) = self
            .resolved_expressions()
            .scalar_writes
            .get(&base.range.start)
            .and_then(|def| slots.get(def))
        else {
            return Ok(None);
        };
        let Type::ArrayOf(elem_id, len) = ty else {
            return Ok(None);
        };
        if !self.bindings.names.get(name).is_some_and(|&(_, mutable, _)| mutable) {
            self.seek_scalar_offset(base.range.start);
            let diagnostic = self
                .fail(&format!("cannot assign to immutable variable '{name}'"))
                .with_code("E0103");
            return Err(self.immutable_binding_error(diagnostic, slot));
        }
        if self.legacy_borrow.moved.contains(&slot) {
            return Err(moved_value_hint(self.binding_label(
                self.fail(&format!("cannot use '{name}' because it was moved"))
                    .with_code("E0102"),
                slot,
            )));
        }
        if self.is_borrowed(slot) {
            self.seek_scalar_offset(base.range.end);
            return Err(self.fail(&format!("cannot modify '{name}' while it is borrowed")));
        }
        self.seek_scalar_offset(base.range.end);
        self.check_compound_assignment(self.tables.ctx.array_elem(elem_id), &op)?;
        let elem_ty = self.tables.ctx.array_elem(elem_id);
        let index_expr = self.lower_scalar_array_index(index, slots)?;
        self.seek_scalar_offset(value.range.start);
        let (line, column) = self.position();
        let (value_expr, value_ty) = self.lower_scalar_body_expression(value, slots)?;
        if value_ty != elem_ty {
            self.seek_scalar_offset(value.range.end);
            return Err(self.fail(&format!(
                "array element type mismatch: expected {}, found {}",
                elem_ty.name(self.tables.ctx),
                value_ty.name(self.tables.ctx)
            )));
        }
        // The index is lowered once into a hidden local, so the read and the
        // store observe the same position even when the index has effects.
        let index_slot = self.bindings.next_var;
        self.bindings.next_var += 1;
        let read = Expr::Index(
            slot,
            len,
            Box::new(Expr::Variable(
                index_slot,
                Type::Int(IntTy::I64),
                line,
                column,
            )),
            line,
            column,
            elem_ty,
        );
        let combined = Expr::Binary(Box::new(read), op, Box::new(value_expr), line, column, elem_ty);
        self.seek_scalar_offset(statement.range.end);
        Ok(Some(vec![
            Statement::Declare(index_slot, index_expr),
            Statement::Store(
                slot,
                len,
                Expr::Variable(index_slot, Type::Int(IntTy::I64), line, column),
                combined,
                line,
                column,
                elem_ty,
            ),
        ]))
    }
}
