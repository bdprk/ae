use crate::frontend::*;
use crate::frontend::context::{DynVtable, DynVtableMethod};

impl Parser<'_> {
    // ---- traits and impls (ADR-47) ------------------------------------------
    // A trait method is only callable inside a generic body whose constrained
    // parameter it dispatches on: resolution maps (trait, method, substituted
    // parameter type) to the impl's mangled signature, and the call emits the
    // impl function's id like any other call — static dispatch with no new
    // runtime mechanism.

    // Parses a trait's payload type: the trait's own `T`, or a concrete type.
    pub(in crate::frontend) fn trait_payload(&mut self, what: &str) -> Result<Payload, ae_span::Diagnostic> {
        if matches!(self.current(), Kind::Amp) {
            return Err(self.fail(&format!("{what} cannot borrow T in this version; take T by value or use a concrete type")));
        }
        if let Kind::Ident(text) = self.current()
            && text == "T" {
                self.cursor.pos += 1;
                return Ok(Payload::Param(0));
            }
        Ok(Payload::Concrete(self.parameter_type()?))
    }

    pub(in crate::frontend) fn parse_trait_def(&mut self) -> Result<(), ae_span::Diagnostic> {
        // The token scan landed on the `trait` keyword; a `pub` sits directly
        // before it (`pub` is an identifier-shaped keyword consumed by the
        // declaration passes only).
        let public = self.cursor.pos > 0 && matches!(&self.cursor.tokens[self.cursor.pos - 1].kind, Kind::Ident(name) if name == "pub");
        self.cursor.pos += 1; // trait
        let name = self.identifier()?;
        if name == "Drop" {
            return Err(self.fail("'Drop' is a built-in trait and cannot be redeclared").with_code("E0302"));
        }
        if self.tables.generics.trait_names.contains_key(&name) {
            return Err(self.fail(&format!("duplicate trait '{name}'")));
        }
        if self.tables.generics.traits.len() >= 64 { return Err(self.fail("trait limit exceeded (64 per program)")); }
        self.take(Kind::LBrace)?;
        let mut methods: Vec<TraitMethod> = Vec::new();
        while *self.current() != Kind::RBrace {
            if *self.current() == Kind::Eof { return Err(self.fail("expected '}' before end of file")); }
            self.take(Kind::Fn)?;
            let method = self.identifier()?;
            if method == "main" { return Err(self.fail("a trait method cannot be named main")); }
            if methods.iter().any(|m: &TraitMethod| m.name == method) {
                return Err(self.fail(&format!("duplicate method '{method}' in trait '{name}'")));
            }
            self.take(Kind::LParen)?;
            let mut params = Vec::new();
            // The receiver may be borrowed (`&self`, `&mut self`): the payload
            // stays `Param(0)` and the borrow lives on the method's receiver
            // kind, so the impl decides the concrete receiver type and a
            // generic body can mutate the value it was handed (ADR-0251).
            let mut receiver = ReceiverKind::ByValue;
            if *self.current() != Kind::RParen {
                loop {
                    if params.len() >= 8 { return Err(self.fail("trait method parameter limit exceeded (8)")); }
                    if params.is_empty() && *self.current() == Kind::Amp {
                        self.cursor.pos += 1;
                        if *self.current() == Kind::Mut { self.cursor.pos += 1; receiver = ReceiverKind::Mutable; } else { receiver = ReceiverKind::Shared; }
                        if !matches!(self.current(), Kind::Ident(text) if text.as_str() == "self") {
                            return Err(self.fail("a trait method receiver is written 'self', '&self' or '&mut self'; any other parameter is written 'name: Type'"));
                        }
                        self.cursor.pos += 1;
                        params.push(Payload::Param(0));
                    } else if params.is_empty() && matches!(self.current(), Kind::Ident(text) if text.as_str() == "self") {
                        self.cursor.pos += 1;
                        params.push(Payload::Param(0));
                    } else {
                        let _param = self.identifier()?;
                        self.take(Kind::Colon)?;
                        params.push(self.trait_payload("trait method parameter")?);
                    }
                    if *self.current() != Kind::Comma { break; }
                    self.cursor.pos += 1;
                }
            }
            self.take(Kind::RParen)?;
            if params.is_empty() || !matches!(params[0], Payload::Param(0)) {
                return Err(self.fail("the first parameter of a trait method must be the trait's type T"));
            }
            self.take(Kind::Arrow)?;
            let returns = self.trait_payload("trait method return")?;
            self.take(Kind::Semi)?;
            methods.push(TraitMethod { name: method, params, returns, receiver });
        }
        self.take(Kind::RBrace)?;
        let tid = self.tables.generics.traits.len();
        self.tables.generics.trait_names.insert(name.clone(), tid);
        self.tables.ctx.register_trait_name(tid, name.clone());
        self.tables.generics.traits.push(TraitDef { name, methods, file: self.cursor.file.clone(), public });
        Ok(())
    }

    pub(in crate::frontend) fn skip_trait_def(&mut self) -> Result<(), ae_span::Diagnostic> {
        while *self.current() != Kind::LBrace {
            if *self.current() == Kind::Eof { return Err(self.fail("expected '{' in trait declaration")); }
            self.cursor.pos += 1;
        }
        self.skip_balanced_braces()
    }
    // Resolves a call that is not a plain function: a trait method of one of
    // the enclosing generic's constrained parameters. The dispatch type is
    // the parameter's substituted type, fixed when the generic was
    // instantiated, so the impl lookup cannot be ambiguous at runtime.
    // A trait impl's method signature, looked up by the trait's declared
    // name. `for` uses this to find `Iterator::next` without mistaking a
    // same-named method of another trait for the iterator protocol.
    pub(in crate::frontend) fn trait_impl_method(&self, trait_name: &str, ty: Type, method: &str) -> Option<Signature> {
        let type_name = match ty {
            Type::StructMut(sid) | Type::StructRef(sid) => Type::Struct(sid).name(self.tables.ctx),
            _ => ty.name(self.tables.ctx),
        };
        let &tid = self.tables.generics.trait_names.get(trait_name)?;
        let def = self.tables.generics.traits.get(tid)?;
        if !def.methods.iter().any(|m| m.name == method) { return None; }
        if !self.tables.generics.impls.contains(&(tid, type_name.clone())) { return None; }
        self.tables.functions.get(&format!("{trait_name}#{method}#{type_name}")).cloned()
    }

    // A trait impl's methods are not in the type's inherent namespace, but a
    // concrete value can still call one: the mangled `Trait#method#Type`
    // signature is registered exactly like an inherent method's (ADR-0251).
    pub(in crate::frontend) fn concrete_trait_method(&self, ty: Type, method: &str) -> Option<Signature> {
        // The registered key and the coherence entry both spell the type the
        // same way the generic dispatch does (`ty.name`), so a struct whose
        // display name is interned later still matches (ADR-0251).
        let type_name = ty.name(self.tables.ctx);
        for (tid, def) in self.tables.generics.traits.iter().enumerate() {
            if !def.methods.iter().any(|m| m.name == method) { continue; }
            if !self.tables.generics.impls.contains(&(tid, type_name.clone())) { continue; }
            if let Some(signature) = self.tables.functions.get(&format!("{}#{}#{}", def.name, method, type_name)) {
                return Some(signature.clone());
            }
        }
        None
    }

    pub(in crate::frontend) fn resolve_trait_call(&mut self, method: &str, offset: usize) -> Result<Signature, ae_span::Diagnostic> {
        if let Some(signature) = self.try_resolve_trait_call(method, offset)? {
            return Ok(signature);
        }
        // M8.1.03: names that moved from compiler builtins to std modules
        // get a replacement and a removal policy in the diagnostic.
        if let Some((_, module)) = crate::moved_builtin(method) {
            return Err(self.error_at(offset, &format!(
                "unknown function '{method}'; it moved from a compiler builtin to {module} — add `use \"{module}\";` (removal policy: the builtin is gone for good; the module form is the permanent spelling, ADR-0224 R2.4)"
            )).with_code("E0207"));
        }
        Err(self.error_at(offset, &format!("unknown function '{method}'")).with_code("E0207"))
    }

    pub(in crate::frontend) fn register_dyn_vtable_for(
        &mut self,
        tid: usize,
        concrete: Type,
        offset: usize,
    ) -> Result<usize, ae_span::Diagnostic> {
        let Type::Struct(sid) = concrete else {
            return Err(self.error_at(
                offset,
                &format!("'{}' cannot be coerced to a trait object; only struct types can back 'dyn'", concrete.name(self.tables.ctx)),
            ).with_code("E0301"));
        };
        let trait_def = self.tables.generics.traits.get(tid).cloned()
            .ok_or_else(|| self.error_at(offset, "unknown trait in trait-object coercion"))?;
        let concrete_name = concrete.name(self.tables.ctx);
        let mut methods = Vec::with_capacity(trait_def.methods.len());
        for method in &trait_def.methods {
            if method.receiver == ReceiverKind::ByValue {
                return Err(self.error_at(
                    offset,
                    &format!(
                        "trait '{}' is not object-safe: method '{}' takes 'self' by value; use '&self' or '&mut self'",
                        trait_def.name, method.name,
                    ),
                ).with_code("E0301"));
            }
            let key = format!("{}#{}#{}", trait_def.name, method.name, concrete_name);
            let signature = self.tables.functions.get(&key).cloned().ok_or_else(|| {
                self.error_at(
                    offset,
                    &format!("no impl of trait '{}' for '{}'", trait_def.name, concrete_name),
                ).with_code("E0301")
            })?;
            let expected_receiver = match method.receiver {
                ReceiverKind::Shared => Type::StructRef(sid),
                ReceiverKind::Mutable => Type::StructMut(sid),
                ReceiverKind::ByValue => unreachable!("by-value receivers were rejected above"),
            };
            if signature.params.first() != Some(&expected_receiver) {
                return Err(self.error_at(
                    offset,
                    &format!(
                        "impl method '{}.{}' does not have the borrowed receiver required by its trait object",
                        trait_def.name, method.name,
                    ),
                ).with_code("E0301"));
            }
            let mut params = Vec::with_capacity(method.params.len().saturating_sub(1));
            for payload in method.params.iter().skip(1) {
                let Payload::Concrete(param) = payload else {
                    return Err(self.error_at(
                        offset,
                        &format!(
                            "trait '{}' is not object-safe: method '{}' mentions T outside its receiver",
                            trait_def.name, method.name,
                        ),
                    ).with_code("E0301"));
                };
                if matches!(param, Type::DynTrait(_) | Type::StrView | Type::VectorRef(_) | Type::StructRef(_) | Type::StructMut(_) | Type::MapRef(_) | Type::ArrayOf(..) | Type::Slice(_) | Type::SliceMut(_)) {
                    return Err(self.error_at(
                        offset,
                        &format!(
                            "trait '{}' is not object-safe: method '{}' uses a borrowed parameter type",
                            trait_def.name, method.name,
                        ),
                    ).with_code("E0301"));
                }
                params.push(*param);
            }
            let Payload::Concrete(ret) = method.returns else {
                return Err(self.error_at(
                    offset,
                    &format!(
                        "trait '{}' is not object-safe: method '{}' returns T",
                        trait_def.name, method.name,
                    ),
                ).with_code("E0301"));
            };
            methods.push(DynVtableMethod {
                function_id: signature.id,
                params,
                ret,
                receiver: method.receiver,
            });
        }
        Ok(self.tables.ctx.register_dyn_vtable(DynVtable {
            trait_id: tid,
            concrete,
            methods,
        }))
    }

    // The same dispatch, but a miss is not an error: a method call first asks
    // whether one of the enclosing generic's constrained parameters declares
    // the name, and only then looks for an inherent method (ADR-0251).
    pub(in crate::frontend) fn try_resolve_trait_call(&mut self, method: &str, offset: usize) -> Result<Option<Signature>, ae_span::Diagnostic> {
        let mut found: Vec<(String, usize, usize)> = Vec::new();
        for (param, tids) in &self.sig.trait_bounds {
            for &tid in tids {
                if let Some(mid) = self.tables.generics.traits[tid].methods.iter().position(|m| m.name == method) {
                    found.push((param.clone(), tid, mid));
                }
            }
        }
        if found.is_empty() {
            return Ok(None);
        }
        if found.len() > 1 {
            return Err(self.error_at(offset, &format!("method '{method}' is ambiguous; several constrained parameters of this generic declare it")));
        }
        let (param, tid, mid) = found.remove(0);
        let ty = self.sig.subst.get(&param).cloned()
            .ok_or_else(|| self.error_at(offset, &format!("'{method}' dispatches on '{param}', which has no type argument here")))?;
        let key = format!("{}#{}#{}", self.tables.generics.traits[tid].name, self.tables.generics.traits[tid].methods[mid].name, ty.name(self.tables.ctx));
        self.tables.functions.get(&key).cloned().map(Some).ok_or_else(|| {
            self.error_at(offset, &format!("no impl of trait '{}' for '{}'", self.tables.generics.traits[tid].name, self.type_spelling(ty)))
        })
    }
}
