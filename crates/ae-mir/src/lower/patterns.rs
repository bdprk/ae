//! Ordered match tests. Only read payloads after all enclosing tags match.
use super::*;
use crate::ProjectionElem as Proj;
use ae_ty::thir::{ThirArm, ThirPattern as P};

impl<'a> Lower<'a> {
    pub(super) fn check_subject(&self, place: &Place) -> Result<(), String> {
        if self.subjects.iter().any(|s| {
            s.local == place.local
                && (s.projection.starts_with(&place.projection)
                    || place.projection.starts_with(&s.projection))
        }) {
            return Err("cannot move or modify a borrowed match subject".into());
        }
        Ok(())
    }
    pub(super) fn match_arms(
        &mut self,
        subject: &'a Expr,
        arms: &'a [ThirArm],
    ) -> Result<bool, String> {
        let mark = self.cleanups.len();
        let Operand::Copy(root) = self.operand(subject)? else {
            return Err("expected enum place".into());
        };
        self.subjects.push(root.clone());
        let mut join = None;
        for arm in arms {
            let span = &arm.body.span;
            let mut failure = None;
            let mut pending = vec![(&arm.pattern, root.clone())];
            let mut bindings = vec![];
            while let Some((pat, place)) = pending.pop() {
                match pat {
                    P::Wildcard => (),
                    P::Bind(slot, ty) => bindings.push((*slot, *ty, place)),
                    P::Variant { tag, fields } => {
                        let id = LocalId(self.body.locals.len() as u32);
                        self.body.locals.push(
                            LocalDecl::new(
                                TyKind::Int(ae_ty::IntTy::I64),
                                Mutability::Mut,
                                LocalKind::Temp,
                            )
                            .with_span(span.clone()),
                        );
                        self.assign(id, Rvalue::Discriminant(place.clone()), span);
                        let fail = *failure.get_or_insert_with(|| self.new_block());
                        let pass = self.new_block();
                        self.end(
                            End::SwitchInt {
                                discr: Operand::Copy(Place::from_local(id)),
                                targets: SwitchTargets::new(vec![(*tag as u128, pass)], fail),
                            },
                            span,
                        );
                        self.current = pass;
                        for (i, field) in fields.iter().enumerate().rev() {
                            pending.push((
                                field,
                                place
                                    .clone()
                                    .project(Proj::Downcast(*tag))
                                    .project(Proj::Field(i)),
                            ));
                        }
                    }
                }
            }
            for (slot, ty, place) in bindings {
                self.bind_payload(slot, ty, place, span)?;
            }
            if !self.block(&arm.body)? {
                let target = *join.get_or_insert_with(|| self.new_block());
                self.end(End::Goto { target }, span);
            }
            if let Some(fail) = failure {
                self.current = fail;
            }
        }
        if !matches!(arms.last().map(|a| &a.pattern), Some(P::Wildcard)) {
            self.end(End::Unreachable, &subject.span);
        }
        self.subjects.pop();
        if let Some(target) = join {
            self.current = target;
            self.release_from(mark, &subject.span)?;
        }
        self.cleanups.truncate(mark);
        Ok(join.is_none())
    }
    fn bind_payload(
        &mut self,
        slot: ThirLocal,
        ty: TyId,
        place: Place,
        span: &Span,
    ) -> Result<(), String> {
        // Bindings alias the subject or copy scalars. Never schedule a second drop.
        let kind = concrete(self.program, ty)?;
        let id = LocalId(self.body.locals.len() as u32);
        self.body
            .locals
            .push(LocalDecl::new(kind, Mutability::Mut, LocalKind::Var).with_span(span.clone()));
        self.slots.insert(slot, id);
        match kind {
            TyKind::StrView => {
                let next = self.new_block();
                self.end(
                    End::Call {
                        func: Operand::Constant(Constant::new(
                            TyKind::Fn(0),
                            ConstValue::FnDef(ae_ty::DefId::runtime("string_view")),
                        )),
                        args: vec![Operand::Copy(place)],
                        destination: Place::from_local(id),
                        target: Some(next),
                    },
                    span,
                );
                self.current = next;
            }
            TyKind::StructRef(_) => self.assign(
                id,
                Rvalue::Ref {
                    borrow_kind: crate::BorrowKind::Shared,
                    place,
                },
                span,
            ),
            _ => self.assign(id, Rvalue::Use(Operand::Copy(place)), span),
        }
        Ok(())
    }

    // Unlike a match, propagation consumes the sum. Each branch takes its
    // only payload or drops the complete value when the result is discarded.
    pub(super) fn propagate(
        &mut self,
        value: &'a Expr,
        success: Option<(ThirLocal, TyId)>,
        error: Option<(ThirLocal, TyId)>,
        failure: &'a Expr,
    ) -> Result<(), String> {
        let span = &value.span;
        let operand = self.moving(value)?;
        let source = LocalId(self.body.locals.len() as u32);
        self.body.locals.push(
            LocalDecl::new(
                concrete(self.program, value.ty)?,
                Mutability::Mut,
                LocalKind::Temp,
            )
            .with_span(span.clone()),
        );
        self.assign(source, Rvalue::Use(operand), span);
        let root = Place::from_local(source);
        let tag = LocalId(self.body.locals.len() as u32);
        self.body.locals.push(
            LocalDecl::new(
                TyKind::Int(ae_ty::IntTy::I64),
                Mutability::Mut,
                LocalKind::Temp,
            )
            .with_span(span.clone()),
        );
        self.assign(tag, Rvalue::Discriminant(root.clone()), span);
        let ok = self.new_block();
        let err = self.new_block();
        self.end(
            End::SwitchInt {
                discr: Operand::Copy(Place::from_local(tag)),
                targets: SwitchTargets::new(vec![(0, ok)], err),
            },
            span,
        );
        let mark = self.cleanups.len();
        self.current = err;
        self.take_payload(root.clone(), 1, error, span)?;
        self.return_value(failure)?;
        self.cleanups.truncate(mark);
        self.current = ok;
        self.take_payload(root, 0, success, span)
    }
    fn take_payload(
        &mut self,
        root: Place,
        tag: usize,
        binding: Option<(ThirLocal, TyId)>,
        span: &Span,
    ) -> Result<(), String> {
        if let Some((slot, ty)) = binding {
            let id = self.local(ty, LocalKind::Var, span)?;
            let place = root.project(Proj::Downcast(tag)).project(Proj::Field(0));
            let operand = if self.owns(concrete(self.program, ty)?) {
                Operand::Move(place)
            } else {
                Operand::Copy(place)
            };
            self.assign(id, Rvalue::Use(operand), span);
            self.slots.insert(slot, id);
        } else {
            self.body.basic_blocks[self.current.index()]
                .statements
                .push(Statement::with_span(
                    StatementKind::Drop(root),
                    span.clone(),
                ));
        }
        Ok(())
    }
}
