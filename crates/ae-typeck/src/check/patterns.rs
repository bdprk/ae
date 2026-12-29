//! Type patterns in the subject's concrete layout, then check arm usefulness.
use super::*;
use ThirPattern as P;
use ae_hir::body::{Arm, Pattern, PatternKind};

impl Checker<'_> {
    pub(super) fn check_match(
        &mut self,
        subject: &Expr,
        arms: &[Arm],
        range: &Range<usize>,
    ) -> Result<(ThirExpr, bool), String> {
        let scrutinee = Box::new(self.expr(subject)?);
        let ty = scrutinee.ty;
        if !self.instances.records.variants.contains_key(&ty) {
            return Err("match requires an enum subject".into());
        }
        let mut checked = Vec::new();
        let mut closed = true;
        for arm in arms {
            let first = self.next;
            let pattern = self.pattern(&arm.pattern, ty, true)?;
            if !self.useful(ty, &checked, &pattern) {
                return Err(format!("unreachable match arm at byte {}", arm.span.start));
            }
            let (body, returns) = self.block(&arm.body, &arm.span)?;
            self.locals.retain(|_, v| v.0.0 < first);
            closed &= returns;
            checked.push(ThirArm { pattern, body });
        }
        if self.useful(ty, &checked, &P::Wildcard) {
            return Err(format!("match is not exhaustive at byte {}", range.start));
        }
        Ok((
            ThirExpr {
                ty: self.ctx.intern(if closed { T::Never } else { T::Unit }),
                span: self.span(range)?,
                kind: ThirExprKind::Match {
                    scrutinee,
                    arms: checked,
                },
            },
            closed,
        ))
    }

    fn pattern(&mut self, p: &Pattern, ty: TyId, root: bool) -> Result<P, String> {
        match &p.kind {
            PatternKind::Wildcard => Ok(P::Wildcard),
            PatternKind::Binding(name) => {
                if root {
                    return Err("expected a qualified variant pattern".into());
                }
                let binding = if self.ctx.kind(ty) == T::Str {
                    self.runtime_calls
                        .insert(DefId::runtime("string_view"), "string_view".into());
                    self.ctx.mk_ref(ae_ty::TyMut::Not, ty)
                } else if self.instances.records.layouts.contains_key(&ty) {
                    self.ctx.mk_ref(ae_ty::TyMut::Not, ty)
                } else {
                    ty
                };
                Ok(P::Bind(self.bind(name, binding, false)?, binding))
            }
            PatternKind::Variant {
                owner,
                name,
                name_span,
                payload,
            } => {
                let T::Adt(def, _) = self.ctx.kind(ty) else {
                    return Err("variant pattern requires an enum".into());
                };
                let matches_owner = if self.module.result_alias(owner).is_some() {
                    self.resolve_ty(owner)? == ty
                } else if owner == "Self" {
                    self.self_type == Some(ty)
                } else {
                    self.instances.records.nominal(self.module, owner) == Some(def)
                };
                if !matches_owner {
                    return Err(format!("wrong enum in pattern at byte {}", name_span.start));
                }
                let variants = self
                    .instances
                    .records
                    .variants
                    .get(&ty)
                    .ok_or("variant pattern requires an enum")?;
                let (tag, v) = variants
                    .iter()
                    .enumerate()
                    .find(|(_, v)| v.name == *name)
                    .ok_or_else(|| format!("unknown variant {owner}::{name}"))?;
                if let [only] = v.payload.as_slice()
                    && self.ctx.kind(*only) == T::Unit
                {
                    if payload.is_some() {
                        return Err(format!("{owner}::{name} carries no value"));
                    }
                    return Ok(P::Variant {
                        tag,
                        fields: vec![P::Wildcard],
                    });
                }
                let items = payload.as_deref().unwrap_or_default();
                if payload.is_some() == v.payload.is_empty() || items.len() != v.payload.len() {
                    return Err(format!(
                        "invalid pattern payload for {owner}::{name}, expected {} bindings",
                        v.payload.len()
                    ));
                }
                let fields = items
                    .iter()
                    .zip(v.payload.clone())
                    .map(|(p, t)| self.pattern(p, t, false))
                    .collect::<Result<_, _>>()?;
                Ok(P::Variant { tag, fields })
            }
        }
    }

    // Specialize the matrix on one column at a time. For an open column
    // with missing tags only default rows can cover the missing constructors.
    fn useful(&self, ty: TyId, arms: &[ThirArm], candidate: &P) -> bool {
        let rows: Vec<_> = arms.iter().map(|a| vec![&a.pattern]).collect();
        let mut work = vec![(vec![ty], rows, vec![candidate])];
        while let Some((mut types, rows, mut query)) = work.pop() {
            if rows.is_empty() {
                return true;
            }
            let Some(t) = types.pop() else { continue };
            let head = query.pop().unwrap();
            let variants = self.instances.records.variants.get(&t);
            let tags = match head {
                P::Variant { tag, .. } => *tag..*tag + 1,
                _ => {
                    let count = variants.map_or(0, Vec::len);
                    let seen: std::collections::HashSet<_> = rows
                        .iter()
                        .filter_map(|r| match r.last()? {
                            P::Variant { tag, .. } => Some(*tag),
                            _ => None,
                        })
                        .collect();
                    if count == 0 || seen.len() < count {
                        let defaults = rows
                            .into_iter()
                            .filter_map(|mut r| {
                                (!matches!(r.pop(), Some(P::Variant { .. }))).then_some(r)
                            })
                            .collect();
                        work.push((types, defaults, query));
                        continue;
                    }
                    0..count
                }
            };
            for tag in tags {
                let payload = &variants.unwrap()[tag].payload;
                let mut next = types.clone();
                next.extend(payload);
                let mut q = query.clone();
                specialize(&mut q, head, tag, payload.len());
                let selected = rows
                    .iter()
                    .filter_map(|r| {
                        let mut row = r.clone();
                        let pat = row.pop().unwrap();
                        specialize(&mut row, pat, tag, payload.len()).then_some(row)
                    })
                    .collect();
                work.push((next, selected, q));
            }
        }
        false
    }
}
fn specialize<'a>(row: &mut Vec<&'a P>, pat: &'a P, tag: usize, width: usize) -> bool {
    match pat {
        P::Variant { tag: n, fields } if *n == tag => row.extend(fields),
        P::Variant { .. } => return false,
        _ => row.extend(std::iter::repeat_n(&P::Wildcard, width)),
    }
    true
}
