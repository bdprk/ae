//! Expand generic layouts in dependency order without nesting native calls.
use super::*;
use std::rc::Rc;

#[derive(Clone, Copy)]
enum Family {
    Struct,
    Enum,
}

enum Task {
    Resolve(Payload, Rc<[Type]>),
    Vector,
    Map,
    Apply(Family, usize, usize),
    Finish(Family, usize, Rc<[Type]>, String, usize),
}

impl Parser<'_> {
    pub(in crate::frontend) fn instantiate_enum(
        &mut self,
        gid: usize,
        args: Vec<Type>,
        offset: usize,
    ) -> Result<usize, ae_span::Diagnostic> {
        let Type::Enum(_, id) =
            self.expand(Task::Apply(Family::Enum, gid, args.len()), args, offset)?
        else {
            unreachable!()
        };
        Ok(id)
    }

    pub(in crate::frontend) fn instantiate_struct(
        &mut self,
        gid: usize,
        args: Vec<Type>,
        offset: usize,
    ) -> Result<usize, ae_span::Diagnostic> {
        let Type::Struct(id) =
            self.expand(Task::Apply(Family::Struct, gid, args.len()), args, offset)?
        else {
            unreachable!()
        };
        Ok(id)
    }

    pub(in crate::frontend) fn resolve_payload(
        &mut self,
        payload: &Payload,
        args: &[Type],
        offset: usize,
    ) -> Result<Type, ae_span::Diagnostic> {
        self.expand(Task::Resolve(payload.clone(), args.into()), vec![], offset)
    }

    fn expand(
        &mut self,
        task: Task,
        values: Vec<Type>,
        offset: usize,
    ) -> Result<Type, ae_span::Diagnostic> {
        let depth = self.tables.generics.instantiation_trace.len();
        let result = self.run_layout_tasks(task, values, offset);
        self.tables.generics.instantiation_trace.truncate(depth);
        result
    }

    fn run_layout_tasks(
        &mut self,
        task: Task,
        mut values: Vec<Type>,
        offset: usize,
    ) -> Result<Type, ae_span::Diagnostic> {
        let mut work = vec![task];
        while let Some(task) = work.pop() {
            match task {
                Task::Resolve(payload, args) => match payload {
                    Payload::Concrete(ty) => values.push(ty),
                    Payload::Param(i) => values.push(args[i]),
                    Payload::PointerParam { mutable, param } => {
                        let id = self.tables.ctx.intern_pointee(args[param]);
                        values.push(if mutable {
                            Type::PtrMut(id)
                        } else {
                            Type::Ptr(id)
                        });
                    }
                    Payload::Vector(element) => {
                        work.push(Task::Vector);
                        work.push(Task::Resolve(*element, args));
                    }
                    Payload::Map(key, value) => {
                        work.push(Task::Map);
                        work.push(Task::Resolve(*value, args.clone()));
                        work.push(Task::Resolve(*key, args));
                    }
                    Payload::Nested(i) => {
                        let shape = &self.tables.generics.nested_shapes[i];
                        let family = if shape.is_struct {
                            Family::Struct
                        } else {
                            Family::Enum
                        };
                        work.push(Task::Apply(family, shape.gid, shape.args.len()));
                        work.extend(
                            shape
                                .args
                                .iter()
                                .rev()
                                .map(|p| Task::Resolve(p.clone(), args.clone())),
                        );
                    }
                },
                Task::Vector => {
                    let element = values.pop().expect("vector element");
                    values.push(Type::Vector(self.tables.ctx.intern_vector_elem(element)));
                }
                Task::Map => {
                    let value = values.pop().expect("map value");
                    let key = values.pop().expect("map key");
                    if !matches!(key, Type::String | Type::Int(crate::frontend::IntTy::I64)) {
                        return Err(self.error_at(offset, "map keys must be string or i64"));
                    }
                    if !matches!(value, Type::Int(_) | Type::Float(_) | Type::String) {
                        return Err(self.error_at(offset, "map values must be i64, f64 or string"));
                    }
                    values.push(Type::MapOf(self.tables.ctx.intern_map_types(key, value)));
                }
                Task::Apply(family, gid, count) => {
                    let args: Rc<[Type]> = values.split_off(values.len() - count).into();
                    let key = specialization_key(gid, &args, self.tables.ctx);
                    let generics = &self.tables.generics;
                    let (kind, name, arity, used, limit, cached) = match family {
                        Family::Struct => {
                            let d = &generics.struct_defs[gid];
                            (
                                "struct",
                                &d.name,
                                d.params.len(),
                                self.tables
                                    .structs
                                    .len()
                                    .saturating_sub(PRELUDE_STRUCT_COUNT),
                                MAX_STRUCT_TYPES,
                                generics.struct_done.get(&key).map(|&id| Type::Struct(id)),
                            )
                        }
                        Family::Enum => {
                            let d = &generics.defs[gid];
                            (
                                "enum",
                                &d.name,
                                d.params.len(),
                                self.tables.enums.len(),
                                MAX_ENUM_TYPES,
                                generics
                                    .done
                                    .get(&key)
                                    .map(|&id| Type::Enum(self.tables.enums[id].name, id)),
                            )
                        }
                    };
                    if count != arity {
                        return Err(self.error_at(
                            offset,
                            &format!("'{name}' takes {arity} type argument(s), found {count}"),
                        ));
                    }
                    if let Some(ty) = cached {
                        values.push(ty);
                        continue;
                    }
                    let display = self.instantiation_display(name, &args);
                    let trace = &generics.instantiation_trace;
                    if trace
                        .iter()
                        .any(|(k, active, _)| *k == kind && *active == key)
                    {
                        return Err(self.error_at(offset, &format!("'{name}' is already being instantiated with these type arguments; the expansion would never finish (instantiated: {})", self.instantiation_trace(&display))));
                    }
                    if used + trace.iter().filter(|(k, _, _)| *k == kind).count() >= limit {
                        return Err(self.error_at(offset, &format!("generic instantiation budget exceeded ({limit} {kind} types) at '{name}' (instantiated: {})",self.instantiation_trace(&display))));
                    }
                    self.tables
                        .generics
                        .instantiation_trace
                        .push((kind, key.clone(), display));
                    work.push(Task::Finish(family, gid, args.clone(), key, values.len()));
                    let defs = &self.tables.generics;
                    match family {
                        Family::Struct => work.extend(
                            defs.struct_defs[gid]
                                .fields
                                .iter()
                                .rev()
                                .map(|(_, p)| Task::Resolve(p.clone(), args.clone())),
                        ),
                        Family::Enum => work.extend(
                            defs.defs[gid]
                                .variants
                                .iter()
                                .rev()
                                .flat_map(|(_, fields)| fields.iter().rev())
                                .map(|p| Task::Resolve(p.clone(), args.clone())),
                        ),
                    }
                }
                Task::Finish(family, gid, args, key, start) => {
                    self.tables.generics.instantiation_trace.pop();
                    let fields = values.split_off(start);
                    let ty = match family {
                        Family::Struct => {
                            self.finish_struct_layout(gid, args.to_vec(), key, fields, offset)?
                        }
                        Family::Enum => {
                            self.finish_enum_layout(gid, args.to_vec(), key, fields, offset)?
                        }
                    };
                    values.push(ty);
                }
            }
        }
        debug_assert_eq!(values.len(), 1);
        Ok(values.pop().expect("layout result"))
    }

    fn finish_enum_layout(
        &mut self,
        gid: usize,
        args: Vec<Type>,
        key: String,
        fields: Vec<Type>,
        offset: usize,
    ) -> Result<Type, ae_span::Diagnostic> {
        let def = self.tables.generics.defs[gid].clone();
        let mut types = fields.into_iter();
        let variants: Vec<(String, Vec<Type>)> = def
            .variants
            .iter()
            .map(|(name, payloads)| (name.clone(), types.by_ref().take(payloads.len()).collect()))
            .collect();
        if def.is_copy {
            for (vname, fields) in &variants {
                for &ty in fields {
                    if !is_copy_type(ty, self.tables.structs, self.tables.enums) {
                        return Err(self.error_at(offset, &format!(
                            "cannot derive Copy for enum '{}': variant '{}' payload of type {} is not Copy",
                            def.name, vname, ty.name(self.tables.ctx),
                        )).with_code("E0302"));
                    }
                }
            }
        }
        // The prelude Option/Result are Copy when every instantiated payload
        // is Copy: `Option[i64]` and `Result[i64, i64]` copy, while
        // `Option[string]` and `Result[i64, string]` keep ownership.
        let prelude_copy = matches!(def.name.as_str(), "Option" | "Result")
            && variants.iter().all(|(_, fields)| {
                fields
                    .iter()
                    .all(|ty| is_copy_type(*ty, self.tables.structs, self.tables.enums))
            });
        let is_copy = def.is_copy || prelude_copy;
        let display = format!(
            "{}[{}]",
            def.name,
            args.iter()
                .map(|t| t.name(self.tables.ctx))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let interned: &'static str = Box::leak(display.into_boxed_str());
        let eid = self.tables.enums.len();
        self.tables.enums.push(EnumDef {
            name: interned,
            variants,
            file: def.file,
            public: def.public,
            pattern: def.name,
            aliases: Vec::new(),
            is_copy,
        });
        self.tables.generics.done.insert(key, eid);
        // Method calls on the instantiation resolve through its generic impl
        // block (same machinery as generic structs, ADR-0187/0196).
        self.tables.generics.enum_origin.insert(eid, (gid, args));
        Ok(Type::Enum(interned, eid))
    }

    fn finish_struct_layout(
        &mut self,
        gid: usize,
        args: Vec<Type>,
        key: String,
        types: Vec<Type>,
        offset: usize,
    ) -> Result<Type, ae_span::Diagnostic> {
        let def = self.tables.generics.struct_defs[gid].clone();
        let fields: Vec<_> = def
            .fields
            .into_iter()
            .zip(types)
            .map(|((name, _), ty)| (name, ty))
            .collect();
        if def.is_copy {
            for (fname, ty) in &fields {
                if !is_copy_type(*ty, self.tables.structs, self.tables.enums) {
                    return Err(self.error_at(offset, &format!(
                        "cannot derive Copy for struct '{}': field '{}' of type {} is not Copy",
                        def.name, fname, ty.name(self.tables.ctx),
                    )).with_code("E0302"));
                }
            }
            if self
                .tables
                .generics
                .generic_impls
                .get(&def.name)
                .is_some_and(|imp| imp.methods.iter().any(|m| m.name == "drop"))
            {
                return Err(self
                    .error_at(
                        offset,
                        &format!("cannot implement 'drop' for Copy struct '{}'", def.name),
                    )
                    .with_code("E0302"));
            }
        }
        let display = format!(
            "{}[{}]",
            def.name,
            args.iter()
                .map(|t| t.name(self.tables.ctx))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let sid = self.tables.structs.len();
        self.tables.structs.push(StructDef {
            name: display,
            fields,
            file: def.file,
            public: def.public,
            repr_c: false,
            is_copy: def.is_copy,
            drop_fn: None,
            drop_returns_unit: false,
        });
        self.tables.generics.struct_done.insert(key, sid);
        // Remember which declaration and arguments produced this layout, so
        // method calls on the instantiation can resolve through its generic
        // impl block (ADR-0187).
        self.tables
            .generics
            .struct_origin
            .insert(sid, (gid, args.clone()));
        if self
            .tables
            .generics
            .generic_impls
            .get(&def.name)
            .is_some_and(|imp| imp.methods.iter().any(|m| m.name == "drop"))
        {
            let drop_inst =
                self.instantiate_impl_method(&def.name, "drop", sid, gid, &args, offset)?;
            self.tables.structs[sid].drop_fn = Some(drop_inst.0);
            self.tables.structs[sid].drop_returns_unit = drop_inst.2 == Type::Unit;
        }
        Ok(Type::Struct(sid))
    }
}
