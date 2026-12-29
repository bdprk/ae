use crate::frontend::*;

impl<'a> Parser<'a> {
    pub(super) fn scan_definitions(
        &self,
        module: &ae_hir::resolver::module::Module,
        resolution: &ae_hir::resolver::Resolution,
        expressions: &mut ResolvedExpressions,
    ) {
            expressions.enum_bindings.extend(resolution.defs.iter().filter_map(|entry| {
                use ae_hir::resolver::TypeSpelling;
                if !entry.kind.is_local() { return None }
                let is_enum = match &entry.inferred {
                    // A prelude generic enum (`Option[T]`, `Result[T, E]`):
                    // registered by name, with the definition outside this
                    // module's resolution table.
                    Some(TypeSpelling::Prelude { name, .. }) => self.tables.generics.names.contains_key(*name),
                    Some(TypeSpelling::Named { def }) | Some(TypeSpelling::GenericInstance { def, .. }) => {
                        match resolution.defs.get(def.0 as usize) {
                            Some(item) => item.kind == ae_hir::resolver::DefKind::Enum,
                            // A generic instance whose item is outside this
                            // table: the body lowering still decides the
                            // subject is an enum, and a struct instance falls
                            // back to the typed route there.
                            None => matches!(entry.inferred, Some(TypeSpelling::GenericInstance { .. })),
                        }
                    }
                    _ => false,
                };
                is_enum.then_some(entry.id)
            }));
            for occurrence in resolution.functions.iter().flat_map(|function| &function.occurrences) {
                let Some(definition) = occurrence.target.and_then(|id| resolution.defs.get(id.0 as usize)) else {
                    if occurrence.role == ae_hir::resolver::Role::Call {
                        expressions.unresolved_calls.insert(occurrence.range.start);
                        // No declaration answers this spelling at all: the
                        // lowering reports E0207 from the callee. A call whose
                        // name *is* declared (an import, a trait method, a
                        // builtin) keeps the shaped gates — only identity is
                        // answered here.
                        if !self.call_has_signature(&occurrence.name) {
                            expressions.unknown_calls.insert(occurrence.range.start);
                        }
                    }
                    continue;
                };
                match occurrence.role {
                    ae_hir::resolver::Role::Read | ae_hir::resolver::Role::Borrow if definition.kind.is_local() => {
                        expressions.local_bindings.insert(occurrence.range.start, definition.range.clone());
                        expressions.scalar_reads.insert(occurrence.range.start, definition.id);
                        use ae_hir::resolver::TypeSpelling;
                        let spelling = match &definition.inferred {
                            Some(TypeSpelling::Borrow { mutable: false, inner }) => Some(inner.as_ref()),
                            spelling => spelling.as_ref(),
                        };
                        if let Some(TypeSpelling::Composite { family: "vec", arguments }) = spelling
                            && arguments.len() <= 1 {
                                expressions.vector_definitions.insert(definition.id);
                                if matches!(definition.inferred, Some(TypeSpelling::Composite { .. })) {
                                    expressions.owned_vectors.insert(definition.id);
                                }
                            }
                        // A parameter bound to a struct borrow (`r: &Rect`): a
                        // value-position read is the typed route's "cannot
                        // store a borrowed struct in a variable" error, so the
                        // scan admits it and the binding arm answers.
                        if matches!(definition.inferred, Some(TypeSpelling::Borrow { .. }))
                            && let Some(TypeSpelling::Named { def } | TypeSpelling::GenericInstance { def, .. }) = spelling
                            && resolution.defs.get(def.0 as usize).is_some_and(|item| item.kind == ae_hir::resolver::DefKind::Struct)
                        {
                            expressions.struct_borrow_reads.insert(definition.id);
                        }
                    }
                    ae_hir::resolver::Role::Write | ae_hir::resolver::Role::DerefWrite if definition.kind.is_local() => {
                        expressions.scalar_writes.insert(occurrence.range.start, definition.id);
                    }
                    ae_hir::resolver::Role::Call if definition.kind == ae_hir::resolver::DefKind::Function
                        && definition.owner.is_none() && definition.name == occurrence.name =>
                    {
                        expressions.direct_calls.insert(occurrence.range.start);
                    }
                    ae_hir::resolver::Role::Call if definition.kind.is_local() => {
                        // The callee offset names the binding being called:
                        // `Expr::FnCall` needs it (a function value).
                        expressions.call_definitions.insert(occurrence.range.start, definition.id);
                        // A dyn receiver is read from its slot by the dynamic
                        // call arm; other local callees resolve through
                        // `call_definitions` alone.
                        let dyn_receiver = match definition.inferred.as_ref() {
                            Some(ae_hir::resolver::TypeSpelling::DynTrait { .. }) => true,
                            Some(ae_hir::resolver::TypeSpelling::Composite { family: "vec", arguments }) => {
                                matches!(arguments.first(), Some(ae_hir::resolver::TypeSpelling::DynTrait { .. }))
                            }
                            _ => false,
                        };
                        if dyn_receiver {
                            expressions.scalar_reads.insert(occurrence.range.start, definition.id);
                        }
                        if matches!(definition.inferred.as_ref(),
                            Some(ae_hir::resolver::TypeSpelling::Pointer { pointee, .. })
                                // `string` and the container families join the
                                // deref-as-view surface (ADR-0245): `p.deref()`
                                // on a heap slot reads a view, prints it,
                                // passes it to a borrowing parameter.
                                if matches!(pointee.as_ref(),
                                    ae_hir::resolver::TypeSpelling::Primitive("i64" | "f64" | "bool" | "string")
                                    | ae_hir::resolver::TypeSpelling::Composite { family: "vec", .. }
                                    | ae_hir::resolver::TypeSpelling::Composite { family: "map", .. }))
                        {
                            expressions.scalar_pointer_receivers.insert(occurrence.range.start);
                        }
                    }
                    ae_hir::resolver::Role::Construct if definition.kind == ae_hir::resolver::DefKind::Struct
                        && definition.name == occurrence.name =>
                    {
                        expressions.struct_constructors.insert(occurrence.range.start);
                    }
                    _ if definition.kind == ae_hir::resolver::DefKind::Variant => {
                        expressions.enum_variants.insert(occurrence.range.start);
                    }
                    _ => {}
                }
            }
            expressions.specialization_arguments.extend(resolution.functions.iter().flat_map(|function| {
                function.specialization_arguments.iter().map(|(&offset, arguments)| (offset, arguments.clone()))
            }));
            expressions.pointer_cast_targets.extend(resolution.functions.iter().flat_map(|function| {
                function.pointer_cast_targets.iter().map(|(&offset, &mutable)| (offset, mutable))
            }));
            expressions.closure_headers.extend(resolution.functions.iter().flat_map(|function| {
                function.closure_headers.iter().map(|(&offset, header)| (offset, header.clone()))
            }));
            expressions.scalar_expression_types.extend(resolution.functions.iter().flat_map(|function| {
                function.expression_types.iter().filter(|&(_, &fact)| fact != ae_hir::resolver::resolve::ExpressionType::Deferred).map(|(range, &fact)| (range.clone(), fact))
            }));
            expressions.scalar_definitions.extend(resolution.defs.iter()
                .filter(|definition| definition.kind.is_local())
                .map(|definition| (definition.range.start, definition.id)));
            // A local whose spelling is a plain `string` owns one by value:
            // the parameter shape a construction may move into a field.
            expressions.owned_string_bindings.extend(resolution.defs.iter()
                .filter(|entry| entry.kind.is_local()
                    && matches!(entry.inferred, Some(ae_hir::resolver::TypeSpelling::Primitive("string"))))
                .map(|entry| entry.id));
            // A function-typed local: a call through it lowers as `FnCall`.
            expressions.fn_value_bindings.extend(resolution.defs.iter()
                .filter(|entry| entry.kind.is_local()
                    && matches!(entry.inferred, Some(ae_hir::resolver::TypeSpelling::FnValue { .. })))
                .map(|entry| entry.id));
            // A map binding or `&map` parameter: the map builtins and
            // `m[key] = v` stores borrow it for the statement's duration.
            expressions.map_definitions.extend(resolution.defs.iter().filter_map(|entry| {
                use ae_hir::resolver::TypeSpelling;
                if !entry.kind.is_local() { return None }
                let spelling = match &entry.inferred {
                    Some(TypeSpelling::Borrow { mutable: false, inner }) => Some(inner.as_ref()),
                    other => other.as_ref(),
                };
                matches!(spelling, Some(TypeSpelling::Composite { family: "map", .. })).then_some(entry.id)
            }));
            // Struct parameters (borrowed or by value) and local bindings (owned,
            // constructed in-route from a drop-free struct) are field-read
            // receivers for the body route: the resolver's inferred spelling
            // names the struct item, and the compiler's registry supplies
            // field types for the read checks. Marked before the statement
            // walk, whose field-read checks consult this set.
            for definition in resolution.defs.iter().filter(|entry| {
                entry.kind == ae_hir::resolver::DefKind::Parameter || entry.kind == ae_hir::resolver::DefKind::Binding
            }) {
                use ae_hir::resolver::TypeSpelling;
                // The spelling names the struct: a `Named` def of this module
                // resolves through its def table, while an imported type is
                // `Unknown("Name")` and names the registry entry directly.
                let spelling = match &definition.inferred {
                    Some(TypeSpelling::Borrow { inner, .. }) => Some(inner.as_ref()),
                    other => other.as_ref(),
                };
                let name = match spelling {
                    Some(TypeSpelling::Named { def }) => resolution.defs.get(def.0 as usize).map(|item| item.name.clone()),
                    Some(TypeSpelling::Unknown(name)) => Some(name.clone()),
                    _ => None,
                };
                let Some(name) = name else { continue };
                if !self.tables.struct_names.contains_key(&name) { continue }
                expressions.struct_definitions.insert(definition.id);
                expressions.struct_definition_names.insert(definition.id, name);
                // A value binding (spelled `Named`) owns its struct; a
                // borrowed parameter (`&P`, `&mut P`) only views one.
                if matches!(definition.inferred, Some(TypeSpelling::Named { .. })) {
                    expressions.owned_struct_bindings.insert(definition.id);
                }
            }
            // A range-bracket parameter type (`arr: &[i64; 8]`) indexes like a
            // local array; the resolver does not spell bracket types, so read
            // the declaration's source range.
            for function in &module.functions {
                let ae_syntax::declaration::DeclarationKind::Function { parameters, .. } = &function.declaration.kind else { continue };
                for parameter in parameters {
                    let spelling = self.cursor.source.get(parameter.ty.clone()).unwrap_or("").trim().trim_start_matches('&').trim();
                    // `&mut [T]` keeps the `mut` after the `&`; the bracket
                    // classification is the same (ADR-0236 rung 4).
                    let spelling = spelling.strip_prefix("mut ").map(str::trim).unwrap_or(spelling);
                    if !spelling.starts_with('[') { continue }
                    let is_array = spelling.contains(';');
                    if let Some(entry) = resolution.defs.iter().find(|entry| {
                        entry.kind == ae_hir::resolver::DefKind::Parameter && entry.range.start == parameter.name_range.start
                    }) {
                        if is_array {
                            expressions.array_definitions.insert(entry.id);
                        } else {
                            expressions.slice_definitions.insert(entry.id);
                        }
                    }
                }
            }
    }
}
