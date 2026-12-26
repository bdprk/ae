use crate::frontend::*;
use crate::frontend::parser::SharedExpressionEffects;

impl<'a> Parser<'a> {
    pub(super) fn lower_scalar_method_call(
        &mut self,
        expression: &ae_syntax::expression::Expression,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
    ) -> Result<Option<(Expr, Type)>, ae_span::Diagnostic> {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Call { callee, arguments } = &expression.kind else {
            unreachable!("lower_scalar_method_call is only called for a call expression")
        };
        let ExpressionKind::Field { base, name: method_name } = &callee.kind else {
            return Ok(None);
        };
        if method_name == "drop" {
            return Err(self.error_at(callee.range.start, "destructor 'drop' cannot be called directly").with_code("E0302"));
        }
        if let Some(int_method) = IntMethodKind::from_name(method_name) {
            let (receiver_expr, receiver_ty) = if let ExpressionKind::Atom(Kind::Ident(receiver)) = &base.kind {
                let &(slot, _, ty) = self.bindings.names.get(receiver).ok_or_else(|| {
                    self.fail(&format!("unknown variable '{receiver}'")).with_code("E0101")
                })?;
                self.seek_scalar_offset(base.range.start);
                let (line, column) = self.position();
                (Expr::Variable(slot, ty, line, column), ty)
            } else {
                self.seek_scalar_offset(base.range.start);
                self.lower_scalar_body_expression(base, slots)?
            };
            let Type::Int(width) = receiver_ty else {
                self.seek_scalar_offset(callee.range.end);
                return Err(self.fail(&format!("type {} has no method '{method_name}'", receiver_ty.name(self.tables.ctx))).with_code("E0301"));
            };
            if int_method == IntMethodKind::CheckedNeg && !width.signed() {
                self.seek_scalar_offset(callee.range.end);
                return Err(self.fail("checked_neg is only defined for signed integer types").with_code("E0211"));
            }
            let expected_arity = if int_method.is_unary() { 0 } else { 1 };
            if arguments.len() != expected_arity {
                self.seek_scalar_offset(callee.range.end);
                return Err(self.fail(&format!("'{method_name}' takes {expected_arity} argument(s), found {}", arguments.len())).with_code("E0211"));
            }
            let arg_expr = if int_method.is_unary() {
                None
            } else {
                let arg = &arguments[0];
                self.seek_scalar_offset(arg.range.start);
                let (arg_val, arg_ty) = self.lower_scalar_body_expression(arg, slots)?;
                if arg_ty != receiver_ty {
                    self.seek_scalar_offset(arg.range.end);
                    return Err(self.fail(&format!(
                        "argument to '{method_name}' must be {}, found {}",
                        self.type_spelling(receiver_ty),
                        self.type_spelling(arg_ty),
                    )).with_code("E0211"));
                }
                Some(Box::new(arg_val))
            };
            self.seek_scalar_offset(expression.range.end);
            let (line, column) = self.position();
            let result_ty = if int_method.is_checked() {
                let eid = self.instantiate_enum(0, vec![Type::Int(width)], callee.range.end)?;
                Type::Enum(self.tables.enums[eid].name, eid)
            } else {
                Type::Int(width)
            };
            return Ok(Some((Expr::IntMethod(int_method, Box::new(receiver_expr), arg_expr, result_ty, line, column), result_ty)));
        }
        if let Some(Type::DynTrait(tid)) = self.chain_call_type(base, &HashMap::new()) {
            let (receiver, _) = self.lower_scalar_body_expression(base, slots)?;
            let call = self.lower_dyn_method_call(tid, method_name, receiver, arguments, expression, slots)?;
            return Ok(Some(call));
        }
        // A method on a temporary whose receiver is taken by
        // value (`Counter::starting(1, 2).value()`): the
        // associated call's return type resolves without lowering,
        // so the chain is built here before any side effect. A
        // borrowed receiver on a temporary, or any shape the
        // precompute cannot answer, keeps the typed delegation
        // below.
        if !matches!(base.kind, ExpressionKind::Atom(Kind::Ident(_)))
            && let Some((value, ty)) = self.lower_shared_chain_call(expression, base, method_name, arguments, slots)? {
                return Ok(Some((value, ty)));
            }
        // A deref through a chained receiver
        // (`raw.deref().next.deref()`): the receiver lowers
        // recursively and the pointer checks stay the typed
        // route's own — the `unsafe` gate points at the method
        // and a non-pointer receiver keeps the typed delegation
        // below.
        if !matches!(base.kind, ExpressionKind::Atom(Kind::Ident(_)))
            && method_name == "deref"
            && arguments.is_empty()
        {
            let (operand, ty) = self.lower_scalar_body_expression(base, slots)?;
            if let Type::Ptr(id) | Type::PtrMut(id) = ty {
                let method = self.cursor.tokens.partition_point(|token| token.offset < callee.range.end) - 1;
                let method_offset = self.cursor.tokens[method].offset;
                self.check_pointer_deref(method_offset)?;
                self.seek_scalar_offset(expression.range.end);
                let (line, column) = self.position();
                // An owned pointee reads as a view (ADR-0245
                // stage 2): the header must not gain a second
                // owner through a value copy.
                let pointee = self.tables.ctx.ptr_pointee(id);
                let ty = match pointee {
                    Type::String => Type::StrView,
                    Type::Vector(id) => Type::VectorRef(id),
                    Type::MapOf(id) => Type::MapRef(id),
                    other => other,
                };
                return Ok(Some((Expr::DerefPtr(Box::new(operand), line, column), ty)));
            }
        }
        // A method call on a field place (`o.child.finish()`): the field
        // read is the receiver, and a borrowing method takes its address.
        // Only a resolved inherent method with a `&self`/`&mut self`
        // receiver takes this path; everything else keeps the diagnostic
        // below.
        if matches!(base.kind, ExpressionKind::Field { .. }) {
            let (receiver, receiver_ty) = self.lower_scalar_body_expression(base, slots)?;
            if let Some((signature, _, _)) = self.resolve_inherent_method(method_name, receiver_ty)
                && matches!(signature.params.first(), Some(Type::StructMut(_)) | Some(Type::StructRef(_)))
            {
                let root = crate::frontend::route_marks::field_chain_root(base).and_then(|node| {
                    if let ExpressionKind::Atom(Kind::Ident(name)) = &node.kind {
                        self.bindings.names.get(name).map(|&(slot, mutable, ty)| (slot, mutable, ty))
                    } else {
                        None
                    }
                });
                return self.lower_place_method_call(method_name, receiver, receiver_ty, root, signature, expression, arguments, slots).map(Some);
            }
            self.seek_scalar_offset(expression.range.start);
            return Ok(Some(self.unsupported_expression()?));
        }
        // A method on a temporary or chained result
        // (`start.shifted(1, 2).shifted(0, -6)`): the typed postfix
        // layer owns the receiver semantics and the diagnostics;
        // delegate the whole call. The binding power comes from the
        // operator that follows this operand in the shared tree, so
        // the typed parse stops at the operand's end and the
        // enclosing operator (`... .value() == 11`) stays with the
        // shared lowering.
        if !matches!(base.kind, ExpressionKind::Atom(Kind::Ident(_))) {
            self.seek_scalar_offset(expression.range.start);
            let parsed = self.unsupported_expression()?;
            // The typed parse consumed exactly this operand; the
            // surrounding shared nodes own what follows.
            self.seek_scalar_offset(expression.range.end);
            return Ok(Some(parsed));
        }
        // A method receiver is a borrow, not a value read: its
        // slot comes from `names`. The re-check admitted only
        // calls `resolve_inherent_method` answers, so this path
        // and the gate agree.
        if let ExpressionKind::Atom(Kind::Ident(receiver)) = &base.kind
            && let Some(&(slot, _, ty)) = self.bindings.names.get(receiver)
                && !matches!(ty, Type::Ptr(_) | Type::PtrMut(_)) {
                    if let Some((signature, _, _)) = self.resolve_inherent_method(method_name, ty) {
                        return self.lower_method_call(method_name, slot, ty, signature, expression, arguments, slots).map(Some);
                    }
                    if let Type::Struct(sid) | Type::StructRef(sid) | Type::StructMut(sid) = ty
                        && let Some((_, fty)) = self.tables.structs[sid].fields.iter().find(|(f, _)| f == method_name).cloned()
                    {
                        if matches!(fty, Type::Fn(_)) {
                            let (callee_expr, callee_ty) = self.lower_scalar_body_expression(callee, slots)?;
                            if let Type::Fn(sig) = callee_ty {
                                let (args, ret) = self.lower_fn_sig_call_args(method_name, sig, expression, arguments, slots)?;
                                self.seek_scalar_offset(expression.range.end);
                                return Ok(Some((Expr::FnExprCall(Box::new(callee_expr), args, ret, sig), ret)));
                            }
                        } else if let Type::Struct(env_sid) = fty
                            && let Some(env) = self.tables.generics.closure_envs.get(&env_sid).cloned()
                        {
                            let (callee_expr, _) = self.lower_scalar_body_expression(callee, slots)?;
                            let (mut args, ret) = self.lower_fn_sig_call_args(method_name, env.sig, expression, arguments, slots)?;
                            self.seek_scalar_offset(callee.range.start);
                            let (line, column) = self.position();
                            let env_arg = match env.kind {
                                CallableKind::Fn => Argument::Value(Expr::BorrowAs(Box::new(callee_expr), false, line, column)),
                                CallableKind::FnMut => Argument::Value(Expr::BorrowAs(Box::new(callee_expr), true, line, column)),
                                CallableKind::FnOnce => Argument::Value(callee_expr),
                            };
                            args.insert(0, env_arg);
                            self.seek_scalar_offset(expression.range.end);
                            return Ok(Some((self.call_at(expression.range.end, env.wrapper_fn_id, args, ret), ret)));
                        }
                    }
                    // A generic-instance receiver resolves lazily
                    // here (the gate is permissive and stateless);
                    // a missing method reproduces the typed route's
                    // pinned diagnostics.
                    let sid = match ty {
                        Type::Struct(sid) | Type::StructMut(sid) | Type::StructRef(sid) => Some((sid, false)),
                        Type::Enum(_, sid) => Some((sid, true)),
                        _ => None,
                    };
                    if let Some((sid, is_enum)) = sid {
                        let origin = if is_enum {
                            self.tables.generics.enum_origin.get(&sid).cloned()
                        } else {
                            self.tables.generics.struct_origin.get(&sid).cloned()
                        };
                        if let Some((gid, origin_args)) = origin {
                            let template = if is_enum {
                                self.tables.generics.defs[gid].name.clone()
                            } else {
                                self.tables.generics.struct_defs[gid].name.clone()
                            };
                            let Some(gimpl) = self.tables.generics.generic_impls.get(&template).cloned() else {
                                return Err(self.error_at(callee.range.end, &format!("the impl for '{template}' has no method '{method_name}'")).with_code("E0301"));
                            };
                            let mut names: Vec<String> = gimpl.methods.iter().map(|m| m.name.clone()).collect();
                            names.sort();
                            let Some(mdef) = gimpl.methods.iter().find(|m| m.name == *method_name) else {
                                return Err(self.error_at(callee.range.end, &format!("the impl for '{template}' has no method '{method_name}'; it has {}", names.join(", "))).with_code("E0301"));
                            };
                            if mdef.receiver.is_some() {
                                let (id, params, ret) = self.instantiate_impl_method(&template, method_name, sid, gid, &origin_args, expression.range.start)?;
                                let signature = Signature { id, params, ret, file: self.cursor.file.clone(), public: true, extern_c: false };
                                return self.lower_method_call(method_name, slot, ty, signature, expression, arguments, slots).map(Some);
                            }
                            return Err(self.error_at(callee.range.end, &format!("'{template}::{method_name}' is an associated function, so it takes no receiver")).with_code("E0301"));
                        }
                        // A method spelled on a constrained parameter
                        // (`c.bump()` where `c` is `&mut T`, `T: Bump`)
                        // dispatches through the trait impl's mangled
                        // signature, exactly as the free-call form does
                        // (ADR-0251).
                        if let Some(signature) = self.try_resolve_trait_call(method_name, expression.range.start)? {
                            return self.lower_method_call(method_name, slot, ty, signature, expression, arguments, slots).map(Some);
                        }
                        // A method a trait impl provides is callable on
                        // the concrete value too: the impl's mangled
                        // signature is the callee (ADR-0251).
                        let concrete_receiver = match ty {
                            Type::StructMut(sid) | Type::StructRef(sid) => Type::Struct(sid),
                            other => other,
                        };
                        if let Some(signature) = self.concrete_trait_method(concrete_receiver, method_name) {
                            return self.lower_method_call(method_name, slot, ty, signature, expression, arguments, slots).map(Some);
                        }
                        let type_name = match ty {
                            Type::Enum(name, _) => name.to_owned(),
                            _ => self.tables.structs[sid].name.clone(),
                        };
                        // The table knows the method but its entry
                        // declares no receiver: a value call is the
                        // typed route's associated-function error,
                        // not a missing method.
                        if self.tables.generics.inherent.get(&format!("{type_name}#{method_name}"))
                            .is_some_and(|definition| definition.receiver.is_none())
                        {
                            return Err(self.error_at(callee.range.end, &format!("'{type_name}::{method_name}' is an associated function, so it takes no receiver; call it as '{type_name}::{method_name}(...)'")).with_code("E0301"));
                        }
                        let mut names: Vec<String> = self.tables.generics.inherent.keys()
                            .filter(|key| key.starts_with(&format!("{type_name}#")))
                            .filter_map(|key| key.split('#').nth(1).map(|name| name.to_owned()))
                            .collect();
                        names.sort();
                        if names.is_empty() {
                            return Err(self.error_at(callee.range.end, &format!("type '{type_name}' has no methods; declare one in 'impl {type_name} {{ ... }}'")).with_code("E0301"));
                        }
                        return Err(self.error_at(callee.range.end, &format!("type '{type_name}' has no method '{method_name}'; it has {}", names.join(", "))).with_code("E0301"));
                    }
                    return Err(self.fail(&format!("type {} has no fields or methods", ty.name(self.tables.ctx))));
                }
        // The receiver's slot comes from `names`: a pointer binding
        // the resolver could not spell yet (the result of
        // `buf.offset(1)`, say) still has an authoritative slot by
        // the time this statement lowers.
        let (operand, ty) = if let ExpressionKind::Atom(Kind::Ident(receiver)) = &base.kind {
            let &(slot, _, ty) = self.bindings.names.get(receiver).ok_or_else(|| {
                self.fail(&format!("unknown variable '{receiver}'")).with_code("E0101")
            })?;
            self.seek_scalar_offset(base.range.start);
            let (line, column) = self.position();
            (Expr::Variable(slot, ty, line, column), ty)
        } else {
            self.lower_scalar_body_expression(base, slots)?
        };
        let (Type::Ptr(id) | Type::PtrMut(id)) = ty else {
            return Err(self.fail(&format!("type {} has no fields or methods", ty.name(self.tables.ctx))));
        };
        let method = self.cursor.tokens.partition_point(|token| token.offset < callee.range.end) - 1;
        let method_offset = self.cursor.tokens[method].offset;
        // `offset(n)` / `byte_offset(n)` (ADR-0209 step A): the
        // address moves by n elements or n bytes, the result is
        // the same pointer type. The gate's marks admitted only
        // these three names, so anything else is `deref`'s
        // diagnostic below.
        if method_name == "offset" || method_name == "byte_offset" {
            if self.guards.unsafe_depth == 0 {
                return Err(self.error_at(method_offset, "pointer arithmetic requires 'unsafe'"));
            }
            let [count] = arguments.as_slice() else {
                self.seek_scalar_offset(callee.range.end);
                return Err(self.fail(&format!("{method_name} takes an i64 count")));
            };
            let (count_value, count_ty) = self.lower_scalar_body_expression(count, slots)?;
            if count_ty != Type::Int(IntTy::I64) {
                self.seek_scalar_offset(count.range.end);
                return Err(self.fail(&format!("{method_name} takes an i64 count")));
            }
            self.seek_scalar_offset(expression.range.end);
            let (line, column) = self.position();
            let bytewise = method_name == "byte_offset";
            return Ok(Some((Expr::PtrOffset(Box::new(operand), Box::new(count_value), bytewise, line, column), ty)));
        }
        // `is_null` is safe (spec/unsafe.md 2.1): it reads
        // nothing, so no `unsafe` gate. `deref` stays gated.
        if method_name == "is_null" {
            if !arguments.is_empty() {
                self.seek_scalar_offset(callee.range.end);
                return Err(self.fail("is_null takes no arguments"));
            }
            self.seek_scalar_offset(expression.range.end);
            return Ok(Some((Expr::PtrIsNull(Box::new(operand)), Type::Bool)));
        }
        if method_name != "deref" {
            // The typed route consumes the name and fails on the
            // token that follows it (the `(`), so the span lands
            // there.
            self.seek_scalar_offset(callee.range.end);
            return Err(self.fail(&format!("pointers have no method '{method_name}'")).with_code("E0702"));
        }
        self.check_pointer_deref(method_offset)?;
        self.seek_scalar_offset(expression.range.end);
        let (line, column) = self.position();
        let pointee = self.tables.ctx.ptr_pointee(id);
        let ty = match pointee {
            Type::String => Type::StrView,
            Type::Vector(id) => Type::VectorRef(id),
            Type::MapOf(id) => Type::MapRef(id),
            other => other,
        };
        Ok(Some((Expr::DerefPtr(Box::new(operand), line, column), ty)))
    }


}

mod chains;
