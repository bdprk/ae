use crate::frontend::*;
use ae_syntax::declaration::DeclarationKind;

impl Parser<'_> {
    // Pass one for `impl Trait for Type { fn ... }`: register each method's
    // mangled signature and assign its id, so pass two (program) can parse
    // the bodies in file order against `id_order`.
    // Inherent `impl Type { fn m(self) ... }` (M1.2, v1). A method is an
    // ordinary function whose parameter 0 is the receiver, so nothing new is
    // needed downstream: the backend already emits calls and moves. What is new
    // is the (type, method) name space that `value.m(...)` resolves through, and
    // the receiver spelling that lets a body read `self.field`.
    fn collect_inherent_impl(&mut self, type_name: String, next_id: &mut usize) -> Result<(), ae_span::Diagnostic> {
        if self.tables.generics.struct_names.contains_key(&type_name) {
            return Err(self.fail(&format!("'{type_name}' is a generic struct; inherent impls on generic types are not supported yet — write a plain function")));
        }
        if self.tables.generics.names.contains_key(&type_name) {
            return Err(self.fail(&format!("'{type_name}' is a generic enum; inherent impls on generic types are not supported yet — write a plain function")));
        }
        // The impl target is a struct or an enum declared in this file. Both
        // resolve methods the same way — the (type, method) name space — and
        // `Self` inside the block stands for exactly this type (ADR-0186).
        let target = if let Some(&sid) = self.tables.struct_names.get(&type_name) {
            ImplTarget::Struct(sid)
        } else if let Some(&eid) = self.tables.enum_names.get(&type_name) {
            ImplTarget::Enum(eid)
        } else {
            return Err(self.fail(&format!("impl names unknown type '{type_name}'; declare it with 'struct {type_name} {{ ... }}' or 'enum {type_name} {{ ... }}'")));
        };
        // Coherence, same shape as traits: the impl lives with the type, so two
        // files can never give one type two different methods of the same name.
        let owner = match target {
            ImplTarget::Struct(sid) => self.tables.structs[sid].file.clone(),
            ImplTarget::Enum(eid) => self.tables.enums[eid].file.clone(),
        };
        if owner != self.cursor.file {
            return Err(self.fail(&format!("an inherent impl for '{type_name}' must be in the file that declares it ({owner})")));
        }
        self.sig.impl_self = Some(match target {
            ImplTarget::Struct(sid) => Type::Struct(sid),
            ImplTarget::Enum(eid) => Type::Enum(self.tables.enums[eid].name, eid),
        });
        self.sig.inherent_impl = true;
        self.take(Kind::LBrace)?;
        while *self.current() != Kind::RBrace {
            if *self.current() == Kind::Eof { return Err(self.fail("expected '}' before end of file")); }
            // `pub` is accepted and means nothing here: a method is exactly as
            // visible as the type it belongs to, so the marker would promise
            // something the type itself does not grant.
            let is_pub = self.take_pub();
            self.take(Kind::Fn)?;
            let method = self.identifier()?;
            if method == "drop" {
                if is_pub {
                    return Err(self.fail("destructor 'drop' cannot be marked 'pub'; only compiler-generated drop glue may invoke it").with_code("E0302"));
                }
                if !matches!(target, ImplTarget::Struct(_)) {
                    return Err(self.fail("destructor 'drop' is only supported on structs in this version").with_code("E0302"));
                }
            }
            if method == "main" { return Err(self.fail("a method cannot be named main")); }
            if RESERVED.contains(&method.as_str()) {
                return Err(self.fail(&format!("'{method}' is a built-in name and cannot be a method")));
            }
            if let ImplTarget::Struct(sid) = target
                && self.tables.structs[sid].fields.iter().any(|(name, _)| *name == method) {
                    return Err(self.fail(&format!("method '{method}' collides with the field of the same name on '{type_name}'; 'value.{method}' has to mean one thing, so rename one")).with_code("E0301"));
                }
            let key = format!("{type_name}#{method}");
            if self.tables.generics.inherent.contains_key(&key) {
                return Err(self.fail(&format!("duplicate method '{method}' for '{type_name}'")));
            }
            if self.tables.generics.inherent.len() >= 256 { return Err(self.fail("method limit exceeded (256 per program)")); }
            self.take(Kind::LParen)?;
            let mut types: Vec<Type> = Vec::new();
            let mut receiver: Option<Type> = None;
            if *self.current() != Kind::RParen {
                loop {
                    if types.len() >= 8 { return Err(self.fail("method parameter limit exceeded (8)")); }
                    // A leading `self` is the receiver; everything else is an
                    // ordinary `name: Type` parameter. An impl block may hold
                    // both, and `self` only counts in first position.
                    // `&self` borrows the receiver read-only (ADR-0184): the
                    // body reads fields through a pointer and the caller keeps
                    // ownership, so calling the method no longer moves.
                    let mut borrowed = false;
                    let mut mutable_borrow = false;
                    if types.is_empty() && *self.current() == Kind::Amp {
                        self.cursor.pos += 1;
                        if *self.current() == Kind::Mut {
                            self.cursor.pos += 1;
                            mutable_borrow = true;
                        }
                        if !matches!(self.current(), Kind::Ident(text) if text.as_str() == "self") {
                            return Err(self.fail("write '&self' or '&mut self' to borrow the receiver; any other borrowed parameter is written 'name: &Type' or 'name: &mut Type'"));
                        }
                        self.cursor.pos += 1;
                        if *self.current() == Kind::Colon {
                            return Err(self.fail("write the receiver as '&self' or '&mut self'; it already has the borrowed receiver type"));
                        }
                        borrowed = true;
                    }
                    let is_receiver = types.is_empty() && (borrowed || matches!(self.current(), Kind::Ident(text) if text.as_str() == "self"));
                    if is_receiver {
                        if !borrowed {
                            self.cursor.pos += 1;
                            if *self.current() == Kind::Colon {
                                return Err(self.fail(&format!("write the receiver as 'self'; it already has type '{}'", type_name)));
                            }
                            receiver = Some(self.sig.impl_self.expect("an impl block always has a target"));
                        } else if matches!(target, ImplTarget::Enum(_)) {
                            return Err(self.fail(&format!("enum methods take their receiver by value in this version; write 'self', not '{}'", if mutable_borrow { "&mut self" } else { "&self" })).with_code("E0301"));
                        } else if mutable_borrow {
                            receiver = Some(Type::StructMut(sid_of(&target)));
                        } else {
                            receiver = Some(Type::StructRef(sid_of(&target)));
                        }
                        types.push(receiver.unwrap());
                    } else {
                        let _param = self.identifier()?;
                        self.take(Kind::Colon)?;
                        types.push(self.parameter_type()?);
                    }
                    if *self.current() != Kind::Comma { break; }
                    self.cursor.pos += 1;
                }
            }
            self.take(Kind::RParen)?;
            let ret = if *self.current() == Kind::Arrow {
                self.cursor.pos += 1;
                self.return_annotation()?
            } else if method == "drop" {
                Type::Unit
            } else {
                Type::Int(IntTy::I64)
            };
            // A borrow may not be returned: the receiver's borrow ends with the
            // call, so anything it points at would be owned by the caller's
            // stack frame and dangle.
            if matches!(ret, Type::StructRef(_) | Type::StructMut(_)) {
                return Err(self.fail("a method cannot return a borrow; return a value that outlives the borrow instead, or take the borrow again at the call site"));
            }
            if method == "drop"
                && (!matches!(receiver, Some(Type::StructMut(_))) || types.len() != 1 || (ret != Type::Unit && ret != Type::Int(IntTy::I64))) {
                    return Err(self.fail("destructor 'drop' must have signature 'fn drop(&mut self)'").with_code("E0302"));
                }
            self.tables.generics.next_fn_id = self.tables.generics.next_fn_id.max(*next_id);
            let id = self.tables.generics.next_fn_id;
            self.tables.generics.next_fn_id += 1;
            *next_id = self.tables.generics.next_fn_id;
            if method == "drop" {
                let sid = sid_of(&target);
                if self.tables.structs[sid].is_copy {
                    return Err(self.fail(&format!("cannot implement 'drop' for Copy struct '{}'", self.tables.structs[sid].name)).with_code("E0302"));
                }
                if self.tables.structs[sid].drop_fn.is_some() {
                    return Err(self.fail(&format!("duplicate destructor 'drop' for '{}'", self.tables.structs[sid].name)).with_code("E0302"));
                }
                self.tables.structs[sid].drop_fn = Some(id);
                self.tables.structs[sid].drop_returns_unit = ret == Type::Unit;
            }
            self.tables.id_order.push(id);
            self.tables.generics.inherent.insert(key, MethodDef {
                signature: Signature { id, params: types, ret, file: self.cursor.file.clone(), public: true, extern_c: false },
                receiver,
            });
            self.skip_balanced_braces()?;
        }
        self.take(Kind::RBrace)?;
        self.sig.impl_self = None;
        self.sig.inherent_impl = false;
        Ok(())
    }

    // Signature pass for `impl Pair[K, V] { fn m(self, ...) ... }` (ADR-0187).
    // Nothing here parses bodies or assigns ids: methods are templates, and
    // each (method, argument list) pair gets its function id and body parse
    // at the call site that first needs it, exactly like a generic function.
    fn collect_generic_impl(&mut self, type_name: String) -> Result<(), ae_span::Diagnostic> {
        // Both declaration kinds take the same template shape; the receiver's
        // concrete type comes from the instantiation (enum receivers are by
        // value, so the enum path only ever builds ByValue receivers).
        let is_struct = self.tables.generics.struct_names.contains_key(&type_name);
        // `struct_defs` holds the file for struct declarations; enum
        // declarations record theirs in `defs`, so the lookup follows the
        // kind instead of assuming one table.
        let (gid, def_file) = if is_struct {
            let gid = self.tables.generics.struct_names[&type_name];
            (gid, self.tables.generics.struct_defs[gid].file.clone())
        } else {
            let gid = self.tables.generics.names[&type_name];
            (gid, self.tables.generics.defs[gid].file.clone())
        };
        // Coherence: the impl lives with the declaration, one per type.
        if def_file != self.cursor.file {
            return Err(self.fail(&format!("a generic impl for '{type_name}' must be in the file that declares it ({def_file})")));
        }
        if self.tables.generics.generic_impls.contains_key(&type_name) {
            return Err(self.fail(&format!("duplicate generic impl for '{type_name}'")).with_code("E0301"));
        }
        let params = self.type_params()?;
        self.take(Kind::LBrace)?;
        let mut methods: Vec<GenericImplMethod> = Vec::new();
        while *self.current() != Kind::RBrace {
            if *self.current() == Kind::Eof { return Err(self.fail("expected '}' before end of file")); }
            let is_pub = self.take_pub();
            self.take(Kind::Fn)?;
            let method = self.identifier()?;
            if method == "drop" {
                if is_pub {
                    return Err(self.fail("destructor 'drop' cannot be marked 'pub'; only compiler-generated drop glue may invoke it").with_code("E0302"));
                }
                if !is_struct {
                    return Err(self.fail("destructor 'drop' is only supported on structs in this version").with_code("E0302"));
                }
            }
            if method == "main" { return Err(self.fail("a method cannot be named main")); }
            if RESERVED.contains(&method.as_str()) {
                return Err(self.fail(&format!("'{method}' is a built-in name and cannot be a method")));
            }
            if methods.iter().any(|m: &GenericImplMethod| m.name == method) {
                return Err(self.fail(&format!("duplicate method '{method}' in the impl for '{type_name}'")));
            }
            // Field collisions: `value.name` must mean one thing, and for an
            // instantiation the fields are exactly the declaration's fields.
            if is_struct && self.tables.generics.struct_defs[gid].fields.iter().any(|(name, _)| *name == method) {
                return Err(self.fail(&format!("method '{method}' collides with the field of the same name on '{type_name}'; 'value.{method}' has to mean one thing, so rename one")).with_code("E0301"));
            }
            // Only the receiver spelling is read here; the rest of the
            // signature and the body are stored as a token range and parsed
            // per instantiation, where the type parameters are known. The
            // stored range starts at the parameter list's '(' so the
            // instantiation re-parses the whole signature.
            let body_start = self.cursor.pos;
            let mut receiver: Option<ReceiverKind> = None;
            self.take(Kind::LParen)?;
            if *self.current() != Kind::RParen {
                let mut borrowed = false;
                let mut mutable_borrow = false;
                if *self.current() == Kind::Amp {
                    self.cursor.pos += 1;
                    if *self.current() == Kind::Mut { self.cursor.pos += 1; mutable_borrow = true; }
                    if !matches!(self.current(), Kind::Ident(text) if text.as_str() == "self") {
                        return Err(self.fail("write '&self' or '&mut self' to borrow the receiver; any other parameter is written 'name: Type'"));
                    }
                    self.cursor.pos += 1;
                    borrowed = true;
                }
                if borrowed || matches!(self.current(), Kind::Ident(text) if text.as_str() == "self") {
                    if !borrowed {
                        self.cursor.pos += 1;
                        if *self.current() == Kind::Colon {
                            return Err(self.fail(&format!("write the receiver as 'self'; it already has type '{}'", type_name)));
                        }
                        receiver = Some(ReceiverKind::ByValue);
                    } else if !is_struct {
                        return Err(self.fail(&format!("enum methods take their receiver by value in this version; write 'self', not '{}'", if mutable_borrow { "&mut self" } else { "&self" })).with_code("E0301"));
                    } else if mutable_borrow {
                        receiver = Some(ReceiverKind::Mutable);
                    } else {
                        receiver = Some(ReceiverKind::Shared);
                    }
                }
            }
            self.skip_function_body()?;
            methods.push(GenericImplMethod { name: method, receiver, body_start, tokens: Rc::clone(&self.cursor.tokens), source: Rc::clone(&self.cursor.shared_source) });
        }
        self.take(Kind::RBrace)?;
        self.tables.generics.generic_impls.insert(type_name, GenericImplDef { params, methods, file: self.cursor.file.clone() });
        Ok(())
    }

    fn collect_drop_impl(&mut self, next_id: &mut usize) -> Result<(), ae_span::Diagnostic> {
        self.take(Kind::For)?;
        if let Kind::Ident(text) = self.current()
            && text == "T"
        {
            return Err(self.fail("an impl names the concrete type, not the trait's parameter T"));
        }
        let ty = self.parameter_type()?;
        let Type::Struct(sid) = ty else {
            return Err(self.fail("destructor 'drop' is only supported on structs in this version").with_code("E0302"));
        };
        let type_name = self.tables.structs[sid].name.clone();
        if self.tables.structs[sid].file != self.cursor.file {
            return Err(self.fail(&format!(
                "impl of 'Drop' for '{}' must be in the file that declares the type ({}); this file may not add it",
                type_name, self.tables.structs[sid].file
            )));
        }
        if self.tables.structs[sid].is_copy {
            return Err(self.fail(&format!("cannot implement 'drop' for Copy struct '{type_name}'")).with_code("E0302"));
        }
        if self.tables.structs[sid].drop_fn.is_some() {
            return Err(self.fail(&format!("duplicate destructor 'drop' for '{type_name}'")).with_code("E0302"));
        }
        self.sig.impl_self = Some(ty);
        self.sig.inherent_impl = true;
        self.take(Kind::LBrace)?;
        while *self.current() != Kind::RBrace {
            if *self.current() == Kind::Eof {
                return Err(self.fail("expected '}' before end of file"));
            }
            let public = self.take_pub();
            self.take(Kind::Fn)?;
            let method = self.identifier()?;
            if method != "drop" {
                return Err(self.fail(&format!("trait 'Drop' has no method '{method}'")).with_code("E0301"));
            }
            if public {
                return Err(self.fail("destructor 'drop' cannot be marked 'pub'; only compiler-generated drop glue may invoke it").with_code("E0302"));
            }
            let key = format!("{type_name}#drop");
            if self.tables.structs[sid].drop_fn.is_some() || self.tables.generics.inherent.contains_key(&key) {
                return Err(self.fail(&format!("duplicate destructor 'drop' for '{type_name}'")).with_code("E0302"));
            }
            self.take(Kind::LParen)?;
            if *self.current() != Kind::Amp {
                return Err(self.fail("destructor 'drop' must have signature 'fn drop(&mut self)'").with_code("E0302"));
            }
            self.cursor.pos += 1;
            if *self.current() != Kind::Mut {
                return Err(self.fail("destructor 'drop' must have signature 'fn drop(&mut self)'").with_code("E0302"));
            }
            self.cursor.pos += 1;
            if !matches!(self.current(), Kind::Ident(text) if text.as_str() == "self") {
                return Err(self.fail("destructor 'drop' must have signature 'fn drop(&mut self)'").with_code("E0302"));
            }
            self.cursor.pos += 1;
            if *self.current() != Kind::RParen {
                return Err(self.fail("destructor 'drop' must have signature 'fn drop(&mut self)'").with_code("E0302"));
            }
            self.cursor.pos += 1;
            let ret = if *self.current() == Kind::Arrow {
                self.cursor.pos += 1;
                self.return_annotation()?
            } else {
                Type::Unit
            };
            if ret != Type::Unit && ret != Type::Int(IntTy::I64) {
                return Err(self.fail("destructor 'drop' must have signature 'fn drop(&mut self)'").with_code("E0302"));
            }
            self.tables.generics.next_fn_id = self.tables.generics.next_fn_id.max(*next_id);
            let id = self.tables.generics.next_fn_id;
            self.tables.generics.next_fn_id += 1;
            *next_id = self.tables.generics.next_fn_id;
            self.tables.structs[sid].drop_fn = Some(id);
            self.tables.structs[sid].drop_returns_unit = ret == Type::Unit;
            self.tables.id_order.push(id);
            self.tables.generics.inherent.insert(
                key,
                MethodDef {
                    signature: Signature {
                        id,
                        params: vec![Type::StructMut(sid)],
                        ret,
                        file: self.cursor.file.clone(),
                        public: false,
                        extern_c: false,
                    },
                    receiver: Some(Type::StructMut(sid)),
                },
            );
            self.skip_balanced_braces()?;
        }
        self.take(Kind::RBrace)?;
        self.sig.impl_self = None;
        self.sig.inherent_impl = false;
        Ok(())
    }

    pub(in crate::frontend) fn collect_impl(&mut self, next_id: &mut usize) -> Result<(), ae_span::Diagnostic> {
        self.cursor.pos += 1; // impl
        let first = self.identifier()?;
        // `impl Type { ... }` carries no `for`, so that name is the type itself.
        // A generic struct instantiates its methods per argument list, so its
        // impl is collected as a template instead of signatures (ADR-0187).
        if *self.current() == Kind::LBracket
            && (self.tables.generics.struct_names.contains_key(&first) || self.tables.generics.names.contains_key(&first)) {
            return self.collect_generic_impl(first);
        }
        if *self.current() != Kind::For { return self.collect_inherent_impl(first, next_id); }
        if first == "Drop" {
            return self.collect_drop_impl(next_id);
        }
        let trait_name = first;
        let tid = *self.tables.generics.trait_names.get(&trait_name)
            .ok_or_else(|| self.fail(&format!("impl names unknown trait '{trait_name}'")).with_code("E0301"))?;
        self.take(Kind::For)?;
        if let Kind::Ident(text) = self.current()
            && text == "T" { return Err(self.fail("an impl names the concrete type, not the trait's parameter T")); }
        let ty = self.parameter_type()?;
        // `Self` inside a trait impl's signatures stands for the concrete
        // type being implemented, exactly as in an inherent impl.
        self.sig.impl_self = Some(ty);
        let trait_file = self.tables.generics.traits[tid].file.clone();
        let type_file = match ty {
            Type::Struct(id) => Some(self.tables.structs[id].file.clone()),
            Type::Enum(_, id) => Some(self.tables.enums[id].file.clone()),
            _ => None,
        };
        // Coherence, v1 shape: the impl lives where the trait or the type
        // lives, so two files can never hand the same (trait, type) pair
        // conflicting behaviour.
        if trait_file != self.cursor.file && type_file.as_deref() != Some(self.cursor.file.as_str()) {
            let where_must = type_file.unwrap_or_else(|| format!("the file declaring the trait ({trait_file})"));
            return Err(self.fail(&format!(
                "impl of '{trait_name}' for '{}' must be in the file that declares the trait ({trait_file}) or the type ({}); this file may not add it",
                ty.name(self.tables.ctx), where_must)));
        }
        if !self.tables.generics.impls.insert((tid, ty.name(self.tables.ctx))) {
            return Err(self.fail(&format!("duplicate impl of '{trait_name}' for '{}'", ty.name(self.tables.ctx))));
        }
        if self.tables.generics.impls.len() > 256 { return Err(self.fail("impl limit exceeded (256 per program)")); }
        self.take(Kind::LBrace)?;
        while *self.current() != Kind::RBrace {
            if *self.current() == Kind::Eof { return Err(self.fail("expected '}' before end of file")); }
            self.take_pub();
            self.take(Kind::Fn)?;
            let method = self.identifier()?;
            if method == "main" { return Err(self.fail("an impl method cannot be named main")); }
            let mid = self.tables.generics.traits[tid].methods.iter().position(|m| m.name == method)
                .ok_or_else(|| self.fail(&format!("trait '{trait_name}' has no method '{method}'")).with_code("E0301"))?;
            let expected = self.tables.generics.traits[tid].methods[mid].clone();
            let substitute = |payload: &Payload| match payload {
                Payload::Param(0) => ty,
                Payload::Concrete(t) => *t,
                _ => unreachable!("trait payloads only use parameter 0"),
            };
            self.take(Kind::LParen)?;
            let mut types = Vec::new();
            if *self.current() != Kind::RParen {
                loop {
                    if types.len() >= 8 { return Err(self.fail("impl method parameter limit exceeded (8)")); }
                    // The receiver mirrors the trait's own spelling: `self`,
                    // `&self` or `&mut self`. A borrowed receiver becomes the
                    // same `StructRef`/`StructMut` an inherent method uses, so
                    // the stored signature is what the call site already knows
                    // how to pass (ADR-0251).
                    if types.is_empty() && *self.current() == Kind::Amp {
                        self.cursor.pos += 1;
                        let mut mutable_borrow = false;
                        if *self.current() == Kind::Mut { self.cursor.pos += 1; mutable_borrow = true; }
                        if !matches!(self.current(), Kind::Ident(text) if text.as_str() == "self") {
                            return Err(self.fail("write the receiver as '&self' or '&mut self'; any other parameter is written 'name: Type'"));
                        }
                        self.cursor.pos += 1;
                        let Type::Struct(sid) = ty else {
                            return Err(self.fail("a borrowed receiver needs a struct type; enum receivers are by value"));
                        };
                        types.push(if mutable_borrow { Type::StructMut(sid) } else { Type::StructRef(sid) });
                    } else if types.is_empty() && matches!(self.current(), Kind::Ident(text) if text.as_str() == "self") {
                        self.cursor.pos += 1;
                        types.push(ty);
                    } else {
                        if let Kind::Ident(text) = self.current()
                            && text == "T" { return Err(self.fail("an impl method signature uses the concrete type, not the trait's parameter T")); }
                        let _param = self.identifier()?;
                        self.take(Kind::Colon)?;
                        types.push(self.parameter_type()?);
                    }
                    if *self.current() != Kind::Comma { break; }
                    self.cursor.pos += 1;
                }
            }
            self.take(Kind::RParen)?;
            let mut expected_params: Vec<Type> = expected.params.iter().map(substitute).collect();
            if let Some(Type::Struct(sid)) = expected_params.first().copied() {
                match expected.receiver {
                    ReceiverKind::ByValue => {}
                    ReceiverKind::Shared => expected_params[0] = Type::StructRef(sid),
                    ReceiverKind::Mutable => expected_params[0] = Type::StructMut(sid),
                }
            }
            if types != expected_params {
                let want = expected_params.iter().map(|t| t.name(self.tables.ctx)).collect::<Vec<_>>().join(", ");
                let got = types.iter().map(|t| t.name(self.tables.ctx)).collect::<Vec<_>>().join(", ");
                return Err(self.fail(&format!("impl method '{method}' must take ({want}) to match trait '{trait_name}', found ({got})")));
            }
            self.take(Kind::Arrow)?;
            let ret = self.parameter_type()?;
            if ret != substitute(&expected.returns) {
                return Err(self.fail(&format!("impl method '{method}' must return {} to match trait '{trait_name}', found {}", substitute(&expected.returns).name(self.tables.ctx), ret.name(self.tables.ctx))));
            }
            self.tables.generics.next_fn_id = self.tables.generics.next_fn_id.max(*next_id);
            let id = self.tables.generics.next_fn_id;
            self.tables.generics.next_fn_id += 1;
            *next_id = self.tables.generics.next_fn_id;
            self.tables.id_order.push(id);
            let mangled = format!("{}#{}#{}", trait_name, method, ty.name(self.tables.ctx));
            let signature = Signature { id, params: types, ret, file: self.cursor.file.clone(), public: true, extern_c: false };
            if self.tables.functions.insert(mangled, signature).is_some() {
                return Err(self.fail(&format!("duplicate impl method '{method}' for this type")));
            }
            self.skip_balanced_braces()?;
        }
        self.take(Kind::RBrace)?;
        self.sig.impl_self = None;
        Ok(())
    }

    // Pass two: parse the impl method bodies in the same file order the
    // signature pass used, so `id_order` lines up exactly like it does for
    // the file's own functions.
    pub(in crate::frontend) fn parse_impl_bodies(&mut self, result: &mut Vec<Function>) -> Result<(), ae_span::Diagnostic> {
        self.cursor.pos += 1; // impl
        let first = self.identifier()?;
        // A generic impl's methods are templates: their bodies were stored as
        // token ranges in the signature pass and are parsed per instantiation,
        // so this pass steps over the whole block (ADR-0187).
        if *self.current() == Kind::LBracket
            && (self.tables.generics.struct_names.contains_key(&first) || self.tables.generics.names.contains_key(&first)) {
            self.skip_type_params();
            return self.skip_balanced_braces();
        }
        // The same shape decision the signature pass made, asked again from the
        // tokens: `for` means a trait impl, its absence an inherent one.
        let mut impl_target: Option<Type> = None;
        let inherent_type = if *self.current() == Kind::For {
            self.take(Kind::For)?;
            let ty = self.parameter_type()?;
            self.sig.impl_self = Some(ty);
            impl_target = Some(ty);
            if first == "Drop" {
                if let Type::Struct(sid) = ty {
                    Some(self.tables.structs[sid].name.clone())
                } else {
                    None
                }
            } else {
                None
            }
        } else if let Some(&sid) = self.tables.struct_names.get(&first) {
            self.sig.impl_self = Some(Type::Struct(sid));
            Some(first.clone())
        } else if let Some(&eid) = self.tables.enum_names.get(&first) {
            self.sig.impl_self = Some(Type::Enum(self.tables.enums[eid].name, eid));
            Some(first.clone())
        } else {
            return Err(self.fail(&format!("unknown type '{first}'")));
        };
        // The body route may take a receiver-less inherent associated
        // function (`fn circle(r: i64) -> Self`), but a trait-impl body
        // without a receiver stays typed: `Self` there is the trait's
        // implementer, which the resolved route does not model yet.
        self.sig.inherent_impl = inherent_type.is_some();
        self.take(Kind::LBrace)?;
        // The resolver and compiler share the method declaration tree. Keep
        // the token route for syntax the shared grammar cannot recover yet.
        let methods = ae_syntax::declaration::parse_impl_method_tokens(
            &self.cursor.file, self.cursor.source, &self.cursor.tokens, self.cursor.pos,
        ).unwrap_or_default();
        let mut methods = methods.iter().peekable();
        while *self.current() != Kind::RBrace {
            if *self.current() == Kind::Eof { return Err(self.fail("expected '}' before end of file")); }
            let start = self.cursor.tokens[self.cursor.pos].offset;
            let parsed_parameters = methods.next_if(|method| method.range.start == start)
                .and_then(|method| match &method.kind {
                    DeclarationKind::Function { parameters, .. } => Some(parameters.as_slice()),
                    _ => None,
                });
            self.take_pub();
            self.take(Kind::Fn)?;
            let method = self.identifier()?;
            let id = self.tables.id_order[result.len()];
            self.sig.fn_name = format!("{first}::{method}");
            // The body pass binds `self` to the type the signature pass gave
            // THIS method — by value or as a read-only borrow — so an impl
            // block can mix `self` and `&self` methods. A trait impl has no
            // inherent entry; its receiver comes from the mangled signature the
            // signature pass recorded for `trait#method#type` (ADR-0251).
            self.sig.receiver = match inherent_type.as_ref() {
                Some(type_name) => self.tables.generics.inherent.get(&format!("{type_name}#{method}")).and_then(|def| def.receiver),
                None => impl_target.and_then(|ty| {
                    let key = format!("{first}#{method}#{}", ty.name(self.tables.ctx));
                    self.tables.functions.get(&key)
                        .and_then(|sig| sig.params.first().copied())
                        .filter(|ty| matches!(ty, Type::Struct(_) | Type::StructRef(_) | Type::StructMut(_)))
                }),
            };
            let parsed = self.function_rest_with_parameters(false, id, parsed_parameters);
            self.sig.receiver = None;
            result.push(parsed?);
        }
        self.take(Kind::RBrace)?;
        self.sig.impl_self = None;
        self.sig.inherent_impl = false;
        Ok(())
    }
}
