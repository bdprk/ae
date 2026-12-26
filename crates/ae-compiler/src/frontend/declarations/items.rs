use crate::frontend::*;
use ae_syntax::declaration::{parse_declaration_attributes, parse_extern_function_prefix, Declaration, DeclarationKind, TypedName, MAX_FUNCTION_PARAMETERS};

impl Parser<'_> {
    pub(in crate::frontend) fn program(&mut self, declarations: &[Declaration]) -> Result<Vec<Function>, ae_span::Diagnostic> {
        let mut result = Vec::new();
        let mut main_found = false;
        let mut declarations = declarations.iter().peekable();
        while *self.current() != Kind::Eof {
            let start = self.cursor.tokens[self.cursor.pos].offset;
            while declarations.peek().is_some_and(|item| item.range.start < start) {
                declarations.next();
            }
            let declaration = declarations.next_if(|item| item.range.start == start);
            if let Some(item) = declaration {
                // Signatures are already registered. Only executable bodies
                // and impl methods need this pass.
                let already_collected = match item.kind {
                    DeclarationKind::Struct { .. } | DeclarationKind::Enum { .. } | DeclarationKind::Trait { .. } => true,
                    DeclarationKind::Function { .. } => !item.type_parameters.is_empty() || item.body.is_none(),
                    DeclarationKind::Impl { .. } => false,
                };
                if already_collected {
                    self.advance_to_body_end(item.range.end);
                    continue;
                }
            }
            let parsed_parameters = declaration.and_then(|item| match &item.kind {
                DeclarationKind::Function { parameters, .. } => Some(parameters.as_slice()),
                _ => None,
            });
            let (_, end) = parse_declaration_attributes(&self.cursor.file, self.cursor.source, &self.cursor.tokens, self.cursor.pos)?;
            self.cursor.pos = end;
            self.take_pub();
            if *self.current() == Kind::Struct { self.skip_struct_def(); continue; }
            if *self.current() == Kind::Enum { self.skip_enum_def(); continue; }
            if *self.current() == Kind::Trait { self.skip_trait_def()?; continue; }
            if *self.current() == Kind::Impl { self.parse_impl_bodies(&mut result)?; continue; }
            if *self.current() == Kind::Extern {
                // The signature pass registered the extern (M2.12 slice 4).
                // A declaration has no body — skip to its semicolon. An
                // exposure (`#[no_mangle]`, U7) has a body: it parses
                // exactly like a file function, under the id the signature
                // pass registered, so the emitter places it under the C name.
                let (_, end) = parse_extern_function_prefix(&self.cursor.file, self.cursor.source, &self.cursor.tokens, self.cursor.pos)?;
                self.cursor.pos = end;
                let exposure_name = self.identifier()?;
                // The signature pass decided the shape: an exposure
                // (extern_c false — its body is safe ae code) parses
                // its body here; a declaration skips to its semicolon. The
                // body's own semicolons make a blind skip wrong.
                let exposed = self.tables.functions.get(&exposure_name).map(|sig| !sig.extern_c).unwrap_or(false);
                if exposed {
                    let id = self.tables.id_order[result.len()];
                    self.sig.fn_name = exposure_name.clone();
                    result.push(self.function_rest_with_parameters(false, id, parsed_parameters)?);
                    continue;
                }
                while *self.current() != Kind::Semi {
                    if *self.current() == Kind::Eof { return Err(self.fail("expected ';' before the next declaration")); }
                    self.cursor.pos += 1;
                }
                self.cursor.pos += 1;
                continue;
            }
            if *self.current() == Kind::Unsafe { self.cursor.pos += 1; }
            self.take(Kind::Fn)?;
            let name = self.identifier()?;
            // A generic declaration has no body of its own: the signature pass
            // recorded it and an instantiation parses it later (ADR-31).
            if *self.current() == Kind::LBracket { self.skip_function_body()?; continue; }
            let is_main = name == "main";
            if is_main && main_found { return Err(self.fail("duplicate main function")); }
            if is_main { main_found = true; }
            let id = self.tables.id_order[result.len()];
            self.sig.fn_name = name.clone();
            result.push(self.function_rest_with_parameters(is_main, id, parsed_parameters)?);
        }
        // Instantiations discovered while parsing bodies have no place in the
        // file's own order, but they must still be emitted.
        result.append(&mut self.tables.pending);
        // main presence is checked once per program, not per file.
        Ok(result)
    }
    // `(params) -> Ret { body }` for one function, starting at the parameter
    // list. Shared by the file's own functions and by generic instantiations,
    // which parse the same tokens with type parameters substituted.
    pub(in crate::frontend) fn function_rest(&mut self, is_main: bool, id: usize) -> Result<Function, ae_span::Diagnostic> {
        self.function_rest_with_parameters(is_main, id, None)
    }

    pub(super) fn parameter_binding(
        &mut self,
        parsed: Option<&TypedName>,
    ) -> Result<(String, bool, std::ops::Range<usize>), ae_span::Diagnostic> {
        if let Some(parameter) = parsed {
            self.advance_to_body_end(parameter.name_range.end);
            return Ok((parameter.name.clone(), parameter.mutable, parameter.name_range.clone()));
        }
        let mutable = *self.current() == Kind::Var;
        if mutable { self.cursor.pos += 1; }
        let token = &self.cursor.tokens[self.cursor.pos];
        let range = token.offset..token.end;
        Ok((self.identifier()?, mutable, range))
    }

    pub(super) fn function_rest_with_parameters(
        &mut self,
        is_main: bool,
        id: usize,
        parsed_parameters: Option<&[TypedName]>,
    ) -> Result<Function, ae_span::Diagnostic> {
        self.take(Kind::LParen)?;
        self.tables.ctx.register_fn_name(id, self.sig.fn_name.clone());
        // Variable ids restart per function, so move tracking must too.
        self.bindings.names.clear(); self.bindings.slot_names.clear(); self.bindings.binding_ranges.clear(); self.bindings.next_var = 0; self.legacy_borrow.moved.clear(); self.legacy_borrow.partial_moves = PartialMoves::default(); self.legacy_borrow.field_move_probe = false; self.bindings.scopes.clear(); self.legacy_borrow.borrows.clear(); self.legacy_borrow.call_borrows.clear(); self.legacy_borrow.mut_borrows.clear(); self.sig.fn_once_slots.clear();
        let mut params = Vec::new();
        if *self.current() != Kind::RParen {
            loop {
                if params.len() >= MAX_FUNCTION_PARAMETERS { return Err(self.fail(&format!("function parameter limit exceeded ({MAX_FUNCTION_PARAMETERS})"))); }
                // A borrowed receiver is spelled `&self` in the source. The
                // signature pass already recorded the borrow in the receiver
                // type, so the `&` here is only spelling and is skipped before
                // the name is read (ADR-0184).
                if params.is_empty() && *self.current() == Kind::Amp {
                    self.cursor.pos += 1;
                    if *self.current() == Kind::Mut { self.cursor.pos += 1; }
                    if !matches!(self.current(), Kind::Ident(text) if text.as_str() == "self") {
                        return Err(self.fail("write '&self' or '&mut self' to borrow the receiver; any other borrowed parameter is written 'name: &Type' or 'name: &mut Type'"));
                    }
                }
                // `var` marks the parameter slot writable. The value was moved
                // in at the call site, so mutating this copy cannot be seen by
                // the caller; that difference is what keeps it safe.
                let parsed = parsed_parameters.and_then(|parameters| parameters.get(params.len()));
                let (param, mutable, binding_range) = self.parameter_binding(parsed)?;
                // A receiver carries its type from the impl, so the parameter
                // list never writes it (M1.2). Everywhere else `self` is just
                // an unknown name, which keeps the spelling from leaking out of
                // method bodies.
                if param == "self" {
                    let Some(receiver) = self.sig.receiver else {
                        return Err(self.fail("'self' is only available as the first parameter of an inherent impl method").with_code("E0107"));
                    };
                    if !params.is_empty() { return Err(self.fail("'self' must be the first parameter")); }
                    let var_id = self.bindings.next_var; self.bindings.next_var += 1;
                    // A `&mut self` receiver exists to be written through, so
                    // its slot is mutable without a `var` spelling; a `&self`
                    // or by-value receiver keeps the caller's spelling.
                    let mutable = mutable || matches!(receiver, Type::StructMut(_));
                    self.remember_slot_name(var_id, &param);
                    self.bindings.names.insert(param, (var_id, mutable, receiver));
                    self.bindings.binding_ranges.insert(var_id, binding_range);
                    params.push((var_id, receiver));
                    if *self.current() != Kind::Comma { break; }
                    self.cursor.pos += 1;
                    continue;
                }
                if RESERVED.contains(&param.as_str()) { return Err(self.fail(&format!("'{param}' is a built-in name and cannot be a parameter"))); }
                if self.bindings.names.contains_key(&param) { return Err(self.fail(&format!("duplicate parameter '{param}'"))); }
                self.take(Kind::Colon)?;
                let mut is_fn_once_param = false;
                if let Some(p) = parsed
                    && self.sig.fn_once_type_params.contains(self.cursor.source[p.ty.clone()].trim())
                {
                    is_fn_once_param = true;
                }
                let ty = self.parameter_type()?;
                // A `&mut Type` parameter exists to be written through, so
                // its slot is mutable without a `var` spelling (ADR-0185).
                let mutable = mutable || matches!(ty, Type::StructMut(_));
                let var_id = self.bindings.next_var; self.bindings.next_var += 1;
                if is_fn_once_param {
                    self.sig.fn_once_slots.insert(var_id);
                }
                self.remember_slot_name(var_id, &param);
                self.bindings.names.insert(param, (var_id, mutable, ty));
                self.bindings.binding_ranges.insert(var_id, binding_range);
                params.push((var_id, ty));
                if *self.current() != Kind::Comma { break; }
                self.cursor.pos += 1;
            }
        }
        self.take(Kind::RParen)?;
        
        let mut prev_impl_fn = None;
        let returns_type = if is_main {
            if !params.is_empty() { return Err(self.fail("main cannot have parameters")); }
            Type::Int(IntTy::I64)
        } else if *self.current() == Kind::Arrow {
            self.cursor.pos += 1;
            if *self.current() == Kind::Impl {
                self.cursor.pos += 1;
                let _ = self.parse_callable_bound()?;
                let info = self.tables.generics.impl_fns.get(&id).cloned()
                    .ok_or_else(|| self.fail("'-> impl Fn(...)' is only supported on top-level functions"))?;
                prev_impl_fn = self.sig.impl_fn_id.replace(id);
                Type::Struct(info.env_sid)
            } else {
                self.return_annotation()?
            }
        } else {
            Type::Unit
        };
        self.sig.in_main = is_main;
        self.sig.return_type = returns_type;
        // Parameter scope: lives for the whole body so return paths can
        // release owned parameters.
        self.bindings.scopes.push(params.iter().map(|&(var_id, ty)| (var_id, ty)).collect());
        let body = match self.lower_resolved_scalar_body() {
            Some(body) => body,
            None => {
                // Route-coverage report (P1.1): with AE_ROUTE_REPORT=1 the
                // legacy fallback names each function it takes, so a corpus
                // run measures how much of the front end still depends on
                // the old body parser. Behaviour is unchanged.
                if std::env::var_os("AE_ROUTE_REPORT").is_some() {
                    let offset = self.cursor.tokens.get(self.cursor.pos).map(|token| token.offset).unwrap_or(0);
                    eprintln!("route legacy function id={id} at {offset}");
                }
                // The resolved route IS the body parser (P1.4): a body it
                // does not take is a diagnostic, never a silent fallback to
                // the typed block parser.
                let offset = self.cursor.tokens.get(self.cursor.pos).map(|token| token.offset).unwrap_or(0);
                // The shared module parse recovered from a statement-level
                // error in THIS body: its diagnostic is the answer, so it is
                // reported instead of a route denial.
                if let Some(diagnostic) = self.resolved_expressions().shared_body_errors.get(&offset).cloned() {
                    return Err(diagnostic);
                }
                return Err(self.error_at(offset, "this function's body is not on the resolved route yet; the legacy body parser has been removed"));
            }
        };
        let params_scope = self.bindings.scopes.pop().unwrap();
        self.sig.impl_fn_id = prev_impl_fn;
        let mut body = body?;
        let param_owned: Vec<(usize, Type)> = params_scope.iter().rev().filter(|(_, ty)| is_owned_type(*ty, self.tables.structs, self.tables.enums)).copied().collect();
        if !is_main && !returns(&body) {
            if returns_type == Type::Unit {
                body.push(Statement::Return(Expr::Unit, param_owned));
            } else {
                if !param_owned.is_empty() { body.push(Statement::Frees(param_owned)); }
                return Err(self.fail("function may exit without returning a value"));
            }
        } else if !param_owned.is_empty() {
            body.push(Statement::Frees(param_owned));
        }
        let function = Function { id, params, body, is_main, returns: returns_type, slot_names: self.bindings.slot_names.clone(), binding_ranges: self.bindings.binding_ranges.clone(), source_file: self.cursor.file.clone() };
        self.adjudicate_deferred_conflicts(&function)?;
        Ok(function)
    }
    pub(in crate::frontend) fn cached_function_specialization(&self, name: &str, ranges: &[std::ops::Range<usize>]) -> Option<(&GenericFn, &Instance)> {
        let &gid = self.tables.generics.fn_names.get(name)?;
        let def = self.tables.generics.fn_defs.get(gid)?;
        if ranges.len() != def.params.len() || ranges.len() > 8 {
            return None;
        }
        let arguments = self.shared_specialization_types(ranges)?;
        let instance = self.tables.generics.fn_done.get(&super::types::specialization_key(gid, &arguments, self.tables.ctx))?;
        Some((def, instance))
    }

    // Parse a generic function's own tokens once per argument list. The
    // sub-parser shares this program's maps and id space, so a nested
    // instantiation behaves exactly like one written at the top level.
    pub(in crate::frontend) fn instantiate_fn(&mut self, gid: usize, args: Vec<Type>, offset: usize) -> Result<Instance, ae_span::Diagnostic> {
        let def = self.tables.generics.fn_defs[gid].clone();
        if args.len() != def.params.len() {
            return Err(self.error_at(offset, &format!("'{}' takes {} type argument(s), found {}", def.name, def.params.len(), args.len())));
        }
        self.require_public("function", &def.name, &def.file, def.public)?;
        for (index, bounds) in def.bounds.iter().enumerate() {
            for &bound in bounds {
                if !bound.allows_with_generics(args[index], self.tables.structs, self.tables.enums, self.tables.generics) {
                    return Err(self.error_at(offset, &format!(
                        "type argument '{}' for '{}' does not satisfy '{}'; that constraint allows {}",
                        args[index].name(self.tables.ctx), def.name, bound.name(), bound.allowed_types())).with_code("E0502"));
                }
            }
        }
        for (index, traits) in def.trait_bounds.iter().enumerate() {
            for &tid in traits {
                let trait_name = self.tables.generics.traits[tid].name.clone();
                if !self.tables.generics.impls.contains(&(tid, args[index].name(self.tables.ctx))) {
                    return Err(self.error_at(offset, &format!(
                        "no impl of trait '{}' for '{}'; required by '{}'",
                        trait_name, args[index].name(self.tables.ctx), def.name)));
                }
            }
        }
        let key = super::types::specialization_key(gid, &args, self.tables.ctx);
        if let Some(instance) = self.tables.generics.fn_done.get(&key) { return Ok(instance.clone()); }
        if self.tables.generics.fn_in_progress.contains(&key) {
            let trace = self.instantiation_trace(&self.instantiation_display(&def.name, &args));
            return Err(self.error_at(offset, &format!("'{}' is already being instantiated with these type arguments; the expansion would never finish (instantiated: {})", def.name, trace)));
        }
        self.tables.generics.fn_in_progress.insert(key.clone());
        self.tables.generics.instantiation_trace.push(("function", key.clone(), self.instantiation_display(&def.name, &args)));
        let id = self.tables.generics.next_fn_id;
        self.tables.generics.next_fn_id += 1;
        let mut subst = HashMap::new();
        let mut trait_bounds = HashMap::new();
        let mut fn_once_type_params = std::collections::HashSet::new();
        for (index, param) in def.params.iter().enumerate() {
            subst.insert(param.clone(), args[index]);
            trait_bounds.insert(param.clone(), def.trait_bounds[index].clone());
            if def.bounds[index].iter().any(|b| matches!(b, Bound::Callable(CallableKind::FnOnce, _)))
                && !def.bounds[index].iter().any(|b| matches!(b, Bound::Callable(CallableKind::Fn | CallableKind::FnMut, _)))
            {
                fn_once_type_params.insert(param.clone());
            }
        }
        let previous_edition = self.tables.ctx.current_edition();
        self.tables.ctx.set_current_edition(self.tables.ctx.edition_for(Path::new(&def.file)));
        let mut sub = Parser {
            cursor: TokenCursor {
                file: def.file.clone(),
                source: &def.source,
                tokens: Rc::clone(&def.tokens),
                shared_source: Rc::clone(&def.source),
                pos: def.start,
            },
            bindings: BindingScope {
                resolved_expressions: self.expression_index_for(&def.file, &def.tokens),
                ..BindingScope::default()
            },
            guards: ControlFlowGuards::default(),
            tables: LoweringTables {
                functions: &mut *self.tables.functions,
                structs: &mut *self.tables.structs,
                struct_names: &mut *self.tables.struct_names,
                enums: &mut *self.tables.enums,
                enum_names: &mut *self.tables.enum_names,
                generics: &mut *self.tables.generics,
                ctx: &mut *self.tables.ctx,
                id_order: Vec::new(),
                pending: Vec::new(),
            },
            sig: FnSignatureContext {
                fn_name: def.name.clone(),
                subst,
                trait_bounds,
                fn_once_type_params,
                ..FnSignatureContext::default()
            },
            legacy_borrow: LegacyBorrowState::default(),
        };
        let parsed = sub.function_rest_with_parameters(false, id, def.bindings.as_deref());
        let mut nested = std::mem::take(&mut sub.tables.pending);
        drop(sub);
        self.tables.ctx.set_current_edition(previous_edition);
        self.tables.generics.fn_in_progress.remove(&key);
        self.tables.generics.instantiation_trace.pop();
        let function = parsed?;
        let instance: Instance = (id, function.params.iter().map(|&(_, ty)| ty).collect(), function.returns);
        self.tables.pending.push(function);
        self.tables.pending.append(&mut nested);
        self.tables.generics.fn_done.insert(key.clone(), instance.clone());
        Ok(instance)
    }
    // One instantiation of a generic impl method (ADR-0187). The receiver's
    // type is built from the kind the declaration recorded and the struct
    // instantiation the call arrived on; the body is parsed once per
    // (method, argument list) pair with the impl's parameters substituted.
    pub(in crate::frontend) fn instantiate_impl_method(&mut self, impl_name: &str, method: &str, sid: usize, gid: usize, args: &[Type], offset: usize) -> Result<Instance, ae_span::Diagnostic> {
        let Some(def) = self.tables.generics.generic_impls.get(impl_name).cloned() else {
            return Err(self.error_at(offset, &format!("'{impl_name}' has no generic impl block")));
        };
        let is_enum_target = self.tables.generics.names.contains_key(impl_name);
        if args.len() != def.params.len() {
            return Err(self.error_at(offset, &format!("'{impl_name}' takes {} type argument(s), found {}", def.params.len(), args.len())));
        }
        let Some(mdef) = def.methods.iter().find(|m| m.name == method).cloned() else {
            let mut names: Vec<String> = def.methods.iter().map(|m| m.name.clone()).collect();
            names.sort();
            return Err(self.error_at(offset, &format!("the impl for '{impl_name}' has no method '{method}'; it has {}", names.join(", "))).with_code("E0301"));
        };
        let key = format!("{gid}#{method}#{}", args.iter().map(|t| t.name(self.tables.ctx)).collect::<Vec<_>>().join(","));
        if let Some(instance) = self.tables.generics.generic_impl_done.get(&key) { return Ok(instance.clone()); }
        if self.tables.generics.impl_in_progress.contains(&key) {
            let display = format!("{}::{}", self.instantiation_display(impl_name, args), method);
            let trace = self.instantiation_trace(&display);
            return Err(self.error_at(offset, &format!("'{impl_name}#{method}' is already being instantiated with these type arguments; the expansion would never finish (instantiated: {trace})")));
        }
        self.tables.generics.impl_in_progress.insert(key.clone());
        self.tables.generics.instantiation_trace.push(("method", key.clone(), format!("{}::{}", self.instantiation_display(impl_name, args), method)));
        let id = self.tables.generics.next_fn_id;
        self.tables.generics.next_fn_id += 1;
        // Enum receivers are by value only (ADR-0196): the Shared/Mutable
        // arms cannot arise for an enum target, and the guard makes that
        // explicit rather than silently building a struct-shaped receiver.
        let receiver_ty = mdef.receiver.map(|kind| match (kind, is_enum_target) {
            (ReceiverKind::ByValue, false) => Type::Struct(sid),
            (ReceiverKind::Shared, false) => Type::StructRef(sid),
            (ReceiverKind::Mutable, false) => Type::StructMut(sid),
            (ReceiverKind::ByValue, true) => Type::Enum(self.tables.enums[sid].name, sid),
            (ReceiverKind::Shared, true) | (ReceiverKind::Mutable, true) => unreachable!("enum receivers are by value only"),
        });
        // `Self` inside the body is the instantiation's type: an enum's
        // display name is interned, so the borrow of self.tables.enums ends before
        // the sub-parser takes the shared maps mutably.
        let impl_self_ty = if is_enum_target {
            let display = self.tables.enums[sid].name;
            Type::Enum(display, sid)
        } else {
            Type::Struct(sid)
        };
        let mut subst = HashMap::new();
        for (index, param) in def.params.iter().enumerate() {
            subst.insert(param.clone(), args[index]);
        }
        let previous_edition = self.tables.ctx.current_edition();
        self.tables.ctx.set_current_edition(self.tables.ctx.edition_for(Path::new(&def.file)));
        let mut sub = Parser {
            cursor: TokenCursor {
                file: def.file.clone(),
                source: &mdef.source,
                tokens: Rc::clone(&mdef.tokens),
                shared_source: Rc::clone(&mdef.source),
                pos: mdef.body_start,
            },
            bindings: BindingScope {
                resolved_expressions: self.expression_index_for(&def.file, &mdef.tokens),
                ..BindingScope::default()
            },
            guards: ControlFlowGuards::default(),
            tables: LoweringTables {
                functions: &mut *self.tables.functions,
                structs: &mut *self.tables.structs,
                struct_names: &mut *self.tables.struct_names,
                enums: &mut *self.tables.enums,
                enum_names: &mut *self.tables.enum_names,
                generics: &mut *self.tables.generics,
                ctx: &mut *self.tables.ctx,
                id_order: Vec::new(),
                pending: Vec::new(),
            },
            sig: FnSignatureContext {
                fn_name: format!("{impl_name}::{method}"),
                subst,
                receiver: receiver_ty,
                impl_self: Some(impl_self_ty),
                inherent_impl: true,
                ..FnSignatureContext::default()
            },
            legacy_borrow: LegacyBorrowState::default(),
        };
        let parsed = sub.function_rest(false, id);
        let mut nested = std::mem::take(&mut sub.tables.pending);
        drop(sub);
        self.tables.ctx.set_current_edition(previous_edition);
        self.tables.generics.impl_in_progress.remove(&key);
        self.tables.generics.instantiation_trace.pop();
        let function = parsed?;
        let instance: Instance = (id, function.params.iter().map(|&(_, ty)| ty).collect(), function.returns);
        self.tables.pending.push(function);
        self.tables.pending.append(&mut nested);
        self.tables.generics.generic_impl_done.insert(key.clone(), instance.clone());
        Ok(instance)
    }
    // The argument list of a call, starting at '(' (ADR-31 shares it between
    // ordinary calls and generic instantiations).
    pub(in crate::frontend) fn function_value_argument(
        &mut self,
        callee: &str,
        position: usize,
        sig: usize,
        argument: Option<&ae_syntax::expression::Expression>,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Argument, ae_span::Diagnostic> {
        let expected = Type::Fn(sig);
        let (params, returns) = self.tables.ctx.fn_sig(sig);
        if let Kind::Ident(name) = self.current() {
            let ends_argument = self.cursor.tokens.get(self.cursor.pos + 1)
                .is_some_and(|token| matches!(token.kind, Kind::Comma | Kind::RParen));
            if ends_argument && !self.bindings.names.contains_key(name)
                && let Some(function) = self.tables.functions.get(name) {
                    if !function.public && function.file != self.cursor.file {
                        return Err(self.fail(&format!("function '{name}' is private to {}", function.file)));
                    }
                    if function.extern_c || self.tables.ctx.is_unsafe_fn(function.id) {
                        return Err(self.fail(&format!("function '{name}' cannot be passed as a safe function value")).with_code("E0501"));
                    }
                    if function.params != params || function.ret != returns {
                        return Err(self.fail(&format!("argument {position} to '{callee}' requires a function of type {}, but '{name}' has a different signature", expected.name(self.tables.ctx))).with_code("E0501"));
                    }
                    let id = function.id;
                    self.cursor.pos += 1;
                    return Ok(Argument::FnPtr(id, sig));
                }
        }

        let Some(argument) = argument else {
            return Err(self.fail("a function value argument needs the shared call node"));
        };
        let expression = match &argument.kind {
            ae_syntax::expression::ExpressionKind::Group(inner) => inner.as_ref(),
            _ => argument,
        };
        let (value, ty) = if matches!(expression.kind, ae_syntax::expression::ExpressionKind::Closure { .. }) {
            self.seek_scalar_offset(expression.range.start);
            let lowered = self.closure_literal()?;
            self.seek_scalar_offset(argument.range.end);
            lowered
        } else {
            self.seek_scalar_offset(argument.range.start);
            let lowered = self.lower_scalar_body_expression(argument, slots)?;
            self.seek_scalar_offset(argument.range.end);
            lowered
        };
        if ty == expected {
            return Ok(Argument::Value(value));
        }
        let cid = match (value, ty) {
            (Expr::ClosureLit(cid), _) | (Expr::Variable(..), Type::Closure(cid)) => cid,
            _ => return Err(self.fail(&format!("argument {position} to '{callee}' requires a function value or non-capturing closure of type {}, found {}", expected.name(self.tables.ctx), ty.name(self.tables.ctx))).with_code("E0501")),
        };
        let def = &self.tables.generics.closures[cid];
        if !def.value_captures.is_empty() || !def.borrow_captures.is_empty() {
            return Err(self.fail("a closure with captures cannot be passed as a function value; make it parameter-only or bind its inputs as arguments").with_code("E0501"));
        }
        if def.params != params || def.ret != returns {
            let got = format!("fn({}) -> {}", def.params.iter().map(|t| t.name(self.tables.ctx)).collect::<Vec<_>>().join(", "), def.ret.name(self.tables.ctx));
            return Err(self.fail(&format!("argument {position} to '{callee}' must be a closure of type {}, found {}", expected.name(self.tables.ctx), got)).with_code("E0501"));
        }
        Ok(Argument::FnPtr(def.fn_id, sig))
    }
}
