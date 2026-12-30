use super::{Checker, Expr, IntTy, Span, T, ThirExpr, ThirStmt, TyId, V};
use crate::thir::ThirExprKind as K;

impl Checker<'_> {
    pub(super) fn runtime_call(
        &mut self,
        name: &'static str,
        args: Vec<ThirExpr>,
        result: TyId,
        span: &Span,
    ) -> K {
        let sig = self
            .ctx
            .intern_sig(args.iter().map(|v| v.ty).collect(), result);
        let id = ae_ty::DefId::runtime(name);
        self.runtime_calls
            .entry(id)
            .or_insert_with(|| name.to_owned());
        let callee = Box::new(ThirExpr {
            ty: self.ctx.intern(T::FnPtr(sig)),
            span: span.clone(),
            kind: K::Global(id),
        });
        K::Call { callee, args }
    }

    pub(super) fn copy_text(&mut self, value: ThirExpr, span: &Span) -> ThirExpr {
        let view = self.as_string_view(value);
        let ty = self.ctx.intern(T::Str);
        let empty = ThirExpr {
            ty,
            span: span.clone(),
            kind: K::LiteralStr(String::new()),
        };
        ThirExpr {
            ty,
            span: span.clone(),
            kind: self.runtime_call("str_concat", vec![view, empty], ty, span),
        }
    }

    // These builtins only read their inputs. The result is a fresh value,
    // unlike slice_view, which keeps a loan on a particular place.
    fn text_builtin(
        &mut self,
        name: &str,
        values: &[Expr],
        span: &Span,
    ) -> Result<Option<(TyId, K)>, String> {
        enum Output {
            Plain(T),
            Vector(T),
            Fallible(T),
        }
        use Output::*;
        let int = T::Int(IntTy::I64);
        let (op, strings, indices, result) = match name {
            "contains" => ("contains", 2, 0, Plain(T::Bool)),
            "starts_with" => ("starts_with", 2, 0, Plain(T::Bool)),
            "ends_with" => ("ends_with", 2, 0, Plain(T::Bool)),
            "trim" => ("trim", 1, 0, Plain(T::Str)),
            "replace" => ("replace", 3, 0, Plain(T::Str)),
            "repeat" => ("repeat", 1, 1, Plain(T::Str)),
            "slice" => ("slice", 1, 2, Plain(T::Str)),
            "utf8_len" => ("utf8_len", 1, 0, Plain(int)),
            "utf8_prefix" => ("utf8_prefix", 1, 1, Plain(T::Str)),
            "split" => ("split", 2, 0, Vector(T::Str)),
            "lines" => ("lines", 1, 0, Vector(T::Str)),
            "bytes" => ("bytes", 1, 0, Vector(int)),
            "parse_int" => ("parse_int", 1, 0, Fallible(int)),
            "parse_f64" => ("parse_f64", 1, 0, Plain(T::Float(ae_ty::FloatTy::F64))),
            "find" => ("find", 2, 0, Fallible(int)),
            "count_lines_with" => ("count_lines_with", 2, 0, Plain(int)),
            "path_join" => ("path_join", 2, 0, Plain(T::Str)),
            "path_name" => ("path_name", 1, 0, Plain(T::Str)),
            "path_parent" => ("path_parent", 1, 0, Plain(T::Str)),
            "path_is_dir" => ("path_is_dir", 1, 0, Plain(T::Bool)),
            "path_exists" => ("path_exists", 1, 0, Plain(T::Bool)),
            "try_read_file" => ("read_file", 1, 0, Fallible(T::Str)),
            "try_read_link" => ("read_link", 1, 0, Fallible(T::Str)),
            "try_real_path" => ("real_path", 1, 0, Fallible(T::Str)),
            "try_write_file" => ("write_file", 2, 0, Fallible(int)),
            "try_append_file" => ("append_file", 2, 0, Fallible(int)),
            "env" => ("env", 1, 0, Fallible(T::Str)),
            "cwd" => ("cwd", 0, 0, Fallible(T::Str)),
            "write_stdout" => ("write_stdout", 1, 0, Plain(int)),
            "write_stderr" => ("write_stderr", 1, 0, Plain(int)),
            _ => return Ok(None),
        };
        if values.len() != strings + indices {
            return Err(format!("{name} expects {} arguments", strings + indices));
        }
        let mut args = Vec::with_capacity(values.len());
        for (i, input) in values.iter().enumerate() {
            let value = self.expr(input)?;
            if i < strings {
                if !self.string_like(value.ty) {
                    return Err(format!(
                        "{name} expects a string or string view at argument {}",
                        i + 1
                    ));
                }
                args.push(self.as_string_view(value));
            } else {
                if self.ctx.kind(value.ty) != T::Int(IntTy::I64) {
                    return Err(format!("{name} expects i64 at argument {}", i + 1));
                }
                args.push(value);
            }
        }
        let ty = match result {
            Plain(kind) => self.ctx.intern(kind),
            Vector(kind) => {
                let element = self.ctx.intern(kind);
                self.ctx.mk_vector(element)
            }
            Fallible(kind) => {
                let success = self.ctx.intern(kind);
                self.instances
                    .records
                    .builtin_result(&mut self.ctx, success)?
            }
        };
        Ok(Some((ty, self.runtime_call(op, args, ty, span))))
    }

    // The receiver is checked once, before arguments. Backends see an
    // ordinary direct call and apply their existing move and drop rules.
    fn method_call(
        &mut self,
        target: TyId,
        name: &str,
        receiver: Option<ThirExpr>,
        values: &[Expr],
        span: &std::ops::Range<usize>,
    ) -> Result<(TyId, K), String> {
        let inherent = match self.ctx.kind(target) {
            T::Adt(owner, list) => self
                .instances
                .methods
                .get(&owner)
                .and_then(|methods| methods.get(name))
                .map(|&m| (m, list)),
            _ => None,
        };
        // A constraint identifies the intended trait even if the concrete
        // type also implements another trait with the same method name.
        let (def, ty) = if receiver.is_some()
            && let Some((function, types)) = &self.dispatch
            && let Some(def) = self.instances.traits.bound_method(*function, types, name)?
        {
            (def, self.instances.globals[&def])
        } else if let Some((method, list)) = inherent {
            let takes_self = method.params.first().is_some_and(|p| p.0 == "self");
            if takes_self != receiver.is_some() {
                return Err(format!("wrong receiver for {name}"));
            }
            if method.type_params.is_empty() {
                (method.def, self.instances.globals[&method.def])
            } else {
                let types = self.ctx.list(list).to_vec();
                self.instances.specialize(&mut self.ctx, method, types)?
            }
        } else if receiver.is_some()
            && let Some(def) = self.instances.traits.concrete(self.module, target, name)?
        {
            (def, self.instances.globals[&def])
        } else {
            return Err(format!("unknown method {name}"));
        };
        let T::FnPtr(sig) = self.ctx.kind(ty) else {
            return Err("expected method signature".into());
        };
        let sig = self.ctx.sig(sig).clone();
        let params = self.ctx.list(sig.params).to_vec();
        if params.len() != values.len() + usize::from(receiver.is_some()) {
            return Err(format!("wrong argument count for {name}"));
        }
        let callee = Box::new(ThirExpr {
            ty,
            kind: K::Global(def),
            span: self.span(span)?,
        });
        let mut args = Vec::with_capacity(params.len());
        if let Some(value) = receiver {
            args.push(self.receiver(value, params[0])?);
        }
        for (expr, &ty) in values.iter().zip(&params[args.len()..]) {
            args.push(self.expr_with_expected(expr, Some(ty))?);
        }
        Ok((sig.ret, K::Call { callee, args }))
    }

    // Removal returns the displaced element to MIR so it can be dropped at
    // the statement boundary. The source language only exposes the effect.
    pub(super) fn vector_edit(&mut self, expr: &Expr) -> Result<Option<ThirExpr>, String> {
        let V::Call(callee, inputs) = &expr.kind else {
            return Ok(None);
        };
        let V::Name(name) = &callee.kind else {
            return Ok(None);
        };
        if self.locals.contains_key(name) || self.module.visible.contains_key(name) {
            return Ok(None);
        }
        let (op, indexed, adds) = match name.as_str() {
            "push" => ("vec_push", false, true),
            "pop" => ("vec_pop", false, false),
            "reverse" => ("reverse", false, false),
            "sort" => ("sort", false, false),
            "insert" => ("vec_insert", true, true),
            "remove_at" => ("vec_remove_at", true, false),
            _ => return Ok(None),
        };
        let arity = 1 + usize::from(indexed) + usize::from(adds);
        if inputs.len() != arity {
            return Err(format!("{name} expects {arity} arguments"));
        }
        let target = self.expr(&inputs[0])?;
        let element = self
            .ctx
            .vector_element(target.ty)
            .ok_or_else(|| format!("{name} expects a vector"))?;
        if !self.writable(&target) {
            return Err(format!("{name} requires a mutable vector"));
        }
        if op == "sort"
            && !matches!(
                self.ctx.kind(element),
                T::Int(IntTy::I64) | T::Float(ae_ty::FloatTy::F64) | T::Str
            )
        {
            return Err("sort requires i64, f64 or string elements".into());
        }
        let mut args = vec![target];
        if indexed {
            let index = self.ctx.intern(T::Int(IntTy::I64));
            args.push(self.expr_with_expected(&inputs[1], Some(index))?);
        }
        let ty = if matches!(op, "sort" | "reverse") {
            self.ctx.intern(T::Unit)
        } else if adds {
            args.push(self.vector_value(&inputs[arity - 1], Some(element))?);
            self.ctx.intern(T::Unit)
        } else {
            element
        };
        let span = self.span(&expr.span)?;
        let kind = self.runtime_call(op, args, ty, &span);
        Ok(Some(ThirExpr { ty, span, kind }))
    }

    pub(super) fn call(
        &mut self,
        f: &Expr,
        values: &[Expr],
        expected: Option<TyId>,
        span: &Span,
    ) -> Result<(TyId, K), String> {
        match &f.kind {
            V::Field(base, name) => {
                let receiver = self.expr(base)?;
                let target = match self.ctx.kind(receiver.ty) {
                    T::Ref(_, inner) => inner,
                    _ => receiver.ty,
                };
                return self.method_call(target, name, Some(receiver), values, &f.span);
            }
            V::Qualified(ty, name) => {
                if let Some(value) = self.variant(ty, name, Some(values), expected)? {
                    return Ok(value);
                }
                let target = self.resolve_ty(ty)?;
                return self.method_call(target, name, None, values, &f.span);
            }
            _ => {}
        }
        if let V::Name(name) = &f.kind
            && !self.locals.contains_key(name)
            && !self.module.visible.contains_key(name)
            && let Some(call) = self.text_builtin(name, values, span)?
        {
            return Ok(call);
        }
        if let V::Name(name) = &f.kind
            && name == "to_string"
            && !self.locals.contains_key(name)
            && !self.module.visible.contains_key(name)
        {
            let [arg] = values else {
                return Err("to_string expects one argument".into());
            };
            let value = self.expr(arg)?;
            if self.string_like(value.ty) {
                let owned = self.copy_text(value, span);
                return Ok((owned.ty, owned.kind));
            }
            let intrinsic = match self.ctx.kind(value.ty) {
                T::Int(_) | T::Bool | T::Char => "to_string",
                T::Float(_) => "float_to_string",
                _ => return Err("to_string expects a scalar".into()),
            };
            let ty = self.ctx.intern(T::Str);
            return Ok((ty, self.runtime_call(intrinsic, vec![value], ty, span)));
        }
        if let V::Name(name) = &f.kind
            && name == "slice_view"
            && !self.locals.contains_key(name)
            && !self.module.visible.contains_key(name)
        {
            let [base, start, end] = values else {
                return Err("slice_view expects three arguments".into());
            };
            let string = self.ctx.intern(T::Str);
            let index = self.ctx.intern(T::Int(IntTy::I64));
            let base = self.expr_with_expected(base, Some(string))?;
            if !matches!(base.kind, K::Local(_))
                && !matches!(&base.kind, K::Field { base, .. } if matches!(base.kind, K::Local(_)))
            {
                return Err(
                    "slice_view requires a string variable or a direct field of a struct variable"
                        .into(),
                );
            }
            let start = self.expr_with_expected(start, Some(index))?;
            let end = self.expr_with_expected(end, Some(index))?;
            let ty = self.ctx.mk_ref(ae_ty::TyMut::Not, string);
            return Ok((
                ty,
                self.runtime_call("slice_view", vec![base, start, end], ty, span),
            ));
        }
        if let V::Name(name) = &f.kind
            && name == "len"
            && !self.locals.contains_key(name)
            && !self.module.visible.contains_key(name)
        {
            let [array] = values else {
                return Err("len expects one argument".into());
            };
            let array = self.expr(array)?;
            if self.string_like(array.ty) || self.readable_vector_element(array.ty).is_some() {
                let ty = self.ctx.intern(T::Int(IntTy::I64));
                return Ok((
                    ty,
                    K::Unary {
                        op: crate::thir::ThirUnaryOp::Len,
                        operand: Box::new(array),
                    },
                ));
            }
            let T::Array(_, length) = self.ctx.kind(array.ty) else {
                return Err("len expects a fixed array, string or string view".into());
            };
            let ty = self.ctx.intern(T::Int(IntTy::I64));
            // The size is static, but the operand may contain calls.
            let result = ThirExpr {
                ty,
                span: span.clone(),
                kind: K::LiteralInt(length as i128),
            };
            return Ok((
                ty,
                K::Block {
                    stmts: vec![ThirStmt::Expr(array)],
                    tail: Some(Box::new(result)),
                },
            ));
        }

        let (callee, args) = if let V::Name(name) = &f.kind
            && !self.locals.contains_key(name)
            && let Some(template) = self.instances.template(self.module, name)
        {
            if template.params.len() != values.len() {
                return Err(format!("wrong argument count for {name}"));
            }
            let mut inferred = std::collections::HashMap::new();
            if let Some(result) = expected {
                self.instances.records.collect_types(
                    &self.ctx,
                    template.def,
                    &template.result,
                    result,
                    &template.type_params,
                    &mut inferred,
                )?;
            }
            let args = template
                .params
                .iter()
                .zip(values)
                .map(|(p, v)| {
                    self.check_argument(v, template.def, &p.1, &template.type_params, &mut inferred)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let types = template
                .type_params
                .iter()
                .map(|p| {
                    inferred
                        .get(p)
                        .copied()
                        .ok_or_else(|| format!("cannot infer {p} for {name}"))
                })
                .collect::<Result<_, _>>()?;
            let (def, ty) = self
                .instances
                .explicit(&mut self.ctx, self.module, name, types)?;
            let callee = ThirExpr {
                ty,
                kind: K::Global(def),
                span: self.span(&f.span)?,
            };
            (callee, Some(args))
        } else if let V::Name(name) = &f.kind
            && !self.locals.contains_key(name)
            && !self.module.visible.contains_key(name)
            && let Some((function, types)) = &self.dispatch
            && let Some(def) = self.instances.traits.bound_method(*function, types, name)?
        {
            (
                ThirExpr {
                    ty: self.instances.globals[&def],
                    kind: K::Global(def),
                    span: self.span(&f.span)?,
                },
                None,
            )
        } else {
            (self.expr(f)?, None)
        };
        let T::FnPtr(id) = self.ctx.kind(callee.ty) else {
            return Err("expected callable".into());
        };
        let sig = self.ctx.sig(id).clone();
        let params = self.ctx.list(sig.params).to_vec();
        if params.len() != values.len() {
            return Err("wrong argument count".into());
        }
        let args = if let Some(args) = args {
            for (&t, v) in params.iter().zip(&args) {
                self.expect(t, v)?;
            }
            args
        } else {
            values
                .iter()
                .zip(params)
                .map(|(v, t)| self.expr_with_expected(v, Some(t)))
                .collect::<Result<_, _>>()?
        };
        Ok((
            sig.ret,
            K::Call {
                callee: Box::new(callee),
                args,
            },
        ))
    }
}
