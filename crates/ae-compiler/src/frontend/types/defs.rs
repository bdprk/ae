//! Struct and enum declaration parsing and struct literal constructors.

use super::*;

impl EnumDef {
    pub(in crate::frontend) fn variant_payload(&self, name: &str) -> Option<(usize, &[Type])> {
        self.variants.iter().enumerate().find_map(|(index, (variant, payload))| {
            (variant == name).then_some((index, payload.as_slice()))
        })
    }
}

impl Parser<'_> {
    pub(in crate::frontend) fn constructor_field(
        &self,
        sid: usize,
        name: &str,
        slots: &[Option<Expr>],
        diagnostic_pos: Option<usize>,
    ) -> Result<(usize, Type), ae_span::Diagnostic> {
        let def = &self.tables.structs[sid];
        let diagnostic = |message: String| match diagnostic_pos {
            Some(offset) => self.error_at(offset, &message),
            None => self.fail(&message),
        };
        let (index, (_, ty)) = def.fields.iter().enumerate().find(|(_, (field, _))| field == name)
            .ok_or_else(|| diagnostic(format!("struct '{}' has no field '{}'", def.name, name)))?;
        if slots[index].is_some() {
            return Err(diagnostic(format!("field '{}' specified twice", name)));
        }
        Ok((index, *ty))
    }

    pub(in crate::frontend) fn finish_struct_literal(
        &self,
        sid: usize,
        offset: usize,
        slots: Vec<Option<Expr>>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        let def = &self.tables.structs[sid];
        let values = slots.into_iter().enumerate().map(|(i, slot)| {
            slot.ok_or_else(|| self.error_at(offset, &format!("missing field '{}' in '{}' construction", def.fields[i].0, def.name)))
        }).collect::<Result<_, _>>()?;
        Ok((Expr::StructLit(sid, values), Type::Struct(sid)))
    }

    // `enum Name { ... }` or `enum Name[T, U] { ... }`. A generic declaration
    // produces no layout at all; only instantiations do (ADR-21).
    pub(in crate::frontend) fn parse_enum_def(
        &mut self,
        public: bool,
        is_copy: bool,
        parsed_variants: Option<&[ae_syntax::declaration::EnumVariant]>,
    ) -> Result<(), ae_span::Diagnostic> {
        self.cursor.pos += 1;
        let name = self.identifier()?;
        if RESERVED.contains(&name.as_str()) { return Err(self.fail(&format!("'{}' is a built-in name and cannot be an enum", name))); }
        if self.tables.struct_names.contains_key(&name) || self.tables.generics.struct_names.contains_key(&name) { return Err(self.fail(&format!("'{}' is already a struct", name))); }
        if self.tables.enum_names.contains_key(&name) || self.tables.generics.names.contains_key(&name) { return Err(self.fail(&format!("duplicate enum '{}'", name))); }
        let params = self.type_params()?;
        self.take(Kind::LBrace)?;
        // A NON-generic enum reserves its id and registers its name before the
        // variants: a payload may reference the enum itself through a generic
        // container (`Cons(i64, Box[List])`), and the slot must already be
        // occupied so the payload reader can name it. The definition is patched
        // into the same slot below; a generic declaration keeps its deferred
        // shape branch (the instantiation resolves the self-name later).
        let id = if params.is_empty() {
            let reserved = self.tables.enums.len();
            let interned: &'static str = Box::leak(name.clone().into_boxed_str());
            self.tables.enum_names.insert(name.clone(), reserved);
            self.tables.enums.push(EnumDef {
                name: interned,
                variants: Vec::new(),
                file: self.cursor.file.clone(),
                public,
                pattern: name.clone(),
                aliases: Vec::new(),
                is_copy,
            });
            Some(reserved)
        } else {
            None
        };
        let mut variants: Vec<(String, Vec<Payload>)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        while *self.current() != Kind::RBrace {
            let parsed_variant = parsed_variants.and_then(|items| items.get(variants.len()));
            let vname = match parsed_variant {
                Some(variant) if variant.range.start == self.cursor.tokens[self.cursor.pos].offset => {
                    self.cursor.pos += 1;
                    variant.name.clone()
                }
                _ => self.identifier()?,
            };
            if !seen.insert(vname.clone()) { return Err(self.fail(&format!("duplicate variant '{}' in enum '{}'", vname, name))); }
            let mut fields = Vec::new();
            if *self.current() == Kind::LParen {
                self.cursor.pos += 1;
                if *self.current() != Kind::RParen {
                    loop {
                        if fields.len() >= 16 { return Err(self.fail("variant payload limit exceeded (16)")); }
                        let ty_offset = self.cursor.tokens[self.cursor.pos].offset;
                        let fty = self.variant_payload(&params)?;
                        if let Some(id) = id
                            && let Payload::Concrete(ty) = fty
                            && type_contains_self(
                                ty,
                                Type::Enum(self.tables.enums[id].name, id),
                                self.tables.structs,
                                self.tables.enums,
                                self.tables.ctx,
                                &mut std::collections::HashSet::new(),
                                0,
                            )
                        {
                            return Err(self
                                .error_at(ty_offset, &format!(
                                    "variant '{}' of '{}' would contain itself; a recursive payload needs a pointer, Box[T], or an indirection",
                                    vname, name,
                                ))
                                .with_code("E0303"));
                        }
                        fields.push(fty);
                        if *self.current() != Kind::Comma { break; }
                        self.cursor.pos += 1;
                    }
                }
                self.take(Kind::RParen)?;
            }
            variants.push((vname, fields));
            if *self.current() == Kind::Comma { self.cursor.pos += 1; }
        }
        self.take(Kind::RBrace)?;
        if variants.is_empty() { return Err(self.fail(&format!("enum '{}' needs at least one variant", name))); }
        if variants.len() > 256 { return Err(self.fail("enum variant limit exceeded (256)")); }
        if let Some(id) = id {
            let concrete: Vec<(String, Vec<Type>)> = variants.into_iter().map(|(vname, fields)| (vname, fields.into_iter().map(|p| match p {
                Payload::Concrete(ty) => ty,
                Payload::Param(_) | Payload::Nested(_) | Payload::Vector(_) | Payload::Map(_, _) | Payload::PointerParam { .. } => unreachable!("a non-generic enum has no type parameters"),
            }).collect())).collect();
            if is_copy {
                for (vname, fields) in &concrete {
                    for &ty in fields {
                        if !is_copy_type(ty, self.tables.structs, self.tables.enums) {
                            return Err(self.fail(&format!(
                                "cannot derive Copy for enum '{}': variant '{}' payload of type {} is not Copy",
                                name, vname, ty.name(self.tables.ctx),
                            )).with_code("E0302"));
                        }
                    }
                }
            }
            // The reserved slot carries the declaration's name and attributes;
            // only the payloads were unknown while the variants were read.
            self.tables.enums[id].variants = concrete;
        } else {
            let gid = self.tables.generics.defs.len();
            self.tables.generics.names.insert(name.clone(), gid);
            self.tables.generics.defs.push(GenericEnum { name, params, variants, file: self.cursor.file.clone(), public, is_copy });
        }
        Ok(())
    }

    pub(in crate::frontend) fn parse_struct_def(
        &mut self,
        public: bool,
        repr_c: bool,
        is_copy: bool,
        parsed_fields: Option<&[ae_syntax::declaration::TypedName]>,
    ) -> Result<(), ae_span::Diagnostic> {
        self.cursor.pos += 1;
        let name_offset = self.cursor.tokens[self.cursor.pos].offset;
        let name = self.identifier()?;
        if RESERVED.contains(&name.as_str()) { return Err(self.fail(&format!("'{}' is a built-in name and cannot be a struct", name))); }
        if self.tables.struct_names.contains_key(&name) || self.tables.generics.struct_names.contains_key(&name) { return Err(self.fail(&format!("duplicate struct '{}'", name))); }
        if self.tables.enum_names.contains_key(&name) || self.tables.generics.names.contains_key(&name) { return Err(self.fail(&format!("'{}' is already an enum", name))); }
        let params = self.type_params()?;
        self.take(Kind::LBrace)?;
        // A NON-generic struct reserves its id and registers its name before
        // the fields: a field may reference the struct itself through a
        // pointer (`next: *mut Node`), and the slot must already be occupied
        // so the field loop and any nested instantiation during it cannot
        // take it. The definition is patched into the same slot below (the
        // layout is not final until every field type has resolved). A generic
        // declaration registers nothing here — a self-reference spells as a
        // nested instantiation (`next: *mut List[T]`), which the field-type
        // reader defers as a shape, so the generic branch below stays the
        // sole registration.
        let id = if params.is_empty() {
            let reserved = self.tables.structs.len();
            self.tables.struct_names.insert(name.clone(), reserved);
            self.tables.structs.push(StructDef {
                name: name.clone(),
                fields: Vec::new(),
                file: self.cursor.file.clone(),
                public,
                repr_c,
                is_copy,
                drop_fn: None,
                drop_returns_unit: false,
            });
            Some(reserved)
        } else {
            None
        };
        let mut fields: Vec<(String, Payload)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        while *self.current() != Kind::RBrace {
            let parsed_field = parsed_fields.and_then(|items| items.get(fields.len()));
            let fname = match parsed_field {
                Some(field) if field.name_range.start == self.cursor.tokens[self.cursor.pos].offset => {
                    self.cursor.pos += 1;
                    field.name.clone()
                }
                _ => self.identifier()?,
            };
            if !seen.insert(fname.clone()) { return Err(self.fail(&format!("duplicate field '{}' in struct '{}'", fname, name))); }
            self.take(Kind::Colon)?;
            let ty_offset = self.cursor.tokens[self.cursor.pos].offset;
            let fty = self.field_type(&params)?;
            if let Some(id) = id
                && let Payload::Concrete(ty) = fty
                && type_contains_self(
                    ty,
                    Type::Struct(id),
                    self.tables.structs,
                    self.tables.enums,
                    self.tables.ctx,
                    &mut std::collections::HashSet::new(),
                    0,
                )
            {
                return Err(self
                    .error_at(ty_offset, &format!(
                        "field '{}' of '{}' would contain itself; a recursive field needs a pointer, Box[T], or an enum wrapper",
                        fname, name,
                    ))
                    .with_code("E0303"));
            }
            if repr_c {
                let owned = match &fty {
                    Payload::Concrete(Type::Struct(sid)) if self.tables.structs[*sid].repr_c => false,
                    Payload::Concrete(ty) => ty.owned(),
                    Payload::Nested(_) | Payload::Vector(_) | Payload::Map(_, _) | Payload::PointerParam { .. } => false,
                    Payload::Param(_) => false,
                };
                if owned {
                    return Err(self.fail(&format!("field '{}' of '{}' owns storage, so the struct cannot claim a C layout; '#[repr(C)]' structs hold scalars and other '#[repr(C)]' structs", fname, name)));
                }
            }
            fields.push((fname, fty));
            if *self.current() == Kind::Comma { self.cursor.pos += 1; }
        }
        self.take(Kind::RBrace)?;
        if repr_c && fields.is_empty() {
            return Err(self.error_at(name_offset, &format!("'{}' must have at least one field to claim a C layout", name)));
        }
        if params.is_empty() {
            // A non-generic struct may still carry nested instantiations
            // (`entries: Pair[i64, Pair[string, f64]]`); their arguments are
            // all concrete, so they resolve immediately with no parameters.
            // The id is already reserved above; the fields patch into it.
            let mut concrete = Vec::new();
            for (fname, payload) in fields {
                let ty = match payload {
                    Payload::Concrete(ty) => ty,
                    Payload::Nested(_) | Payload::Vector(_) | Payload::Map(_, _) => self.resolve_payload(&payload, &[], name_offset)?,
                    Payload::Param(_) | Payload::PointerParam { .. } => unreachable!("a non-generic struct has no type parameters"),
                };
                if repr_c && ty.owned() && !matches!(ty, Type::Struct(sid) if self.tables.structs[sid].repr_c) {
                    return Err(self.error_at(name_offset, &format!("field '{}' of '{}' owns storage, so the struct cannot claim a C layout", fname, name)));
                }
                if is_copy && !is_copy_type(ty, self.tables.structs, self.tables.enums) {
                    return Err(self.error_at(name_offset, &format!(
                        "cannot derive Copy for struct '{}': field '{}' of type {} is not Copy",
                        name, fname, ty.name(self.tables.ctx),
                    )).with_code("E0302"));
                }
                concrete.push((fname, ty));
            }
            if let Some(id) = id {
                self.tables.structs[id].fields = concrete;
            }
        } else {
            if repr_c {
                return Err(self.fail(&format!("'{}' is generic, so it has no single C layout; '#[repr(C)]' belongs on a concrete struct", name)));
            }
            let gid = self.tables.generics.struct_defs.len();
            self.tables.generics.struct_names.insert(name.clone(), gid);
            self.tables.generics.struct_defs.push(GenericStruct { name, params, fields, file: self.cursor.file.clone(), public, is_copy });
        }
        Ok(())
    }
}

/// Whether `ty` contains `self_ty` inline: a struct field, an enum payload, and
/// an array element are stored in place, so a type that reaches itself through
/// those edges needs an infinite layout. A pointer, slice, string, vector, map,
/// function value or handle is an indirection and stops the walk. `visited`
/// bounds a walk through an unrelated cyclic type, and the depth guard is a
/// final backstop.
fn type_contains_self(
    ty: Type,
    self_ty: Type,
    structs: &[StructDef],
    enums: &[EnumDef],
    ctx: &crate::frontend::CompileContext,
    visited: &mut std::collections::HashSet<(bool, usize)>,
    depth: u32,
) -> bool {
    if depth > 64 { return false; }
    if ty == self_ty { return true; }
    match ty {
        Type::Struct(k) => {
            if !visited.insert((true, k)) { return false; }
            structs.get(k).is_some_and(|defn| {
                defn.fields.iter().any(|(_, field)| {
                    type_contains_self(*field, self_ty, structs, enums, ctx, visited, depth + 1)
                })
            })
        }
        Type::Enum(_, eid) => {
            if !visited.insert((false, eid)) { return false; }
            enums.get(eid).is_some_and(|defn| {
                defn.variants.iter().any(|(_, fields)| {
                    fields.iter().any(|field| {
                        type_contains_self(*field, self_ty, structs, enums, ctx, visited, depth + 1)
                    })
                })
            })
        }
        Type::ArrayOf(elem, _) => {
            type_contains_self(ctx.array_elem(elem), self_ty, structs, enums, ctx, visited, depth + 1)
        }
        _ => false,
    }
}
