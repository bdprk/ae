//! Place capabilities for struct references, including method auto-borrows.
use super::{Checker, T, ThirExpr, ThirExprKind as K};
use ae_ty::{TyId, TyMut};

pub(super) fn parameter(text: &str) -> (Option<TyMut>, &str) {
    let Some(rest) = text.trim().strip_prefix('&') else {
        return (None, text);
    };
    let rest = rest.trim_start();
    if let Some(inner) = rest
        .strip_prefix("mut")
        .filter(|s| s.starts_with(char::is_whitespace))
    {
        (Some(TyMut::Mut), inner.trim_start())
    } else {
        (Some(TyMut::Not), rest)
    }
}

impl Checker<'_> {
    pub(super) fn string_view(&self, ty: TyId) -> bool {
        matches!(self.ctx.kind(ty), T::Ref(TyMut::Not, inner) if self.ctx.kind(inner) == T::Str)
    }

    pub(super) fn readable_vector_element(&self, ty: TyId) -> Option<TyId> {
        let base = match self.ctx.kind(ty) {
            T::Ref(TyMut::Not, inner) => inner,
            _ => ty,
        };
        self.ctx.vector_element(base)
    }

    pub(super) fn string_like(&self, ty: TyId) -> bool {
        self.ctx.kind(ty) == T::Str || self.string_view(ty)
    }

    pub(super) fn as_string_view(&mut self, value: ThirExpr) -> ThirExpr {
        if self.string_view(value.ty) {
            return value;
        }
        let ty = self.ctx.mk_ref(TyMut::Not, value.ty);
        let span = value.span.clone();
        let kind = self.runtime_call("string_view", vec![value], ty, &span);
        ThirExpr { ty, span, kind }
    }

    pub(super) fn deref(&self, value: ThirExpr) -> ThirExpr {
        if let T::Ref(_, ty) = self.ctx.kind(value.ty) {
            ThirExpr {
                ty,
                span: value.span.clone(),
                kind: K::Deref(Box::new(value)),
            }
        } else {
            value
        }
    }

    pub(super) fn writable(&self, mut value: &ThirExpr) -> bool {
        loop {
            match &value.kind {
                K::Field { base, .. } | K::Index { base, .. } => value = base,
                K::Deref(reference) => {
                    return matches!(self.ctx.kind(reference.ty), T::Ref(TyMut::Mut, _));
                }
                K::Local(slot) => {
                    return self
                        .locals
                        .values()
                        .any(|(id, _, mutable)| id == slot && *mutable);
                }
                _ => return false,
            }
        }
    }

    pub(super) fn borrow(&mut self, target: ThirExpr, mode: TyMut) -> Result<ThirExpr, String> {
        if mode == TyMut::Not && self.string_like(target.ty) {
            return Ok(self.as_string_view(target));
        }
        let target = self.deref(target);
        if !self.instances.records.layouts.contains_key(&target.ty)
            && !(mode == TyMut::Not && self.ctx.vector_element(target.ty).is_some())
        {
            return Err("expected a struct place".into());
        }
        if mode == TyMut::Mut && !self.writable(&target) {
            return Err("borrow target is not mutable".into());
        }
        Ok(ThirExpr {
            ty: self.ctx.mk_ref(mode, target.ty),
            span: target.span.clone(),
            kind: K::Borrow {
                mutability: mode,
                target: Box::new(target),
            },
        })
    }

    pub(super) fn receiver(&mut self, value: ThirExpr, expected: TyId) -> Result<ThirExpr, String> {
        let value = match self.ctx.kind(expected) {
            T::Ref(mode, _) => self.borrow(value, mode)?,
            _ => value,
        };
        self.expect(expected, &value)?;
        Ok(value)
    }
}
