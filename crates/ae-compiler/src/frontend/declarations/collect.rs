use crate::frontend::*;
use ae_syntax::declaration::{parse_declaration_attributes, parse_extern_function_prefix, Declaration, DeclarationAttribute, DeclarationKind, MAX_FUNCTION_PARAMETERS};

impl Parser<'_> {
    pub(in crate::frontend) fn collect_functions(&mut self, next_id: &mut usize, body_start: usize) -> Result<Vec<Declaration>, ae_span::Diagnostic> {
        // Traits are registered before anything else so a bound in the same
        // file can name a trait declared later; cross-file traits already
        // exist because imports load first.
        use ae_syntax::declaration::parse_declaration_tokens;

        let declarations = parse_declaration_tokens(&self.cursor.file, self.cursor.source, &self.cursor.tokens, body_start);
        match &declarations {
            Ok(declarations) => {
                let mut cursor = body_start;
                for declaration in declarations {
                    if !matches!(declaration.kind, DeclarationKind::Trait { .. }) {
                        continue;
                    }
                    // A declaration range includes leading attributes and modifiers such as 'pub'.
                    // The trait parser starts at the trait keyword itself.
                    while self.cursor.tokens[cursor].offset < declaration.range.start {
                        cursor += 1;
                    }
                    let (_, end) = parse_declaration_attributes(&self.cursor.file, self.cursor.source, &self.cursor.tokens, cursor)?;
                    self.cursor.pos = end;
                    self.take_pub();
                    self.parse_trait_def()?;
                    cursor = self.cursor.pos;
                }
            }
            Err(_) => {
                // Keep the compiler's diagnostic precedence for malformed
                // declarations while the syntax parser is being migrated.
                self.cursor.pos = body_start;
                while let Some(trait_start) = ae_syntax::declaration::next_top_level_trait(&self.cursor.tokens, self.cursor.pos) {
                    self.cursor.pos = trait_start;
                    self.parse_trait_def()?;
                }
            }
        }
        let function_bodies: Vec<_> = declarations.as_ref().map(|declarations| {
            declarations.iter().filter_map(|declaration| {
                if matches!(declaration.kind, DeclarationKind::Function { .. }) {
                    declaration.body.clone()
                } else {
                    None
                }
            }).collect()
        }).unwrap_or_default();
        self.cursor.pos = body_start;
        let mut seen = std::collections::HashSet::new();
        while *self.current() != Kind::Eof {
            let declaration_start = self.cursor.tokens[self.cursor.pos].offset;
            let parsed_declaration = declarations.as_ref().ok().and_then(|items| {
                let index = items.binary_search_by_key(&declaration_start, |item| item.range.start).ok()?;
                Some(&items[index])
            });
            let parsed_parameters = parsed_declaration.and_then(|item| match &item.kind {
                DeclarationKind::Function { parameters, .. } => Some(parameters.as_slice()),
                _ => None,
            });
            // `#[repr(C)]` is the language's one attribute (M2.12 U8): it
            // pins the struct's layout for the C ABI. The bracket shape is
            // parsed literally, and anything but repr(C) is rejected by
            // name so a typo cannot silently mean "no attribute". The
            // attribute may precede or follow `pub`.
            let (attributes, end) = parse_declaration_attributes(&self.cursor.file, self.cursor.source, &self.cursor.tokens, self.cursor.pos)?;
            self.cursor.pos = end;
            let public = self.take_pub();
            let repr_c = attributes.contains(&DeclarationAttribute::ReprC);
            let no_mangle = attributes.contains(&DeclarationAttribute::NoMangle);
            let derive_copy = attributes.contains(&DeclarationAttribute::DeriveCopy);
            let deprecated = attributes.contains(&DeclarationAttribute::Deprecated);
            let unstable = attributes.contains(&DeclarationAttribute::Unstable);
            if repr_c && *self.current() != Kind::Struct {
                return Err(self.fail("'#[repr(C)]' applies to a struct declaration"));
            }
            if no_mangle && *self.current() != Kind::Extern {
                return Err(self.fail("'#[no_mangle]' applies to an 'extern \"C\" fn' definition"));
            }
            if derive_copy && !matches!(*self.current(), Kind::Struct | Kind::Enum) {
                return Err(self.fail("'#[derive(Copy)]' applies to a struct or enum declaration"));
            }
            if deprecated && !matches!(*self.current(), Kind::Fn | Kind::Unsafe) {
                return Err(self.fail("'#[deprecated]' applies to a function declaration"));
            }
            if *self.current() == Kind::Struct {
                let parsed_fields = parsed_declaration.and_then(|item| match &item.kind {
                    DeclarationKind::Struct { fields } => Some(fields.as_slice()),
                    _ => None,
                });
                self.parse_struct_def(public, repr_c, derive_copy, parsed_fields)?;
                continue;
            }
            if *self.current() == Kind::Enum {
                let parsed_variants = parsed_declaration.and_then(|item| match &item.kind {
                    DeclarationKind::Enum { variants } => Some(variants.as_slice()),
                    _ => None,
                });
                self.parse_enum_def(public, derive_copy, parsed_variants)?;
                continue;
            }
            if *self.current() == Kind::Trait { self.skip_trait_def()?; continue; }
            if *self.current() == Kind::Impl { self.collect_impl(next_id)?; continue; }
            if *self.current() == Kind::Extern {
                // M2.12 slice 4 (spec/unsafe.md 4.1): `extern "C" fn name(params) -> ret;`
                // names a C symbol the program links against. No body, no
                // definition in the generated C — the call site references
                // the symbol by name. Slice 4 restricts the shapes to the
                // scalars the C ABI passes in registers.
                let (_, end) = parse_extern_function_prefix(&self.cursor.file, self.cursor.source, &self.cursor.tokens, self.cursor.pos)?;
                self.cursor.pos = end;
                let name = self.identifier()?;
                if !seen.insert(name.clone()) { return Err(self.fail(&format!("duplicate function '{name}'"))); }
                self.take(Kind::LParen)?;
                let sig_offset = self.cursor.tokens[self.cursor.pos.saturating_sub(1)].offset;
                let mut types = Vec::new();
                if *self.current() != Kind::RParen {
                    loop {
                        if types.len() >= MAX_FUNCTION_PARAMETERS { return Err(self.fail(&format!("function parameter limit exceeded ({MAX_FUNCTION_PARAMETERS})"))); }
                        let parsed = parsed_parameters.and_then(|parameters| parameters.get(types.len()));
                        self.parameter_binding(parsed)?;
                        self.take(Kind::Colon)?;
                        types.push(self.parameter_type()?);
                        if *self.current() != Kind::Comma { break; }
                        self.cursor.pos += 1;
                    }
                }
                self.take(Kind::RParen)?;
                self.take(Kind::Arrow)?;
                let ret = self.return_annotation()?;
                for ty in types.iter().chain(std::iter::once(&ret)) {
                    if !self.c_abi_shape(ty, sig_offset) {
                        let shown = match ty {
                            Type::Struct(sid) => self.tables.structs[*sid].name.clone(),
                            _ => ty.name(self.tables.ctx),
                        };
                        return Err(self.error_at(sig_offset, &format!("'{shown}' cannot cross the C ABI; scalars, '#[repr(C)]' structs, and '*const T'/'*mut T' can")).with_code("E0702"));
                    }
                }
                if name == "main" { return Err(self.fail("main cannot be an extern declaration")); }
                self.tables.generics.next_fn_id = self.tables.generics.next_fn_id.max(*next_id);
                let id = self.tables.generics.next_fn_id;
                self.tables.generics.next_fn_id += 1;
                *next_id = self.tables.generics.next_fn_id;
                // An exposure's body is safe ae code (spec/unsafe.md 4.2):
                // calls from ae are safe — extern_c stays false. The C name
                // rides the exposure registry, not this flag.
                let signature = if no_mangle {
                    Signature { id, params: types.clone(), ret, file: self.cursor.file.clone(), public, extern_c: false }
                } else {
                    Signature { id, params: types.clone(), ret, file: self.cursor.file.clone(), public, extern_c: true }
                };
                if self.tables.functions.insert(name.clone(), signature).is_some() {
                    return Err(self.fail(&format!("duplicate function '{name}' (already defined in an imported file)")));
                }
                self.tables.ctx.register_extern(id, name.clone(), types, ret);
                if no_mangle {
                    // An exposure (M2.12 U7): the body parses in the body
                    // pass, under the id this signature registered. The C
                    // name IS the function's emitted name. A bodyless
                    // declaration has nothing to expose — its symbol is the
                    // C name already — so the attribute is rejected.
                    if *self.current() != Kind::LBrace {
                        return Err(self.error_at(sig_offset, "'#[no_mangle]' applies to an 'extern \"C\" fn' definition; a declaration's symbol is its own name already"));
                    }
                    self.tables.ctx.register_exposure(id, name.clone());
                    // The id joins id_order at this position: the body pass
                    // lines up result.len() against it (main included).
                    self.tables.id_order.push(id);
                    self.skip_signature_body(&function_bodies)?;
                } else {
                    self.take(Kind::Semi)?;
                }
                continue;
            }
            // `unsafe fn` (M2.12 slice 5): the body parses like any other
            // function — unchecked memory access inside it still needs its
            // own `unsafe` blocks — but calling it requires `unsafe`.
            // `unsafe fn` (M2.12 slice 5): the body parses like any other
            // function — unchecked memory access inside it still needs its
            // own `unsafe` blocks — but calling it requires `unsafe`. The
            // precondition doc comment is the author’s half of the deal
            // (spec/unsafe.md 6): presence is enforced here, truth cannot be.
            let is_unsafe_fn = if *self.current() == Kind::Unsafe {
                let fn_offset = self.cursor.tokens[self.cursor.pos].offset;
                if !ae_syntax::has_doc_comment_above(self.cursor.source, fn_offset) {
                    return Err(self.fail("an unsafe fn carries a doc comment naming its preconditions (what the caller must guarantee: validity, aliasing, thread context)").with_code("E0704"));
                }
                self.cursor.pos += 1;
                self.take(Kind::Fn)?;
                true
            } else { self.take(Kind::Fn)?; false };
            let name = self.identifier()?;
            if deprecated { self.tables.ctx.deprecated_fns.insert(name.clone()); }
            if unstable { self.tables.ctx.unstable_fns.insert(name.clone()); }
            if !seen.insert(name.clone()) { return Err(self.fail(&format!("duplicate function '{name}'"))); }
            if *self.current() == Kind::LBracket {
                // A generic function has no signature of its own: only its
                // instantiations exist, and each gets an id when constructed.
                if name == "main" { return Err(self.fail("main cannot be generic")); }
                let declared_at = self.cursor.tokens[self.cursor.pos].offset;
                let declared = self.type_params_with_bounds()?;
                let params: Vec<String> = declared.iter().map(|(n, _, _)| n.clone()).collect();
                let bounds: Vec<Vec<Bound>> = declared.iter().map(|(_, b, _)| b.clone()).collect();
                let trait_bounds: Vec<Vec<usize>> = declared.into_iter().map(|(_, _, t)| t).collect();
                let start = self.cursor.pos;
                let end = if let Some(body) = parsed_declaration.and_then(|item| item.body.as_ref()) {
                    self.advance_to_body_end(body.end);
                    self.cursor.pos
                } else {
                    self.skip_function_body()?
                };
                audit_generic_fn(&self.cursor.file, self.cursor.source, self.cursor.tokens.as_ref(), start, end, &name, &params, &bounds, declared_at, self.tables.ctx)?;
                check_generic_fn_trait_methods(
                    &self.cursor.file,
                    self.cursor.source,
                    self.cursor.tokens.as_ref(),
                    start,
                    end,
                    &name,
                    &params,
                    &trait_bounds,
                    &self.tables.generics.traits,
                    parsed_parameters,
                )?;
                let gid = self.tables.generics.fn_defs.len();
                self.tables.generics.fn_names.insert(name.clone(), gid);
                let bindings = parsed_parameters.map(Rc::from);
                let returns = parsed_declaration.and_then(|item| match &item.kind {
                    DeclarationKind::Function { returns, .. } => returns.clone(),
                    _ => None,
                });
                self.tables.generics.fn_defs.push(GenericFn { name, bindings, returns, params, bounds, trait_bounds, start, tokens: Rc::clone(&self.cursor.tokens), source: Rc::clone(&self.cursor.shared_source), file: self.cursor.file.clone(), public });
                continue;
            }
            self.take(Kind::LParen)?;
            let mut types = Vec::new();
            if *self.current() != Kind::RParen {
                loop {
                    if types.len() >= MAX_FUNCTION_PARAMETERS { return Err(self.fail(&format!("function parameter limit exceeded ({MAX_FUNCTION_PARAMETERS})"))); }
                    let parsed = parsed_parameters.and_then(|parameters| parameters.get(types.len()));
                    let (parameter, _, _) = self.parameter_binding(parsed)?;
                    if RESERVED.contains(&parameter.as_str()) { return Err(self.fail(&format!("'{parameter}' is a built-in name and cannot be a parameter"))); }
                    self.take(Kind::Colon)?;
                    types.push(self.parameter_type()?);
                    if *self.current() != Kind::Comma { break; }
                    self.cursor.pos += 1;
                }
            }
            self.take(Kind::RParen)?;
            if RESERVED.contains(&name.as_str()) { return Err(self.fail(&format!("'{name}' is a built-in and cannot be redefined"))); }
            // Ids are unique across all files of a program, and share one
            // space with generic instantiations, so keep the counter in the
            // shared state and fold the per-file value in.
            self.tables.generics.next_fn_id = self.tables.generics.next_fn_id.max(*next_id);
            let id = self.tables.generics.next_fn_id;
            self.tables.generics.next_fn_id += 1;
            *next_id = self.tables.generics.next_fn_id;
            self.tables.id_order.push(id);
            if name == "main" {
                if !types.is_empty() { return Err(self.fail("main cannot have parameters")); }
            } else {
                let ret = if *self.current() == Kind::Arrow {
                    self.cursor.pos += 1;
                    if *self.current() == Kind::Impl {
                        self.cursor.pos += 1;
                        let (kind, sig) = self.parse_callable_bound()?;
                        let env_sid = self.tables.structs.len();
                        self.tables.structs.push(StructDef {
                            name: format!("__ae_impl_fn_{id}"),
                            fields: Vec::new(),
                            file: self.cursor.file.clone(),
                            public: false,
                            repr_c: false,
                            is_copy: false,
                            drop_fn: None,
                            drop_returns_unit: false,
                        });
                        self.tables.generics.next_fn_id = self.tables.generics.next_fn_id.max(*next_id);
                        let wrapper_fn_id = self.tables.generics.next_fn_id;
                        self.tables.generics.next_fn_id += 1;
                        *next_id = self.tables.generics.next_fn_id;
                        let info = ImplFnInfo { env_sid, wrapper_fn_id, kind, sig };
                        self.tables.generics.impl_fns.insert(id, info);
                        self.tables.generics.closure_envs.insert(env_sid, ClosureEnvInfo { env_sid, wrapper_fn_id, kind, sig });
                        Type::Struct(env_sid)
                    } else {
                        self.return_annotation()?
                    }
                } else {
                    Type::Unit
                };
                // A public signature may not name a type importers cannot see;
                // catching it here beats a puzzling error at every call site.
                if public { self.check_export_types(&name, &types, ret)?; }
                let signature = Signature { id, params: types, ret, file: self.cursor.file.clone(), public, extern_c: false };
                if self.tables.functions.insert(name.clone(), signature).is_some() {
                    return Err(self.fail(&format!("duplicate function '{name}' (already defined in an imported file)")));
                }
                if is_unsafe_fn { self.tables.ctx.register_unsafe_fn(id); }
            }
            self.skip_signature_body(&function_bodies)?;
        }
        // main presence is checked once per program, not per file.
        self.cursor.pos = body_start;
        Ok(declarations.unwrap_or_default())
    }
    fn skip_signature_body(&mut self, bodies: &[std::ops::Range<usize>]) -> Result<(), ae_span::Diagnostic> {
        let start = self.cursor.tokens[self.cursor.pos].offset;
        if let Ok(index) = bodies.binary_search_by_key(&start, |body| body.start) {
            let end = bodies[index].end;
            self.advance_to_body_end(end);
            return Ok(());
        }
        self.skip_balanced_braces()
    }

}
