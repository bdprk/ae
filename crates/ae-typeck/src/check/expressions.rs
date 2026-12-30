use super::*;

impl Checker<'_> {
    pub(super) fn vector_value(
        &mut self,
        item: &Expr,
        expected: Option<TyId>,
    ) -> Result<ThirExpr, String> {
        if expected.is_some_and(|id| self.ctx.kind(id) != T::Str) {
            return self.expr_with_expected(item, expected);
        }
        let value = self.expr(item)?;
        if self.string_view(value.ty)
            || (matches!(value.kind, ThirExprKind::Field { .. })
                && self.ctx.kind(value.ty) == T::Str)
        {
            let span = value.span.clone();
            return Ok(self.copy_text(value, &span));
        }
        if let Some(ty) = expected {
            self.expect(ty, &value)?;
        }
        Ok(value)
    }

    pub(super) fn expr(&mut self, e: &Expr) -> Result<ThirExpr, String> {
        self.expr_with_expected(e, None)
    }
    pub(super) fn expr_with_expected(
        &mut self,
        e: &Expr,
        expected: Option<TyId>,
    ) -> Result<ThirExpr, String> {
        use ThirExprKind as K;
        let span = self.span(&e.span)?;
        let (ty, kind) = match &e.kind {
            V::Int(n) => (
                self.ctx.intern(T::Int(IntTy::I64)),
                K::LiteralInt(*n as i128),
            ),
            V::FloatBits(f) => (
                self.ctx.intern(T::Float(FloatTy::F64)),
                K::LiteralFloat(f64::from_bits(*f)),
            ),
            V::Char(c) => (self.ctx.intern(T::Char), K::LiteralChar(*c)),
            V::Bool(b) => (self.ctx.intern(T::Bool), K::LiteralBool(*b)),
            V::Text(s) => (self.ctx.intern(T::Str), K::LiteralStr(s.clone())),
            V::Unit => (self.ctx.intern(T::Unit), K::Unit),
            V::Name(n) => {
                if let Some(&(slot, t, _)) = self.locals.get(n) {
                    (t, K::Local(slot))
                } else {
                    let (def, t) = self
                        .module
                        .visible
                        .get(n)
                        .and_then(|&def| Some((def, *self.instances.globals.get(&def)?)))
                        .ok_or_else(|| format!("unknown name '{n}'"))?;
                    (t, K::Global(def))
                }
            }
            V::Struct(target, fields) => self.record(target, fields, expected)?,
            V::IterationLength(source) => {
                let value = self.expr(source)?;
                if self.readable_vector_element(value.ty).is_none() {
                    return Err("expected a vector for iteration".into());
                }
                (
                    self.ctx.intern(T::Int(IntTy::I64)),
                    K::Unary {
                        op: ThirUnaryOp::Len,
                        operand: Box::new(value),
                    },
                )
            }
            V::Vector(items) => {
                if items.len() > 65536 {
                    return Err("vector literal exceeds 65536 elements".into());
                }
                let mut element = expected.and_then(|t| self.ctx.vector_element(t));
                let mut args = Vec::with_capacity(items.len());
                for item in items {
                    let value = self.vector_value(item, element)?;
                    element = Some(value.ty);
                    args.push(value);
                }
                let element = element.unwrap_or_else(|| self.ctx.intern(T::Int(IntTy::I64)));
                if matches!(self.ctx.kind(element), T::Ref(..) | T::Unit)
                    || self.instances.records.variants.contains_key(&element)
                {
                    return Err("vector elements must be storable values".into());
                }
                let ty = self.ctx.mk_vector(element);
                (ty, self.runtime_call("vec_new", args, ty, &span))
            }
            V::Array(items) => {
                let values = items
                    .iter()
                    .map(|item| self.expr(item))
                    .collect::<Result<Vec<_>, _>>()?;
                let element = values
                    .first()
                    .ok_or("cannot infer element type of an empty array")?
                    .ty;
                if scalar(self.ctx.kind(element)).is_none() {
                    return Err("fixed array elements must be scalar".into());
                }
                for value in &values[1..] {
                    self.expect(element, value)?;
                }
                (
                    self.ctx.intern(T::Array(element, values.len())),
                    K::Array(values),
                )
            }
            V::Index(base, index) => {
                let base = Box::new(self.expr(base)?);
                let index = Box::new(self.expr(index)?);
                let integer = self.ctx.intern(T::Int(IntTy::I64));
                self.expect(integer, &index)?;
                if let Some(element) = self.readable_vector_element(base.ty) {
                    let element = if scalar(self.ctx.kind(element)).is_some() {
                        element
                    } else if self.ctx.kind(element) == T::Str
                        || self.ctx.vector_element(element).is_some()
                        || self.instances.records.layouts.contains_key(&element)
                    {
                        if !matches!(base.kind, K::Local(_) | K::Field { .. } | K::Deref(_))
                            && !matches!(self.ctx.kind(base.ty), T::Ref(..))
                        {
                            return Err("an element view needs a named vector owner".into());
                        }
                        self.ctx.mk_ref(ae_ty::TyMut::Not, element)
                    } else {
                        return Err("unsupported vector element view".into());
                    };
                    (
                        element,
                        self.runtime_call("vec_index", vec![*base, *index], element, &span),
                    )
                } else if let T::Array(element, _) = self.ctx.kind(base.ty) {
                    (element, K::Index { base, index })
                } else {
                    return Err("indexing requires an array or vector".into());
                }
            }
            V::Borrow(mutable, target) => {
                let mode = if *mutable {
                    ae_ty::TyMut::Mut
                } else {
                    ae_ty::TyMut::Not
                };
                let target = self.expr(target)?;
                let value = self.borrow(target, mode)?;
                (value.ty, value.kind)
            }
            V::Qualified(ty, name) => self.variant(ty, name, None, expected)?.ok_or_else(|| {
                format!("unknown variant {ty}::{name} or missing associated function call")
            })?,
            V::Field(v, n) => {
                let value = self.expr(v)?;
                let base = Box::new(self.deref(value));
                let layout = self
                    .instances
                    .records
                    .layouts
                    .get(&base.ty)
                    .ok_or("field access requires a struct")?;
                let (i, (_, ty)) = layout
                    .fields
                    .iter()
                    .enumerate()
                    .find(|(_, f)| f.0 == *n)
                    .ok_or_else(|| format!("unknown field {n}"))?;
                (
                    *ty,
                    K::Field {
                        base,
                        field: i as u32,
                    },
                )
            }
            V::Specialize(name, types) => {
                if self.locals.contains_key(name) {
                    return Err(format!("local '{name}' is not generic"));
                }
                if !self.module.visible.contains_key(name) {
                    return Err(format!("unknown name '{name}'"));
                }
                let types = types
                    .iter()
                    .map(|t| self.resolve_ty(t))
                    .collect::<Result<Vec<_>, _>>()?;
                let (def, ty) = self
                    .instances
                    .explicit(&mut self.ctx, self.module, name, types)?;
                (ty, K::Global(def))
            }
            V::Cast(base, name) => {
                let expr = self.expr(base)?;
                let target = named(&mut self.ctx, name)?;
                let from = self.ctx.kind(expr.ty);
                let to = self.ctx.kind(target);
                if !scalar(from)
                    .zip(scalar(to))
                    .is_some_and(|(a, b)| op::valid_scalar_cast(a, b))
                {
                    return Err(format!("invalid scalar cast from {from:?} to {name}"));
                }
                let literal = match &base.kind {
                    V::Int(n) => Some(i128::from(*n)),
                    V::Unary(O::Minus, operand) => match operand.kind {
                        V::Int(n) => Some(-i128::from(n)),
                        _ => None,
                    },
                    _ => None,
                };
                if let (T::Int(int), Some(value)) = (to, literal)
                    && !int.contains(value)
                {
                    let (min, max) = int.range();
                    return Err(format!(
                        "integer literal {value} is out of range for '{name}' ({min}..={max})"
                    ));
                }
                (
                    target,
                    K::Cast {
                        expr: Box::new(expr),
                        target,
                    },
                )
            }
            V::Unary(o, v) => {
                let operand = Box::new(self.expr(v)?);
                let result =
                    op::prefix(o, scalar(self.ctx.kind(operand.ty))).map_err(|e| e.message())?;
                let op = match o {
                    O::Minus => ThirUnaryOp::Neg,
                    O::Bang => ThirUnaryOp::Not,
                    _ => return Err("invalid prefix".into()),
                };
                (self.ctx.intern(kind(result)), K::Unary { op, operand })
            }
            V::Binary(o, a, b) => {
                let lhs = Box::new(self.expr(a)?);
                let rhs = Box::new(self.expr(b)?);
                if self.string_like(lhs.ty) && self.string_like(rhs.ty) {
                    let (name, ty) = match o {
                        O::Plus => ("str_concat", self.ctx.intern(T::Str)),
                        O::EqEq => ("str_eq", self.ctx.intern(T::Bool)),
                        O::NotEq => ("str_ne", self.ctx.intern(T::Bool)),
                        _ => return Err("invalid string operator".into()),
                    };
                    let mut args = vec![*lhs, *rhs];
                    if name == "str_concat" {
                        for arg in &mut args {
                            if matches!(arg.kind, K::Field { .. }) {
                                *arg = self.as_string_view(arg.clone());
                            }
                        }
                    }
                    (ty, self.runtime_call(name, args, ty, &span))
                } else {
                    let result = op::infix(
                        o,
                        scalar(self.ctx.kind(lhs.ty)),
                        scalar(self.ctx.kind(rhs.ty)),
                    )
                    .map_err(|e| e.message())?;
                    (
                        self.ctx.intern(kind(result)),
                        K::Binary {
                            op: binary(*o)?,
                            lhs,
                            rhs,
                        },
                    )
                }
            }
            V::Call(f, values) => self.call(f, values, expected, &span)?,
        };
        let value = ThirExpr { ty, span, kind };
        if let Some(ty) = expected {
            if self.string_view(ty) && self.ctx.kind(value.ty) == T::Str {
                return Ok(self.as_string_view(value));
            }
            self.expect(ty, &value)?;
        }
        Ok(value)
    }
}
