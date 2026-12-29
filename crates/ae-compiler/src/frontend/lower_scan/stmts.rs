use crate::frontend::*;
use crate::frontend::route_body_stmt::*;
use crate::frontend::route_marks::*;

impl<'a> Parser<'a> {
    pub(super) fn scan_statements(
        &self,
        module: &ae_hir::resolver::module::Module,
        resolution: &ae_hir::resolver::Resolution,
        expressions: &mut ResolvedExpressions,
    ) {
            let closure_statements = resolution.functions.iter()
                .flat_map(|function| function.closure_bodies.iter())
                .flat_map(|body| body.statements.iter());
            let owned_statements = module.functions.iter()
                .filter_map(|function| function.body.as_ref().map(|body| (body, function.impl_owner)));
            for (statement, impl_owner) in owned_statements
                .flat_map(|(body, owner)| body.iter().map(move |statement| (statement, owner)))
                .chain(closure_statements.map(|statement| (statement, None))) {
                ae_syntax::statement::visit_statements(statement, &mut |statement| {
                    use ae_syntax::statement::StatementKind;
                    if let StatementKind::Binding { name_range, initializer, .. } = &statement.kind
                        && (matches!(initializer.kind, ae_syntax::expression::ExpressionKind::Array(_))
                            // `let copy = array;` copies another fixed array:
                            // the new binding is an array too.
                            || matches!(&initializer.kind, ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(name))
                                if name != "self" && expressions.scalar_reads.get(&initializer.range.start)
                                    .is_some_and(|id| expressions.array_definitions.contains(id))))
                            && let Some(def) = expressions.scalar_definitions.get(&name_range.start) {
                                expressions.array_definitions.insert(*def);
                            }
                    if let ae_syntax::statement::StatementKind::PointerStore { pointer, pointer_range, .. } = &statement.kind {
                        expressions.pointer_store_names.insert(pointer_range.start, pointer.clone());
                    }
                    if let ae_syntax::statement::StatementKind::Match { arms, .. } = &statement.kind {
                        for arm in arms {
                            expressions.match_patterns.insert(arm.pattern.range.start, arm.pattern.clone());
                            // A payload binding of a vector payload is an
                            // owned vector: `for name in names` and the vector
                            // statement builtins answer by that mark. The
                            // variant's payload types come from the enum
                            // layout, so a result enum (`DirResult::Ok`) marks
                            // the same way a spelled binding does.
                            self.mark_pattern_vector_bindings(&arm.pattern, expressions);
                        }
                    }
                    if let StatementKind::ForIn { binding_range, .. } = &statement.kind
                        && let Some(&id) = expressions.scalar_definitions.get(&binding_range.start)
                    {
                        expressions.generic_call_bindings.insert(id);
                    }
                    if let StatementKind::Binding { name_range, initializer, .. } = &statement.kind {
                        use ae_syntax::expression::ExpressionKind;
                        if let Some(&id) = expressions.scalar_definitions.get(&name_range.start) {
                            // A generic struct instance's binding keeps its
                            // template and source type arguments for the field
                            // walk (no layout is instantiated here, so the
                            // index is order-independent).
                            let specialization = match &initializer.kind {
                                ExpressionKind::Struct { target, .. } => Some(target.as_ref()),
                                ExpressionKind::Call { callee, .. } => match &callee.kind {
                                    ExpressionKind::Qualified { base, .. } => Some(base.as_ref()),
                                    _ => None,
                                },
                                _ => None,
                            };
                            if let Some(ExpressionKind::Specialization { base: inner, arguments }) = specialization.map(|target| &target.kind)
                                && let ExpressionKind::Atom(Kind::Ident(struct_name)) = &inner.kind
                                    && let Some(&gid) = self.tables.generics.struct_names.get(struct_name)
                                        && let Some(args) = self.loose_shape_arguments(arguments) {
                                            expressions.generic_struct_bindings.insert(id, (gid, args));
                                        }
                            if let ExpressionKind::Atom(Kind::Ident(_)) = &initializer.kind
                                && let Some(other) = expressions.scalar_reads.get(&initializer.range.start).copied()
                                && let Some(struct_name) = expressions.struct_definition_names.get(&other).cloned()
                            {
                                expressions.struct_definition_names.entry(id).or_insert(struct_name);
                                if expressions.owned_struct_bindings.contains(&other) {
                                    expressions.owned_struct_bindings.insert(id);
                                }
                            }
                            // A plain struct literal types its binding from the
                            // target name: the resolver may leave the spelling
                            // open, and field reads/writes answer by this entry.
                            if let ExpressionKind::Struct { target, .. } = &initializer.kind
                                && let ExpressionKind::Atom(Kind::Ident(struct_name)) = &target.kind
                            {
                                if let Some(&sid) = self.tables.struct_names.get(struct_name) {
                                    expressions.struct_definition_names.entry(id).or_insert_with(|| struct_name.clone());
                                    let constructed = Type::Struct(sid);
                                    if owned_plain_struct(constructed, self.tables.structs)
                                        || owned_field_struct(constructed, self.tables.structs)
                                    {
                                        expressions.owned_struct_bindings.insert(id);
                                    }
                                } else if self.tables.generics.struct_names.contains_key(struct_name) {
                                    expressions.owned_struct_bindings.insert(id);
                                }
                            }
                            // A binding from an explicit generic call (`let x = f[T](..)`),
                            // a bare inferred generic call (`let x = take(b)`,
                            // P2.5.2), or a method call (`let x = r.shifted(..)`):
                            // the instantiated return type exists only at
                            // lowering time, so its fields and methods are
                            // admitted permissively there.
                            if let ExpressionKind::Call { callee, .. } = &initializer.kind {
                                let bare_generic = matches!(&callee.kind, ExpressionKind::Atom(Kind::Ident(name))
                                    if self.tables.generics.fn_names.contains_key(name.as_str()));
                                if bare_generic
                                    || matches!(callee.kind, ExpressionKind::BracketedCallTarget { .. }
                                        | ExpressionKind::Field { .. }
                                        // An associated call (`MyVec[Elem]::new()`):
                                        // the instance's type exists only at
                                        // lowering, so the receiver's methods
                                        // resolve lazily.
                                        | ExpressionKind::Qualified { .. })
                                {
                                    expressions.generic_call_bindings.insert(id);
                                }
                            }
                            if matches!(initializer.kind, ExpressionKind::Index { .. }) {
                                expressions.generic_call_bindings.insert(id);
                            }
                            match &initializer.kind {
                                ExpressionKind::Vector(_) => {
                                    expressions.vector_definitions.insert(id);
                                    expressions.owned_vectors.insert(id);
                                }
                                ExpressionKind::Atom(Kind::Text(_)) => {
                                    expressions.owned_text_bindings.insert(id);
                                }
                                ExpressionKind::Closure { .. } => {
                                    expressions.closure_bindings.insert(id);
                                }
                                ExpressionKind::Atom(Kind::Ident(name))
                                    if self.tables.functions.contains_key(name)
                                        || expressions.scalar_reads.get(&initializer.range.start)
                                            .is_some_and(|other| expressions.fn_value_bindings.contains(other)) =>
                                {
                                    expressions.fn_value_bindings.insert(id);
                                }
                                ExpressionKind::Field { base, name: field_name }
                                    if field_owner_struct(base, expressions, self.tables.struct_names, self.tables.structs)
                                        .and_then(|sid| field_ty_in(sid, field_name, self.tables.structs))
                                        .is_some_and(|ty| matches!(ty, Type::Fn(_))) =>
                                {
                                    expressions.fn_value_bindings.insert(id);
                                }
                                ExpressionKind::Call { callee, .. }
                                    if matches!(&callee.kind, ExpressionKind::Atom(Kind::Ident(fn_name))
                                        if self.tables.functions.get(fn_name).is_some_and(|sig| matches!(sig.ret, Type::Fn(_))
                                            || matches!(sig.ret, Type::Struct(sid) if self.tables.generics.closure_envs.contains_key(&sid)))) =>
                                {
                                    expressions.fn_value_bindings.insert(id);
                                    if let ExpressionKind::Atom(Kind::Ident(fn_name)) = &callee.kind
                                        && let Some(Type::Struct(sid)) = self.tables.functions.get(fn_name).map(|s| s.ret)
                                    {
                                        expressions.owned_struct_bindings.insert(id);
                                        expressions.struct_definition_names.entry(id).or_insert_with(|| self.tables.structs[sid].name.clone());
                                    }
                                }
                                _ => match iterator_constructor(initializer) {
                                    Some(Type::Tokens) => { expressions.token_cursor_definitions.insert(id); }
                                    Some(Type::Vector(_)) => {
                                        expressions.vector_definitions.insert(id);
                                        expressions.owned_vectors.insert(id);
                                    }
                                    _ => {
                                        // A builtin returning a prelude enum
                                        // (parse_int, json_get, find, ...)
                                        // types its binding even when the
                                        // resolver leaves the spelling open;
                                        // `match` needs to know the subject
                                        // is an enum. `keys` returns an owned
                                        // string vector.
                                        if let ExpressionKind::Call { callee, .. } = &initializer.kind
                                            && let ExpressionKind::Atom(Kind::Ident(builtin)) = &callee.kind {
                                                if ENUM_RESULT_BUILTINS.iter().any(|(name, _)| *name == builtin.as_str()) {
                                                    expressions.enum_bindings.insert(id);
                                                }
                                                if matches!(builtin.as_str(), "keys" | "args" | "bytes" | "strvec_new" | "f64vec_new") {
                                                    expressions.vector_definitions.insert(id);
                                                    expressions.owned_vectors.insert(id);
                                                }
                                                if matches!(builtin.as_str(), "map_new" | "f64map_new" | "strmap_new" | "imap_new" | "istrmap_new" | "imapf_new") {
                                                    // The resolver leaves a
                                                    // builtin-initialized
                                                    // binding's spelling open;
                                                    // the map shape comes from
                                                    // the constructor name.
                                                    expressions.map_definitions.insert(id);
                                                }
                                                // A user function returning an
                                                // enum result: `match` and `?`
                                                // need the binding typed as
                                                // an enum even when the
                                                // resolver leaves the spelling
                                                // open.
                                                if let Some(signature) = self.tables.functions.get(builtin.as_str()) {
                                                    if matches!(signature.ret, Type::Enum(..)) {
                                                        expressions.enum_bindings.insert(id);
                                                    }
                                                    // A map-returning call owns its
                                                    // map: `map_get(counts, ..)` and
                                                    // `return counts;` answer by this
                                                    // mark when the resolver leaves
                                                    // the spelling open.
                                                    if matches!(signature.ret, Type::MapOf(_)) {
                                                        expressions.map_definitions.insert(id);
                                                    }
                                                    // A call returning a struct (often an
                                                    // imported one, e.g. a std constructor)
                                                    // types the binding from the signature:
                                                    // field reads, by-value moves and returns
                                                    // answer from this entry.
                                                    if let Type::Struct(sid) = signature.ret
                                                        && let Some(defn) = self.tables.structs.get(sid) {
                                                            expressions.struct_definition_names.entry(id).or_insert_with(|| defn.name.clone());
                                                            if owned_plain_struct(signature.ret, self.tables.structs)
                                                                || owned_field_struct(signature.ret, self.tables.structs)
                                                            {
                                                                expressions.owned_struct_bindings.insert(id);
                                                            }
                                                        }
                                                }
                                            }
                                    }
                                },
                            }
                        }
                    }
                    for top_level in statement.expressions() {
                        use ae_syntax::expression::ExpressionKind;
                        let target = match &top_level.kind {
                            ExpressionKind::Call { callee, .. } => callee.as_ref(),
                            _ => top_level,
                        };
                        if matches!(&target.kind, ExpressionKind::Qualified { .. }) {
                            let end = self.cursor.tokens.partition_point(|token| token.offset < target.range.end);
                            // A variant name recorded by the resolver, or a base that names a known
                            // enum: a generic instance (`Option[i64]::None`)
                            // resolves to the same constructor and must join
                            // the route too. The walk peels any bracket or
                            // specialization wrapper off the base.
                            let mut names_enum = false;
                            let mut names_struct_path = false;
                            if let ExpressionKind::Qualified { base, .. } = &target.kind {
                                let mut node = base.as_ref();
                                loop {
                                    match &node.kind {
                                        ExpressionKind::Atom(Kind::Ident(name)) => {
                                            if name == "Self" {
                                                // The owning declaration answers `Self`
                                                // statelessly: it lives on the raw module,
                                                // so a parser that shares this body's tokens
                                                // (an earlier pass, or an instantiated impl
                                                // method's sub-parser) cannot change the
                                                // answer.
                                                if let Some(owner) = impl_owner
                                                    && let Some(declaration) = module.declarations.get(owner)
                                                        && matches!(declaration.kind, ae_syntax::declaration::DeclarationKind::Impl { target: None }) {
                                                            names_enum = self.tables.enum_names.contains_key(&declaration.name)
                                                                || self.tables.generics.names.contains_key(&declaration.name);
                                                            names_struct_path = self.tables.struct_names.contains_key(&declaration.name)
                                                                || self.tables.generics.struct_names.contains_key(&declaration.name);
                                                        }
                                                break;
                                            }
                                            names_enum = self.tables.enum_names.contains_key(name) || self.tables.generics.names.contains_key(name);
                                            // `Point::new(..)` / `Pair[string, i64]::new(..)`:
                                            // the typed expression parser owns the
                                            // resolution; the mark only lets a
                                            // Return/Binding hand the expression to it.
                                            names_struct_path = self.tables.struct_names.contains_key(name)
                                                || self.tables.generics.struct_names.contains_key(name);
                                            break;
                                        }
                                        ExpressionKind::Specialization { base, .. }
                                        | ExpressionKind::BracketedCallTarget { base, .. } => node = base.as_ref(),
                                        _ => break,
                                    }
                                }
                            }
                            if names_struct_path {
                                expressions.enum_constructors.insert(top_level.range.start);
                            } else if names_enum || (end > 0 && expressions.enum_variants.contains(&self.cursor.tokens[end - 1].offset)) {
                                expressions.enum_constructors.insert(top_level.range.start);
                                if let StatementKind::Binding { name_range, .. } = &statement.kind
                                    && let Some(&id) = expressions.scalar_definitions.get(&name_range.start) {
                                        expressions.enum_bindings.insert(id);
                                    }
                            }
                        }
                        expressions.values.insert(top_level.range.start, Rc::new(top_level.clone()));
                        visit_expression_tree(top_level, &mut |expression| {
                            use ae_syntax::expression::ExpressionKind;
                            // A constructor nested in an expression
                            // (`f(Shape::Circle(3))`, `g(Option[i64]::None)`):
                            // the typed expression parser owns the resolution,
                            // so the mark lets the scan and the lowering
                            // delegate it (the same delegation the top-level
                            // statements use for Return/Binding).
                            if let ExpressionKind::Qualified { .. } = &expression.kind {
                                expressions.enum_constructors.insert(expression.range.start);
                            }
                            if let ExpressionKind::Call { callee, .. } = &expression.kind
                                && matches!(callee.kind, ExpressionKind::Qualified { .. }) {
                                    expressions.enum_constructors.insert(expression.range.start);
                                }
                            if let ExpressionKind::AddressCast { pointee, .. } = &expression.kind {
                                // Every spelling the resolver can name is
                                // admitted: the lowering's `lower_address_cast`
                                // answers an owned pointee (a struct, a
                                // string, a vector) with the typed route's own
                                // "pointer to an owned value" diagnostic, and a
                                // non-owned one lowers.
                                let text = self.cursor.source.get(pointee.clone());
                                let known = text.is_some_and(|text| {
                                    super::types::scalar_type(text).is_some()
                                        || matches!(text, "string" | "atomic" | "mutex" | "chan" | "exec" | "pool" | "shared" | "task_scope")
                                        || text.starts_with("vec") || text.starts_with("Vec")
                                        || text.starts_with("strvec") || text.starts_with("map") || text.starts_with("Map")
                                        || self.tables.struct_names.contains_key(text) || self.tables.enum_names.contains_key(text)
                                });
                                if known { expressions.scalar_address_casts.insert(expression.range.start); }
                            }
                            if let ExpressionKind::Call { callee, arguments } = &expression.kind
                                && let ExpressionKind::Atom(Kind::Ident(name)) = &callee.kind {
                                    let operand = match (name.as_str(), arguments.as_slice()) {
                                        ("spawn", [callable]) => Some(callable),
                                        ("task_spawn" | "scope_spawn" | "pool_spawn", [_, callable]) => Some(callable),
                                        _ => None,
                                    };
                                    if let Some(operand) = operand {
                                        expressions.values.insert(operand.range.start, Rc::new(operand.clone()));
                                    }
                                }
                            if let ExpressionKind::Struct { target, fields } = &expression.kind
                                && matches!(target.kind, ExpressionKind::Specialization { .. }) {
                                    let open = self.cursor.tokens.partition_point(|token| token.offset < target.range.end);
                                    expressions.specialized_struct_fields.insert(
                                        self.cursor.tokens[open].offset, (expression.range.end, fields.as_slice().into()),
                                    );
                                }
                            if let ExpressionKind::Call { callee, arguments } = &expression.kind
                                && (matches!(callee.kind, ExpressionKind::BracketedCallTarget { .. })
                                    || matches!(&callee.kind, ExpressionKind::Qualified { base, .. }
                                        if matches!(base.kind, ExpressionKind::Specialization { .. })))
                                {
                                    let open = self.cursor.tokens.partition_point(|token| token.offset < callee.range.end);
                                    expressions.specialized_call_arguments.insert(self.cursor.tokens[open].offset, arguments.as_slice().into());
                                }
                            // A field read on a struct parameter joins the
                            // body route: the owner struct comes from the
                            // parameter's spelling or a nested marked field.
                            // Scalar fields are value-eligible; struct-typed
                            // fields are chain-only receivers (binding one as
                            // a value would move out of the borrowed struct).
                            if let ae_syntax::expression::ExpressionKind::Field { base, name } = &expression.kind {
                                let field_shape = field_owner_struct(base, expressions, self.tables.struct_names, self.tables.structs)
                                    .and_then(|sid| field_ty_in(sid, name, self.tables.structs))
                                    .map(ShapeArg::Value)
                                    .or_else(|| resolved_field_shape(base, name, expressions, self.tables.struct_names, self.tables.structs, self.tables.generics))
                                    // A parameter or local of struct type answers
                                    // its declaration's field table through the
                                    // name slot (a `&Box[T]` receiver's handle
                                    // fields, for instance): the binding's type
                                    // is resolved even when the registry walk
                                    // above cannot name it.
                                    .or_else(|| {
                                        let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(root)) = &base.kind else {
                                            return None;
                                        };
                                        let &(_, _, root_ty) = self.bindings.names.get(root.as_str())?;
                                        let sid = match root_ty {
                                            Type::Struct(sid) | Type::StructRef(sid) | Type::StructMut(sid) => sid,
                                            _ => return None,
                                        };
                                        field_ty_in(sid, name, self.tables.structs).map(ShapeArg::Value)
                                    });
                                let has_shape = field_shape.is_some();
                                if let Some(field_shape) = field_shape {
                                    match field_shape {
                                        ShapeArg::Value(field_ty) if scalar_type(field_ty) || matches!(field_ty, Type::Fn(_) | Type::Ptr(_) | Type::PtrMut(_)) => {
                                            expressions.struct_field_reads.insert(expression.range.start);
                                        }
                                        // A struct-typed field (or a nested generic
                                        // instance) is a chain-only receiver.
                                        ShapeArg::Value(Type::Struct(_) | Type::StructRef(_) | Type::StructMut(_))
                                        | ShapeArg::StructInstance { .. } => {
                                            expressions.struct_field_chains.insert(expression.range.start);
                                        }
                                        ShapeArg::Value(Type::String | Type::StrView) => {
                                            expressions.struct_field_views.insert(expression.range.start);
                                        }
                                        // An enum field (`p.y: Option[i64]`) reads as
                                        // a value: a match subject materializes it,
                                        // and a Copy enum copies. The lowering owns
                                        // the move/copy decision and the payload
                                        // release.
                                        ShapeArg::Value(Type::Enum(..)) => {
                                            expressions.struct_field_reads.insert(expression.range.start);
                                        }
                                        ShapeArg::Value(Type::Atomic | Type::Shared(_) | Type::Mutex) => {
                                            // A copy-semantics handle field: only
                                            // a handle consumer may read it.
                                            expressions.struct_field_handles.insert(expression.range.start);
                                        }
                                        _ => {}
                                    }
                                }
                                if !has_shape {
                                    // A chain rooted in a generic-call local: every
                                    // segment's type exists only at lowering, so the
                                    // marks are permissive and the lowering validates
                                    // (scalar read or a further chain).
                                    // A match payload binding is the same shape: its
                                    // type comes from the matched enum's variant
                                    // (`Option::Some(p) => p.x`), which the lowering
                                    // knows once the arm declares the binding.
                                    let pattern_binding = match field_chain_root(expression).map(|root| &root.kind) {
                                        Some(ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(name))) => {
                                            expressions.match_patterns.values().any(|pattern| {
                                                pattern_binds_name(pattern, name)
                                            })
                                        }
                                        _ => false,
                                    };
                                    // A field read on a nested vector element
                                    // (`rows[0][0].x`): the chain projects
                                    // through indexes, so the element's struct
                                    // type exists only at lowering. Admit it
                                    // permissively; the field lowering answers
                                    // the element field type and its checks.
                                    let indexed_root = field_chain_has_index(expression)
                                        && field_chain_root(expression).is_some_and(|root| {
                                            expressions.scalar_reads.get(&root.range.start).is_some_and(|id| {
                                                expressions.vector_definitions.contains(id)
                                                    || expressions.array_definitions.contains(id)
                                                    || expressions.slice_definitions.contains(id)
                                            })
                                        });
                                    if let Some(root) = field_chain_root(expression)
                                        && (pattern_binding
                                            || indexed_root
                                            || expressions.scalar_reads.get(&root.range.start)
                                                .is_some_and(|id| expressions.generic_call_bindings.contains(id)))
                                    {
                                        expressions.struct_field_chains.insert(expression.range.start);
                                        expressions.struct_field_reads.insert(expression.range.start);
                                    }
                                }
                            }
                            // A construction of a file-local, non-generic struct joins the
                            // body route: the drop-free scalar shape as a
                            // value, and the scalar-or-`string` shape as an
                            // owned construction whose string values move in.
                            // Initializers are validated in source order when
                            // the expression is lowered.
                            if let ae_syntax::expression::ExpressionKind::Struct { target, .. } = &expression.kind
                                && let ae_syntax::expression::ExpressionKind::Atom(Kind::Ident(name)) = &target.kind {
                                    // `Self { .. }` inside an impl resolves through
                                    // the declaration that owns the body (stateless:
                                    // the owner is the declaration index).
                                    let resolved_name = if name == "Self" {
                                        impl_owner
                                            .and_then(|owner| module.declarations.get(owner))
                                            .map(|declaration| declaration.name.clone())
                                    } else {
                                        Some(name.clone())
                                    };
                                    if let Some(&sid) = resolved_name.as_ref().and_then(|struct_name| self.tables.struct_names.get(struct_name)) {
                                        let defn = &self.tables.structs[sid];
                                        {
                                            let constructed = Type::Struct(sid);
                                            if defn.drop_fn.is_none() {
                                                if owned_plain_struct(constructed, self.tables.structs) {
                                                    expressions.drop_free_constructions.insert(expression.range.start);
                                                } else if owned_field_struct(constructed, self.tables.structs) {
                                                    expressions.owned_constructions.insert(expression.range.start);
                                                }
                                            } else if plain_drop_struct(constructed, self.tables.structs) {
                                                expressions.drop_constructions.insert(expression.range.start);
                                            }
                                        }
                                    } else if resolved_name.as_ref().is_some_and(|n| self.tables.generics.struct_names.contains_key(n)) {
                                        expressions.owned_constructions.insert(expression.range.start);
                                    }
                                }
                        });
                    }
                    if let ae_syntax::statement::StatementKind::Assign { target, operator, .. } = &statement.kind {
                        if let ae_syntax::expression::ExpressionKind::Index { index, .. } = &target.kind {
                            // The typed store checks the base and operator, then lowers the index.
                            expressions.values.insert(index.range.start, Rc::new(index.as_ref().clone()));
                        }
                        // `r.n = v` through a `&mut` borrow writes the same
                        // FieldStore an impl method emits for `self.n = v`:
                        // the store needs the base itself in `scalar_writes`
                        // (the lowering indexes that map by the base offset),
                        // and the root's spelling must be a mutable borrow.
                        if (*operator == Kind::Equal || compound_assignment_operator(operator).is_some())
                            && let ae_syntax::expression::ExpressionKind::Field { base, name } = &target.kind {
                                // The writability verdict belongs to the chain's
                                // root binding: a `&mut` borrow or an owned struct
                                // local (`a.b.c = 1` included).
                                let root_def = field_chain_root(target)
                                    .and_then(|root| expressions.scalar_writes.get(&root.range.start).copied());
                                let mutable_base = root_def.is_some_and(|def| {
                                    resolution.defs.get(def.0 as usize).is_some_and(|entry| matches!(entry.inferred,
                                        Some(ae_hir::resolver::TypeSpelling::Borrow { mutable: true, .. })))
                                });
                                // An owned struct local is a writable receiver too
                                // (`plot.w = 40;`): its binding names a struct
                                // (from a spelling, a literal or a call return).
                                let owned_base = root_def.is_some_and(|def| expressions.struct_definition_names.contains_key(&def));
                                if (mutable_base || owned_base)
                                    && let Some(sid) = field_owner_struct(base, expressions, self.tables.struct_names, self.tables.structs)
                                        && let Some(field_ty) = field_ty_in(sid, name, self.tables.structs) {
                                            if scalar_type(field_ty) {
                                                expressions.struct_field_writes.insert(target.range.start);
                                            } else if matches!(field_ty, Type::String | Type::Vector(_) | Type::MapOf(_)) {
                                                // An owned field store releases the
                                                // old value and consumes the new one
                                                // (the FieldStore codegen); containers
                                                // release in place like strings.
                                                expressions.owned_field_writes.insert(target.range.start);
                                            }
                                        }
                            }
                    }
                });
            }
    }
}
