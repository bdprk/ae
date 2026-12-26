use super::*;

impl<'a> Parser<'a> {
    pub(super) fn lower_index_assign_statement(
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
            // A moved map is dead: a store through it must fail here, before
            // the MIR borrow check sees the disagreement.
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
            // A moved vector is dead: storing into one of its elements must
            // fail here, before the CFG move walk sees a disagreement.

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
                let view = value_ty == Type::StrView || crate::frontend::expr_type::string_expr_is_view(&stored);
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
}
