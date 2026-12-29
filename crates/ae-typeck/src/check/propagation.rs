//! Prelude sum types share the same layouts and constructors as user enums.
use super::*;
use ae_hir::body::{OwnedEnum, Variant};

pub(super) fn prelude(next: &mut u32) -> Result<Vec<OwnedEnum>, String> {
    let mut defs = vec![];
    for (name, ok, err) in [("Option", "Some", "None"), ("Result", "Ok", "Err")] {
        if *next >= 0x8000_0000 {
            return Err("definition limit exceeded".into());
        }
        let def = DefId(*next);
        *next += 1;
        let mut params = vec!["T".to_string()];
        let mut error = vec![];
        if name == "Result" {
            params.push("E".into());
            error.push("E".into());
        }
        defs.push(OwnedEnum {
            def,
            name: name.into(),
            type_params: params,
            variants: vec![
                Variant {
                    name: ok.into(),
                    payload: vec!["T".into()],
                    span: 0..0,
                },
                Variant {
                    name: err.into(),
                    payload: error,
                    span: 0..0,
                },
            ],
        });
    }
    Ok(defs)
}

fn shape(variants: &[ThirVariant]) -> Option<(Option<TyId>, Option<TyId>)> {
    let [ok, err] = variants else { return None };
    match (
        ok.name.as_str(),
        err.name.as_str(),
        ok.payload.as_slice(),
        err.payload.as_slice(),
    ) {
        ("Some", "None", [t], []) => Some((Some(*t), None)),
        ("Ok", "Err", items, [e]) if items.len() <= 1 => Some((items.first().copied(), Some(*e))),
        _ => None,
    }
}

impl Checker<'_> {
    pub(super) fn propagate(
        &mut self,
        binding: Option<&(String, bool, Option<String>)>,
        expr: &Expr,
    ) -> Result<ThirStmt, String> {
        if self.in_defer {
            return Err("cannot propagate from a defer block".into());
        }
        let value = self.expr(expr)?;
        let layouts = &self.instances.records.variants;
        let (ok, err) = layouts
            .get(&value.ty)
            .and_then(|v| shape(v))
            .ok_or("'?' requires a result or option value")?;
        let (target_ok, target_err) = layouts
            .get(&self.result)
            .and_then(|v| shape(v))
            .ok_or("'?' requires a result or option return type")?;
        if ok != target_ok
            || err.is_some() != target_err.is_some()
            || err.is_none() && value.ty != self.result
        {
            return Err("incompatible propagation return type".into());
        }
        let T::Adt(def, _) = self.ctx.kind(self.result) else {
            return Err("expected enum return type".into());
        };
        let span = value.span.clone();
        let mut fields = vec![];
        let error = if let (Some(src), Some(dst)) = (err, target_err) {
            let local = ThirLocal(self.next);
            self.next += 1;
            let arg = ThirExpr {
                ty: src,
                span: span.clone(),
                kind: ThirExprKind::Local(local),
            };
            fields.push(if src == dst {
                arg
            } else {
                self.convert_error(arg, dst)?
            });
            Some((local, src))
        } else {
            None
        };
        let failure = ThirExpr {
            ty: self.result,
            span,
            kind: ThirExprKind::Aggregate {
                def,
                variant: Some(1),
                fields,
            },
        };
        let success = if let Some((name, mutable, annotation)) = binding {
            let ty = ok
                .filter(|&t| self.ctx.kind(t) != T::Unit)
                .ok_or("propagation binding requires a value")?;
            if let Some(text) = annotation
                && self.resolve_ty(text)? != ty
            {
                return Err("propagation binding type mismatch".into());
            }
            Some((self.bind(name, ty, *mutable)?, ty))
        } else {
            None
        };
        Ok(ThirStmt::Propagate {
            value,
            success,
            error,
            failure,
        })
    }

    fn convert_error(&mut self, arg: ThirExpr, target: TyId) -> Result<ThirExpr, String> {
        let msg = "cannot convert propagated error type";
        let T::Adt(owner, list) = self.ctx.kind(target) else {
            return Err(msg.into());
        };
        let Some(&method) = self
            .instances
            .methods
            .get(&owner)
            .and_then(|m| m.get("from"))
        else {
            if self.ctx.kind(arg.ty) == T::Str
                && self
                    .instances
                    .records
                    .defs
                    .get(&owner)
                    .is_some_and(|d| d.name == "ErrorContext")
                && let Some(layout) = self.instances.records.layouts.get(&target)
                && let [(code, number), (message, text), (context, label)] =
                    layout.fields.as_slice()
                && code == "code"
                && message == "message"
                && context == "context"
                && self.ctx.kind(*number) == T::Int(IntTy::I64)
                && *text == arg.ty
                && *label == arg.ty
            {
                let span = arg.span.clone();
                let fields = vec![
                    ThirExpr {
                        ty: *number,
                        span: span.clone(),
                        kind: ThirExprKind::LiteralInt(0),
                    },
                    arg,
                    ThirExpr {
                        ty: *label,
                        span: span.clone(),
                        kind: ThirExprKind::LiteralStr(self.function_name.into()),
                    },
                ];
                return Ok(ThirExpr {
                    ty: target,
                    span,
                    kind: ThirExprKind::Aggregate {
                        def: owner,
                        variant: None,
                        fields,
                    },
                });
            }
            return Err(msg.into());
        };
        if method.params.first().is_some_and(|p| p.0 == "self") {
            return Err(msg.into());
        }
        let (def, ty) = if method.type_params.is_empty() {
            (method.def, self.instances.globals[&method.def])
        } else {
            let args = self.ctx.list(list).to_vec();
            self.instances.specialize(&mut self.ctx, method, args)?
        };
        let T::FnPtr(sig) = self.ctx.kind(ty) else {
            return Err(msg.into());
        };
        let sig = self.ctx.sig(sig);
        if sig.ret != target || self.ctx.list(sig.params) != [arg.ty] {
            return Err(msg.into());
        }
        let span = arg.span.clone();
        let callee = Box::new(ThirExpr {
            ty,
            span: span.clone(),
            kind: ThirExprKind::Global(def),
        });
        Ok(ThirExpr {
            ty: target,
            span,
            kind: ThirExprKind::Call {
                callee,
                args: vec![arg],
            },
        })
    }
}
