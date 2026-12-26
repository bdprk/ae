use super::*;

impl<'a> Parser<'a> {
    /// The concrete element type of a literal aggregate binding, as far as
    /// the body-route prepass can name it statelessly: scalar and struct
    /// literals plus earlier locals. This answers field chains rooted at an
    /// index before the lowering declares the binding; the lowering's own
    /// element check stays authoritative.
    pub(super) fn prepared_literal_element_type(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        local_structs: &HashMap<String, Type>,
    ) -> Option<Type> {
        use ae_syntax::expression::ExpressionKind;
        match &expression.kind {
            ExpressionKind::Group(inner) => self.prepared_literal_element_type(inner, local_structs),
            ExpressionKind::Atom(Kind::Number(_)) => Some(Type::Int(IntTy::I64)),
            ExpressionKind::Atom(Kind::Float(_)) => Some(Type::Float(FloatTy::F64)),
            ExpressionKind::Atom(Kind::True | Kind::False) => Some(Type::Bool),
            ExpressionKind::Atom(Kind::Char(_)) => Some(Type::Char),
            ExpressionKind::Struct { target, .. } => match &target.kind {
                ExpressionKind::Atom(Kind::Ident(struct_name)) if struct_name != "Self" =>
                    self.tables.struct_names.get(struct_name).map(|&sid| Type::Struct(sid)),
                ExpressionKind::Atom(Kind::Ident(_)) =>
                    self.sig.impl_self.filter(|ty| matches!(ty, Type::Struct(_))),
                _ => None,
            },
            ExpressionKind::Atom(Kind::Ident(name)) if name != "self" =>
                local_structs.get(name).copied().or_else(|| self.bindings.names.get(name).map(|&(_, _, ty)| ty)),
            _ => None,
        }
    }

    /// A vector or fixed-array literal's type when every element's type is
    /// statically nameable and they all agree. An empty literal defers (its
    /// element type comes from a later `push`, which the prepass cannot see),
    /// so it answers `None` and the route keeps its current refusal.
    pub(super) fn prepared_aggregate_literal_type(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        local_structs: &HashMap<String, Type>,
    ) -> Option<Type> {
        use ae_syntax::expression::ExpressionKind;
        let (elements, is_vector) = match &expression.kind {
            ExpressionKind::Vector(elements) => (elements, true),
            ExpressionKind::Array(elements) => (elements, false),
            _ => return None,
        };
        let first = elements.first()?;
        let element = self.prepared_literal_element_type(first, local_structs)?;
        if elements.iter().skip(1).any(|other| self.prepared_literal_element_type(other, local_structs) != Some(element)) {
            return None;
        }
        Some(if is_vector {
            Type::Vector(self.tables.ctx.intern_vector_elem(element))
        } else {
            Type::ArrayOf(self.tables.ctx.intern_array_elem(element), elements.len())
        })
    }

    pub(in super::super) fn lower_scalar_statements(
        &mut self,
        body: &[ae_syntax::statement::Statement],
        slots: &mut HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Vec<Statement>, ae_span::Diagnostic> {
        use ae_syntax::statement::StatementKind;
        self.take(Kind::LBrace)?;
        if self.guards.block_depth >= 64 { return Err(self.fail("block nesting limit exceeded (64)")); }
        self.guards.block_depth += 1;
        self.bindings.scopes.push(Vec::new());
        let mut statements = Vec::with_capacity(body.len());
        let lowered: Result<(), ae_span::Diagnostic> = (|| {
            for statement in body {
                // A call argument's borrow covered only the statement that
                // made the call; the next statement may borrow or write the
                // binding again (the typed route's block loop does the same).
                self.legacy_borrow.call_borrows.clear();
                self.legacy_borrow.mut_borrows.clear();
                if matches!(statement.kind, StatementKind::ForRange { .. }) {
                    self.lower_scalar_range(statement, slots, &mut statements)?;
                } else if matches!(statement.kind, StatementKind::ForIn { .. }) {
                    self.lower_scalar_for_in(statement, slots, &mut statements)?;
                } else if let Some(expanded) = self.lower_match_temporary(statement, slots)? {
                    // A value match subject becomes a hidden local plus the
                    // match over it.
                    statements.extend(expanded);
                } else if let Some(expanded) = self.lower_array_assignment(statement, slots)? {
                    // A fixed-array copy or compound element store expands to
                    // element-wise statements (hidden index/element locals).
                    statements.extend(expanded);
                } else {
                    let statement = self.lower_scalar_statement(statement, slots)?;
                    if matches!(statement, Statement::Break | Statement::Continue(_)) {
                        // Owned values declared inside the loop body die at
                        // the jump; releases are idempotent.
                        let owned = self.loop_local_owned();
                        if !owned.is_empty() { statements.push(Statement::Frees(owned)); }
                    }
                    statements.push(statement);
                }
            }
            Ok(())
        })();
        let scope = self.bindings.scopes.pop().unwrap();
        self.guards.block_depth -= 1;
        lowered?;
        self.take(Kind::RBrace)?;
        for statement in body {
            if let StatementKind::Binding { name, name_range, .. } = &statement.kind {
                self.bindings.names.remove(name);
                if let Some(&def) = self.resolved_expressions().scalar_definitions.get(&name_range.start) { slots.remove(&def); }
            }
        }
        let depth = self.bindings.scopes.len();
        self.legacy_borrow.borrows.retain(|&(_, borrow_depth, _)| borrow_depth <= depth);
        // Owned values declared in this block are released at its end,
        // mirroring the typed route's block exit.
        let owned: Vec<(usize, Type)> = scope.iter().rev().filter(|(_, ty)| self.is_owned(*ty)).copied().collect();
        if !owned.is_empty() { statements.push(Statement::Frees(owned)); }
        Ok(statements)
    }

    pub(in super::super) fn seek_scalar_offset(&mut self, offset: usize) {
        self.cursor.pos = self.cursor.tokens.partition_point(|token| token.offset < offset);
    }
}
