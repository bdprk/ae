use super::*;

impl<'a> Parser<'a> {
    pub(in crate::frontend) fn lower_shared_associated_call(
        &mut self,
        callee: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        expression: &ae_syntax::expression::Expression,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Qualified { base, name: method } = &callee.kind else { return Ok(None) };
        let type_name = match &base.kind {
            ExpressionKind::Atom(Kind::Ident(name)) => {
                if name == "Self" {
                    match self.sig.impl_self {
                        Some(Type::Struct(sid)) => self.tables.structs[sid].name.clone(),
                        Some(Type::Enum(name, _)) => name.to_owned(),
                        _ => return Ok(None),
                    }
                } else {
                    name.clone()
                }
            }
            // A generic instance (`Wrapper[i64]::new(..)`): the cached or
            // freshly instantiated layout names the impl template, and the
            // instance method supplies the signature.
            _ => return Ok(self.lower_shared_generic_associated_call(base, method, arguments, expression)),
        };
        let public = if let Some(&sid) = self.tables.struct_names.get(&type_name) {
            let def = &self.tables.structs[sid];
            def.public || def.file == self.cursor.file || def.file == PRELUDE
        } else if let Some(&eid) = self.tables.enum_names.get(&type_name) {
            let def = &self.tables.enums[eid];
            def.public || def.file == self.cursor.file || def.file == PRELUDE
        } else {
            return Ok(None);
        };
        if !public {
            return Ok(None);
        }
        let key = format!("{type_name}#{method}");
        match self.tables.generics.inherent.get(&key).cloned() {
            Some(def) if def.receiver.is_some() => Err(self.error_at(callee.range.start, &format!(
                "'{type_name}::{method}' takes a receiver; call it as 'value.{method}(...)' instead")).with_code("E0301")),
            Some(def) if !def.signature.public => Ok(None),
            Some(def) => {
                let params = def.signature.params.clone();
                let mut nodes_left = 128;
                let mut effects = SharedExpressionEffects::default();
                let Some(args) = self.lower_shared_call_arguments(arguments, &params, 64, &mut nodes_left, &mut effects) else {
                    return Ok(None);
                };
                self.commit_shared_effects(effects);
                self.seek_scalar_offset(expression.range.end);
                Ok(Some((self.call_at(expression.range.end, def.signature.id, args, def.signature.ret), def.signature.ret)))
            }
            None => {
                // The typed route's missing-associated-function diagnostic
                // lists the type's impl entries, receiver-bearing ones too.
                let prefix = format!("{type_name}#");
                let mut names: Vec<String> = self.tables.generics.inherent.keys()
                    .filter_map(|entry| entry.strip_prefix(&prefix).map(str::to_owned))
                    .collect();
                names.sort();
                if names.is_empty() {
                    return Err(self.error_at(callee.range.end, &format!(
                        "type '{type_name}' has no methods; declare one in 'impl {type_name} {{ ... }}'")).with_code("E0301"));
                }
                Err(self.error_at(callee.range.end, &format!(
                    "type '{type_name}' has no associated function '{method}'; it has {}",
                    names.join(", "))).with_code("E0301"))
            }
        }
    }

    /// `Type[Args]::method(...)` on a generic struct or enum: instantiate the
    /// layout (cached first), find the associated function in the generic
    /// impl template, instantiate the method, and lower the arguments from
    /// the shared nodes. `None` keeps the typed diagnostics for a receiver
    /// entry, an unknown method or an argument shape the shared lowering does
    /// not cover.
    pub(in crate::frontend) fn lower_shared_generic_associated_call(
        &mut self,
        base: &ae_syntax::expression::Expression,
        method: &str,
        arguments: &[ae_syntax::expression::Expression],
        expression: &ae_syntax::expression::Expression,
    ) -> Option<(Expr, Type)> {
        use ae_syntax::expression::ExpressionKind;
        let (gname, type_ranges) = match &base.kind {
            ExpressionKind::Specialization { base, arguments }
            | ExpressionKind::BracketedCallTarget { base, arguments } => match &base.kind {
                ExpressionKind::Atom(Kind::Ident(name)) => (name.clone(), arguments.clone()),
                _ => return None,
            },
            _ => return None,
        };
        let shapes = self.loose_shape_arguments(&type_ranges)?;
        let type_args: Vec<Type> = shapes.iter().map(|shape| self.shape_type(shape, base.range.start)).collect::<Option<_>>()?;
        let instance = if let Some(&gid) = self.tables.generics.struct_names.get(&gname) {
            let sid = match self.cached_struct_specialization(&gname, &type_ranges) {
                Some(sid) => sid,
                None => self.instantiate_struct(gid, type_args.clone(), base.range.start).ok()?,
            };
            let (origin_gid, origin_args) = self.tables.generics.struct_origin.get(&sid).cloned()?;
            let gimpl = self.tables.generics.generic_impls.get(&gname)?.clone();
            let method_def = gimpl.methods.iter().find(|entry| entry.name == method)?.clone();
            if method_def.receiver.is_some() {
                return None;
            }
            self.instantiate_impl_method(&gname, method, sid, origin_gid, &origin_args, base.range.start).ok()?
        } else if let Some(&gid) = self.tables.generics.names.get(&gname) {
            let eid = match self.cached_enum_specialization(&gname, &type_ranges) {
                Some(eid) => eid,
                None => self.instantiate_enum(gid, type_args.clone(), base.range.start).ok()?,
            };
            let (origin_gid, origin_args) = self.tables.generics.enum_origin.get(&eid).cloned()?;
            let gimpl = self.tables.generics.generic_impls.get(&gname)?.clone();
            let method_def = gimpl.methods.iter().find(|entry| entry.name == method)?.clone();
            if method_def.receiver.is_some() {
                return None;
            }
            self.instantiate_impl_method(&gname, method, eid, origin_gid, &origin_args, base.range.start).ok()?
        } else {
            return None;
        };
        let (id, params, ret) = instance;
        let mut nodes_left = 128;
        let mut effects = SharedExpressionEffects::default();
        let args = self.lower_shared_call_arguments(arguments, &params, 64, &mut nodes_left, &mut effects)?;
        self.commit_shared_effects(effects);
        self.seek_scalar_offset(expression.range.end);
        Some((self.call_at(expression.range.end, id, args, ret), ret))
    }

    /// A variant path the shared tree spells `Enum::Variant` or
    /// `Enum::Variant(payload, ...)`: lower the payload from the shared nodes
    /// instead of handing the tokens back to the typed parser. `None` means
    /// the path names no variant (an associated call or function value), and
    /// the caller keeps the typed delegation for it.
    pub(in crate::frontend) fn coerce_to_fn(
        &self,
        expr: Expr,
        actual: Type,
        expected: Type,
        context: &str,
    ) -> Result<(Expr, Type), ae_span::Diagnostic> {
        if actual == expected {
            return Ok((expr, actual));
        }
        let Type::Fn(sig) = expected else {
            return Ok((expr, actual));
        };
        let cid = match (&expr, actual) {
            (Expr::ClosureLit(cid), _) => *cid,
            (_, Type::Closure(cid)) => cid,
            _ => return Ok((expr, actual)),
        };
        let def = &self.tables.generics.closures[cid];
        if !def.value_captures.is_empty() || !def.borrow_captures.is_empty() {
            return Err(self.fail("a closure with captures cannot be passed as a function value; make it parameter-only or bind its inputs as arguments").with_code("E0501"));
        }
        let (params, returns) = self.tables.ctx.fn_sig(sig);
        if def.params != params || def.ret != returns {
            let got = format!(
                "fn({}) -> {}",
                def.params.iter().map(|t| t.name(self.tables.ctx)).collect::<Vec<_>>().join(", "),
                def.ret.name(self.tables.ctx),
            );
            return Err(self.fail(&format!("{context}: expected {}, found {got}", expected.name(self.tables.ctx))));
        }
        Ok((Expr::FnRef(def.fn_id, sig), expected))
    }

    pub(in super::super) fn lower_fn_sig_call_args(
        &mut self,
        callee_name: &str,
        sig: usize,
        _expression: &ae_syntax::expression::Expression,
        arguments: &[ae_syntax::expression::Expression],
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<(Vec<Argument>, Type), ae_span::Diagnostic> {
        let (params, ret) = self.tables.ctx.fn_sig(sig);
        let mut args = Vec::with_capacity(arguments.len());
        for (index, argument) in arguments.iter().enumerate() {
            self.seek_scalar_offset(argument.range.start);
            let Some(expected) = params.get(index).copied() else {
                return Err(self.fail(&format!("too many arguments to '{callee_name}'")));
            };
            let (value, actual) = self.lower_scalar_body_expression(argument, slots)?;
            let (value, actual) = self.coerce_to_fn(
                value,
                actual,
                expected,
                &format!("argument {} to '{callee_name}'", index + 1),
            )?;
            if matches!(expected, Type::StrView) {
                if !matches!(actual, Type::String | Type::StrView) {
                    self.seek_scalar_offset(argument.range.end);
                    return Err(self.fail(&format!(
                        "argument must be a string or string view, found {}",
                        actual.name(self.tables.ctx)
                    )));
                }
                args.push(Argument::View(value));
                continue;
            }
            self.check_value_argument_type(callee_name, index, expected, actual, Some(&argument.range))?;
            if self.is_owned(actual)
                && let Expr::Variable(source, ..) = &value
            {
                self.legacy_borrow.moved.insert(*source);
            }
            args.push(Argument::Value(value));
        }
        if args.len() != params.len() {
            return Err(self.fail(&format!(
                "function '{callee_name}' expects {} arguments, got {}",
                params.len(),
                args.len()
            )));
        }
        Ok((args, ret))
    }
}
