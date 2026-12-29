//! Resolve a qualified variant before considering associated methods.
use super::*;

impl Checker<'_> {
    pub(super) fn variant(
        &mut self,
        owner: &str,
        name: &str,
        values: Option<&[Expr]>,
        expected: Option<TyId>,
    ) -> Result<Option<(TyId, ThirExprKind)>, String> {
        let (base, explicit) = records::application(owner)?;
        let self_ty = if self.module.result_alias(base).is_some() {
            Some(self.resolve_ty(owner)?)
        } else {
            (base == "Self").then_some(self.self_type).flatten()
        };
        let def = match self_ty.map(|ty| self.ctx.kind(ty)) {
            Some(T::Adt(def, _)) => def,
            _ => match self.instances.records.nominal(self.module, base) {
                Some(def) => def,
                None => return Ok(None),
            },
        };
        let Some(&decl) = self.instances.records.enums.get(&def) else {
            return Ok(None);
        };
        let Some((tag, v)) = decl
            .variants
            .iter()
            .enumerate()
            .find(|(_, v)| v.name == name)
        else {
            return Ok(None);
        };
        if values.is_some() == v.payload.is_empty()
            || values.unwrap_or_default().len() != v.payload.len()
        {
            return Err(format!(
                "invalid payload for {base}::{name}, expected {} fields",
                v.payload.len()
            ));
        }
        let mut inferred = HashMap::new();
        if !explicit.is_empty() {
            if self_ty.is_some() || explicit.len() != decl.type_params.len() {
                return Err(format!("wrong type argument count for {base}"));
            }
            for (p, arg) in decl.type_params.iter().zip(explicit) {
                inferred.insert(p.clone(), self.resolve_ty(arg)?);
            }
        } else if let Some(ty) = self_ty.or(expected)
            && let T::Adt(id, list) = self.ctx.kind(ty)
            && id == def
        {
            inferred.extend(
                decl.type_params
                    .iter()
                    .cloned()
                    .zip(self.ctx.list(list).iter().copied()),
            );
        }
        let mut fields = vec![];
        for (expr, pattern) in values.unwrap_or_default().iter().zip(&v.payload) {
            fields.push(self.check_argument(
                expr,
                def,
                pattern,
                &decl.type_params,
                &mut inferred,
            )?);
        }
        let args = decl
            .type_params
            .iter()
            .map(|p| {
                inferred
                    .get(p)
                    .copied()
                    .ok_or_else(|| format!("cannot infer {p} for {base}"))
            })
            .collect::<Result<_, _>>()?;
        let ty = self
            .instances
            .records
            .instantiate(&mut self.ctx, def, args)?;
        for (&target, value) in self.instances.records.variants[&ty][tag]
            .payload
            .iter()
            .zip(&fields)
        {
            self.expect(target, value)?;
        }
        Ok(Some((
            ty,
            ThirExprKind::Aggregate {
                def,
                variant: Some(tag as u32),
                fields,
            },
        )))
    }
}
