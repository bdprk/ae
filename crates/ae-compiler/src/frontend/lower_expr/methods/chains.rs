use super::*;

impl<'a> Parser<'a> {
    pub(in crate::frontend) fn lower_shared_chain_call(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        base: &ae_syntax::expression::Expression,
        method: &str,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        let Some(receiver_ty) = self.chain_return_type(base) else {
            return Ok(None);
        };
        let Some((signature, receiver, _method_receiver_ty)) = self.resolve_inherent_method(method, receiver_ty) else {
            return Ok(None);
        };
        // A borrowed receiver needs a bare named variable as storage. The
        // typed route consumes the argument list first and then reports the
        // rule at the call's closing `)`, so do the same.
        if matches!(receiver, Some(Type::StructRef(_) | Type::StructMut(_)))
            || matches!(receiver_ty, Type::StructRef(_) | Type::StructMut(_))
        {
            let params = signature.params[1..].to_vec();
            let mut nodes_left = 128;
            let mut effects = SharedExpressionEffects::default();
            if self.lower_shared_call_arguments(arguments, &params, 64, &mut nodes_left, &mut effects).is_none() {
                return Ok(None);
            }
            self.seek_scalar_offset(expression.range.end);
            return Err(self.fail(&format!("'{method}' borrows its receiver, so the receiver must be a bare struct variable; bind the value to a variable first")).with_code("E0106"));
        }
        if !matches!(receiver, Some(ty) if ty == receiver_ty) {
            return Ok(None);
        }
        let ret = signature.ret;
        let params = signature.params[1..].to_vec();
        let mut nodes_left = 128;
        let mut effects = SharedExpressionEffects::default();
        let Some(rest) = self.lower_shared_call_arguments(arguments, &params, 64, &mut nodes_left, &mut effects) else {
            return Ok(None);
        };
        let (receiver_value, actual) = self.lower_scalar_body_expression(base, slots)?;
        if actual != receiver_ty {
            return Ok(None);
        }
        self.commit_shared_effects(effects);
        let mut args = Vec::with_capacity(rest.len() + 1);
        args.push(Argument::Value(receiver_value));
        args.extend(rest);
        self.seek_scalar_offset(expression.range.end);
        Ok(Some((self.call_at(expression.range.end, signature.id, args, ret), ret)))
    }

    /// The declared result type of a call chain, without lowering it:
    /// `Type::method(...)` on a plain struct or enum answers from the inherent
    /// impl entry when the entry is receiver-less and the arity matches; a
    /// by-value method on such a chain descends recursively. Only shapes whose
    /// evaluation the chain helper can then repeat are admitted.
    pub(in super::super) fn chain_return_type(&self, base: &ae_syntax::expression::Expression) -> Option<Type> {
        use ae_syntax::expression::ExpressionKind;
        match &base.kind {
            ExpressionKind::Atom(Kind::Ident(name)) => self.bindings.names.get(name).map(|&(_, _, ty)| ty),
            ExpressionKind::Call { callee, arguments } => match &callee.kind {
                ExpressionKind::Qualified { base: target, name: method } => {
                    let type_name = match &target.kind {
                        ExpressionKind::Atom(Kind::Ident(name)) => {
                            if name == "Self" {
                                match self.sig.impl_self {
                                    Some(Type::Struct(sid)) => self.tables.structs[sid].name.clone(),
                                    Some(Type::Enum(name, _)) => name.to_owned(),
                                    _ => return None,
                                }
                            } else {
                                name.clone()
                            }
                        }
                        _ => return None,
                    };
                    let key = format!("{type_name}#{method}");
                    let def = self.tables.generics.inherent.get(&key)?;
                    if def.receiver.is_some() || arguments.len() != def.signature.params.len() {
                        return None;
                    }
                    Some(def.signature.ret)
                }
                ExpressionKind::Field { base: inner, name: method } => {
                    let inner_ty = self.chain_return_type(inner)?;
                    let (signature, receiver, _) = self.resolve_inherent_method(method, inner_ty)?;
                    if !matches!(receiver, Some(ty) if ty == inner_ty) {
                        return None;
                    }
                    if arguments.len() + 1 != signature.params.len() {
                        return None;
                    }
                    Some(signature.ret)
                }
                // A direct call root (`make().area()`): the function's
                // declared return types the chain.
                ExpressionKind::Atom(Kind::Ident(name)) => {
                    let signature = self.tables.functions.get(name)?;
                    (arguments.len() == signature.params.len()).then_some(signature.ret)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// `ptr_write`, `ptr_drop_in_place` and `bytes` from the shared nodes.
    /// Only successful shapes lower here; an unsafe-context violation, a
    /// wrong pointer or a wrong argument type returns `Ok(None)` so the typed
    /// parser still owns those pinned diagnostics.
    pub(in crate::frontend) fn lower_shared_intrinsic(
        &mut self,
        name: &str,
        expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        match name {
            "ptr_write" => {
                if arguments.len() != 2 || self.guards.unsafe_depth == 0 {
                    return Ok(None);
                }
                let (pointer, pointer_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                let Type::PtrMut(pointee_id) = pointer_ty else {
                    return Ok(None);
                };
                let pointee = self.tables.ctx.ptr_pointee(pointee_id);
                let (value, value_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
                if value_ty != pointee {
                    return Ok(None);
                }
                if self.is_owned(value_ty)
                    && let Expr::Variable(slot, ..) = &value {
                        self.legacy_borrow.moved.insert(*slot);
                    }
                self.seek_scalar_offset(expression.range.end);
                let (line, column) = self.position();
                Ok(Some((Expr::PtrWrite(Box::new(pointer), Box::new(value), pointee, line, column), Type::Int(IntTy::I64))))
            }
            "ptr_drop_in_place" => {
                if arguments.len() != 1 || self.guards.unsafe_depth == 0 {
                    return Ok(None);
                }
                let (pointer, pointer_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                let Type::PtrMut(pointee_id) = pointer_ty else {
                    return Ok(None);
                };
                let pointee = self.tables.ctx.ptr_pointee(pointee_id);
                self.seek_scalar_offset(expression.range.end);
                let (line, column) = self.position();
                Ok(Some((Expr::PtrDropInPlace(Box::new(pointer), pointee, line, column), Type::Int(IntTy::I64))))
            }
            "bytes" => {
                if arguments.len() != 1 {
                    return Ok(None);
                }
                let (value, ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
                if !matches!(ty, Type::String | Type::StrView) {
                    return Ok(None);
                }
                self.seek_scalar_offset(expression.range.end);
                let (line, column) = self.position();
                let ty = Type::Vector(self.tables.ctx.intern_vector_elem(Type::Int(IntTy::I64)));
                Ok(Some((Expr::Bytes(Box::new(value), line, column), ty)))
            }
            _ => Ok(None),
        }
    }

    /// Lower one bound of a `&name[start..end]` slice argument (ADR-0236
    /// rung 3): the bracket range is parsed back into a scalar expression,
    /// which must be i64.
    pub(in crate::frontend) fn lower_shared_tokenize(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        if arguments.len() != 2 {
            return Ok(None);
        }
        self.seek_scalar_offset(expression.range.start);
        let (line, col) = self.position();
        let (base, base_ty) = self.lower_scalar_body_expression(&arguments[0], slots)?;
        if base_ty != Type::String {
            return Ok(None);
        }
        let (vid, field) = match &base {
            Expr::Variable(id, Type::String, _, _) => (*id, None),
            Expr::Field(inner, fname, Type::String) => match inner.as_ref() {
                Expr::Variable(id, Type::Struct(_), _, _) => (*id, Some(fname.clone())),
                _ => {
                    self.seek_scalar_offset(arguments[0].range.end);
                    return Err(self.fail("tokenize can follow a string field only on a struct variable"));
                }
            },
            _ => {
                self.seek_scalar_offset(arguments[0].range.end);
                return Err(self.fail("tokenize expects a string variable or a string field of a struct variable (the cursor borrows its base)"));
            }
        };
        self.seek_scalar_offset(arguments[1].range.start);
        let (sep, sep_ty) = self.lower_scalar_body_expression(&arguments[1], slots)?;
        if !matches!(sep_ty, Type::String | Type::StrView) {
            return Ok(None);
        }
        self.seek_scalar_offset(expression.range.end);
        let depth = self.bindings.scopes.len();
        if !self.legacy_borrow.borrows.iter().any(|&(id, _, _)| id == vid) {
            self.legacy_borrow.borrows.push((vid, depth, BorrowKind::View));
        }
        Ok(Some((Expr::Tokens(vid, field, Box::new(sep), line, col), Type::Tokens)))
    }

    pub(super) fn lower_dyn_method_call(
        &mut self,
        tid: usize,
        method_name: &str,
        receiver: Expr,
        arguments: &[ae_syntax::expression::Expression],
        expression: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        let trait_def = self.tables.generics.traits.get(tid).cloned()
            .ok_or_else(|| self.fail("unknown trait for dynamic dispatch"))?;
        let Some(mid) = trait_def.methods.iter().position(|method| method.name == method_name) else {
            let mut names: Vec<String> = trait_def.methods.iter().map(|method| method.name.clone()).collect();
            names.sort();
            return Err(self.error_at(
                expression.range.end,
                &format!("trait '{}' has no method '{method_name}'; it has {}", trait_def.name, names.join(", ")),
            ).with_code("E0301"));
        };
        let method = &trait_def.methods[mid];
        let expected_params: Vec<Type> = method.params.iter().skip(1).map(|payload| match payload {
            Payload::Concrete(ty) => *ty,
            _ => Type::Unit,
        }).collect();
        if arguments.len() != expected_params.len() {
            return Err(self.error_at(
                expression.range.end,
                &format!("method '{method_name}' expects {} argument(s), got {}", expected_params.len(), arguments.len()),
            ).with_code("E0212"));
        }
        let mut args = Vec::with_capacity(arguments.len());
        for (index, argument) in arguments.iter().enumerate() {
            self.seek_scalar_offset(argument.range.start);
            let (value, actual) = self.lower_scalar_body_expression(argument, slots)?;
            let expected = expected_params[index];
            if expected == Type::Unit {
                return Err(self.error_at(
                    expression.range.end,
                    &format!("trait '{}' is not object-safe: method '{method_name}' mentions T outside its receiver", trait_def.name),
                ).with_code("E0301"));
            }
            self.check_value_argument_type(method_name, index, expected, actual, Some(&argument.range))?;
            if self.is_owned(actual)
                && let Expr::Variable(slot, ..) = &value
            {
                self.legacy_borrow.moved.insert(*slot);
            }
            args.push(Argument::Value(value));
        }
        let ret = match method.returns {
            Payload::Concrete(ty) => ty,
            _ => {
                return Err(self.error_at(
                    expression.range.end,
                    &format!("trait '{}' is not object-safe: method '{method_name}' returns T", trait_def.name),
                ).with_code("E0301"));
            }
        };
        self.seek_scalar_offset(expression.range.end);
        let (line, column) = self.position();
        Ok((Expr::DynCall(Box::new(receiver), tid, mid, args, ret, line, column), ret))
    }
}
