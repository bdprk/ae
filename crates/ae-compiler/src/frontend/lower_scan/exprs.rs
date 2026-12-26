use crate::frontend::*;
use crate::frontend::route_body_stmt::scalar_body_statement;
use crate::frontend::route_marks::*;

impl<'a> Parser<'a> {
    pub(super) fn scan_function_expressions(
        &self,
        module: ae_resolve::module::Module,
        resolution: ae_resolve::Resolution,
        expressions: &mut ResolvedExpressions,
    ) {
            // Array parameters are arrays for the body route too: an array
            // type spelling starts with `[` (after the borrow amp), where
            // vec/map/composite spellings start with an identifier. The
            // resolver keeps the pointee opaque (`& unknown`), so the spelled
            // tokens are the arbiter here.
            for function in &module.functions {
                let ae_syntax::declaration::DeclarationKind::Function { parameters, .. } = &function.declaration.kind else {
                    continue;
                };
                for parameter in parameters {
                    if parameter.ty.start == parameter.ty.end {
                        continue;
                    }
                    let mut index = self.cursor.tokens.partition_point(|token| token.offset < parameter.ty.start);
                    if self.cursor.tokens.get(index).map(|token| token.kind.clone()) == Some(Kind::Amp) {
                        index += 1;
                    }
                    // `&mut [T]`: the `mut` sits between the `&` and the `[`.
                    if self.cursor.tokens.get(index).map(|token| token.kind.clone()) == Some(Kind::Ident("mut".to_owned())) {
                        index += 1;
                    }
                    if self.cursor.tokens.get(index).map(|token| token.kind.clone()) == Some(Kind::LBracket)
                        && let Some(def) = expressions.scalar_definitions.get(&parameter.name_range.start) {
                            // `[T; N]` is a fixed array; `[T]` is a slice.
                            let mut depth = 0i32;
                            let mut is_array = false;
                            for token in &self.cursor.tokens[index + 1..] {
                                match token.kind {
                                    Kind::LBracket => depth += 1,
                                    Kind::RBracket => {
                                        if depth == 0 { break; }
                                        depth -= 1;
                                    }
                                    Kind::Semi if depth == 0 => {
                                        is_array = true;
                                        break;
                                    }
                                    _ => {}
                                }
                            }
                            if is_array {
                                expressions.array_definitions.insert(*def);
                            } else {
                                expressions.slice_definitions.insert(*def);
                            }
                        }
                }
            }
            for (function, body) in resolution.functions.iter().flat_map(|function| {
                function.closure_bodies.iter().map(move |body| (function, body))
            }) {
                // A captured outer read is legal inside the closure body:
                // the compiler hands the value through a capture slot, so
                // the route re-admits reads whose target is one of this
                // body's captures.
                for occurrence in &function.occurrences {
                    if occurrence.role == ae_resolve::Role::Read
                        && occurrence.range.start >= body.start
                        && occurrence.range.end <= body.end
                        && occurrence.target.is_some_and(|target| {
                            body.captures.contains(&target)
                                && (expressions.owned_text_bindings.contains(&target)
                                    || expressions.owned_vectors.contains(&target))
                        })
                    {
                        expressions.closure_capture_reads.insert(occurrence.range.start);
                    }
                }
                let failing = body.statements.iter().position(|statement| {
                    // The closure lowering re-checks fields against the
                    // parameter slots, so the collection pass is permissive for
                    // an ident-rooted chain (a `&Pair` closure parameter's
                    // field read, an `&[i64; N]` parameter's index).
                    !scalar_body_statement(statement, expressions, &|_, _| true, &|_, _| true)
                });
                if !body.has_binding_conflict && failing.is_none() {
                    expressions.scalar_bodies.insert(body.start, body.statements.clone());
                } else if body.has_binding_conflict {
                    if std::env::var_os("AE_ROUTE_REASONS").is_some() {
                        eprintln!("route reason closure {}: binding conflict", self.cursor.file);
                    }
                } else if let Some(statement) = failing.and_then(|index| body.statements.get(index)) {
                    self.report_route_reason("closure", statement, &|s| !scalar_body_statement(s, expressions, &|_, _| true, &|_, _| false));
                }
            }
            for function in module.functions {
                let (Some(range), Some(body)) = (function.declaration.body, function.body) else {
                    continue;
                };
                // An impl method keeps its self-rooted chains; any other
                // routed struct receiver answers by the marks the walk above
                // left — a scalar field read names the chain, and a field
                // store names a `&mut` view's target. The lowering re-checks
                // both against the slot types before it commits.
                let supports_field = |expression: &ae_syntax::expression::Expression, role| {
                    if function.impl_owner.is_some() && receiver_field_root(expression).is_some() {
                        return true;
                    }
                    // A match subject: `match self` is a valid enum scrutinee
                    // exactly when the impl's target is an enum. The shared
                    // resolution identifies the target, so the answer does
                    // not depend on any per-body state.
                    if role == ae_resolve::Role::Borrow {
                        if !matches!(&expression.kind, ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(name)) if name == "self") {
                            return false;
                        }
                        return function.impl_owner.is_some_and(|owner| {
                            resolution.defs.get(owner).is_some_and(|entry| entry.kind == ae_resolve::DefKind::Enum)
                        });
                    }
                    // A method-call callee: permissive at scan time; the
                    // lowering's re-check resolves the method.
                    if role == ae_resolve::Role::Call {
                        return matches!(&expression.kind, ae_syntax::expression::ExpressionKind::Field { base, .. }
                            if matches!(base.kind, ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(_))
                                // A method on a temporary/chained result: the
                                // lowering delegates the whole call to the
                                // typed postfix layer. A Field base is a
                                // chained deref hop (`raw.deref().next
                                // .deref()`); the deref arm re-checks the
                                // receiver is a pointer.
                                | ae_syntax::expression::ExpressionKind::Call { .. }
                                | ae_syntax::expression::ExpressionKind::Index { .. }
                                | ae_syntax::expression::ExpressionKind::Group(_)
                                | ae_syntax::expression::ExpressionKind::Field { .. }));
                    }
                    let field_on_ident = role != ae_resolve::Role::Borrow
                        && matches!(expression.kind, ae_syntax::expression::ExpressionKind::Field { .. })
                        && field_chain_root(expression).is_some();
                    match role {
                        ae_resolve::Role::Read => expressions.struct_field_reads.contains(&expression.range.start)
                            || field_on_ident,
                        ae_resolve::Role::Write => expressions.struct_field_writes.contains(&expression.range.start)
                            || expressions.owned_field_writes.contains(&expression.range.start)
                            || field_on_ident,
                        _ => false,
                    }
                };
                let failing = body.iter().position(|statement| {
                    !scalar_body_statement(statement, expressions, &|_, _| true, &supports_field)
                });
                if failing.is_none() {
                    expressions.scalar_bodies.insert(range.start, body.into());
                } else if let Some(statement) = failing.and_then(|index| body.get(index)) {
                    self.report_route_reason("function", statement, &|s| !scalar_body_statement(s, expressions, &|_, _| true, &supports_field));
                }
            }
    }

    pub(in crate::frontend) fn shape_type(&mut self, shape: &ShapeArg, offset: usize) -> Option<Type> {
        match shape {
            ShapeArg::Value(ty) => Some(*ty),
            ShapeArg::StructInstance { gid, args } => {
                let concrete = args.iter().map(|arg| self.shape_type(arg, offset)).collect::<Option<Vec<_>>>()?;
                self.instantiate_struct(*gid, concrete, offset).ok().map(Type::Struct)
            }
        }
    }

    pub(in crate::frontend) fn shared_specialization_arguments(&self, offset: usize) -> Option<std::sync::Arc<[std::ops::Range<usize>]>> {
        self.resolved_expressions().specialization_arguments.get(&offset).cloned()
    }

    pub(in crate::frontend) fn shared_pointer_cast_qualifier(&self) -> Option<bool> {
        let offset = self.cursor.tokens.get(self.cursor.pos + 2)?.offset;
        self.resolved_expressions().pointer_cast_targets.get(&offset).copied()
    }

    pub(in crate::frontend) fn shared_closure_header(&self) -> Option<std::sync::Arc<ae_syntax::expression::Expression>> {
        let offset = self.cursor.tokens.get(self.cursor.pos)?.offset;
        self.resolved_expressions().closure_headers.get(&offset).cloned()
    }

    pub(super) fn mark_pattern_vector_bindings(
        &self,
        pattern: &ae_syntax::pattern::Pattern,
        expressions: &mut ResolvedExpressions,
    ) {
        let ae_syntax::pattern::PatternKind::Variant { enum_name, variant, payload: Some(subpatterns), .. } = &pattern.kind else {
            return;
        };
        let payload_types = self.tables.enum_names.get(enum_name.as_str())
            .and_then(|&id| self.tables.enums[id].variants.iter()
                .find(|(name, _)| name == variant).map(|(_, types)| types.clone()));
        let Some(payload_types) = payload_types else { return };
        for (subpat, ty) in subpatterns.iter().zip(payload_types.iter()) {
            match &subpat.kind {
                ae_syntax::pattern::PatternKind::Binding(_) => {
                    if matches!(ty, Type::Vector(_))
                        && let Some(&id) = expressions.scalar_definitions.get(&subpat.range.start)
                    {
                        expressions.vector_definitions.insert(id);
                        expressions.owned_vectors.insert(id);
                    }
                    // A map payload binding is a map place for `map_get` /
                    // `len` in the arm (`Result::Ok(m) => map_get(m, k)`).
                    if matches!(ty, Type::MapOf(_))
                        && let Some(&id) = expressions.scalar_definitions.get(&subpat.range.start)
                    {
                        expressions.map_definitions.insert(id);
                    }
                    // A struct payload binding is a place root for field
                    // reads (`Option::Some(p) => print(p.x)`): record the
                    // struct identity so the field gate answers by slot type.
                    if let Type::Struct(sid) = *ty
                        && let Some(&id) = expressions.scalar_definitions.get(&subpat.range.start)
                    {
                        expressions.struct_definition_names
                            .entry(id)
                            .or_insert_with(|| self.tables.structs[sid].name.clone());
                        if !self.tables.structs[sid].is_copy {
                            expressions.owned_struct_bindings.insert(id);
                        }
                    }
                }
                ae_syntax::pattern::PatternKind::Variant { .. } => {
                    self.mark_pattern_vector_bindings(subpat, expressions);
                }
                ae_syntax::pattern::PatternKind::Wildcard => {}
            }
        }
    }

}
