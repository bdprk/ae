use super::*;

impl<'a> Lower<'a> {
    pub(super) fn moving(&mut self, e: &'a Expr) -> Result<Operand, String> {
        let value = self.operand(e)?;
        Ok(match value {
            Operand::Copy(place) if self.owns(concrete(self.program, e.ty)?) => {
                self.check_subject(&place)?;
                if place.projection.contains(&crate::ProjectionElem::Deref) {
                    return Err("cannot move an owned field out of a borrowed struct".into());
                }
                Operand::Move(place)
            }
            other => other,
        })
    }
    fn index_place(&mut self, base: &'a Expr, index: &'a Expr) -> Result<Place, String> {
        let T::Array(_, len) = self.program.ty_ctx.kind(base.ty) else {
            return Err("expected fixed array".into());
        };
        let Operand::Copy(place) = self.operand(base)? else {
            return Err("invalid array base".into());
        };
        // Snapshot the subscript once before evaluating a store's RHS.
        let value = self.operand(index)?;
        let slot = self.local(index.ty, LocalKind::Temp, &index.span)?;
        self.assign(slot, Rvalue::Use(value), &index.span);
        let idx = Operand::Copy(Place::from_local(slot));
        let int = concrete(self.program, index.ty)?;
        let literal = |n| Operand::Constant(Constant::new(int, ConstValue::Int(n)));
        for (op, limit) in [(BinOp::Ge, 0), (BinOp::Lt, len as i128)] {
            let ok = LocalId(self.body.locals.len() as u32);
            self.body.locals.push(
                LocalDecl::new(TyKind::Bool, Mutability::Mut, LocalKind::Temp)
                    .with_span(index.span.clone()),
            );
            self.assign(
                ok,
                Rvalue::BinaryOp(op, idx.clone(), literal(limit)),
                &index.span,
            );
            let target = self.new_block();
            self.end(
                End::Assert {
                    cond: Operand::Copy(Place::from_local(ok)),
                    expected: true,
                    msg: AssertMessage::BoundsCheck {
                        len: literal(len as i128),
                        index: idx.clone(),
                    },
                    target,
                },
                &index.span,
            );
            self.current = target;
        }
        Ok(place.project(crate::ProjectionElem::Index(slot)))
    }

    pub(super) fn operand(&mut self, e: &'a Expr) -> Result<Operand, String> {
        let ty = concrete(self.program, e.ty)?;
        let constant = |v| Operand::Constant(Constant::new(ty, v).with_span(e.span.clone()));
        let value = match &e.kind {
            K::Local(id) => return Ok(Operand::Copy(Place::from_local(self.slot(*id)?))),
            K::Global(def) => return Ok(constant(ConstValue::FnDef(*def))),
            K::Aggregate {
                fields, variant, ..
            } => {
                let kind = match (ty, variant) {
                    (TyKind::Struct(id), None) => crate::AggregateKind::Struct(id),
                    (TyKind::Enum(_, id), Some(tag)) => {
                        crate::AggregateKind::Enum(id, *tag as usize)
                    }
                    _ => return Err("invalid nominal aggregate type".into()),
                };
                let values = fields
                    .iter()
                    .map(|v| self.moving(v))
                    .collect::<Result<Vec<_>, _>>()?;
                Rvalue::Aggregate(kind, values)
            }
            K::Block {
                stmts,
                tail: Some(tail),
            } => {
                let result = self.local(e.ty, LocalKind::Temp, &e.span)?;
                let mark = self.cleanups.len();
                if self.statements(e, stmts)? {
                    return Err("unreachable block value".into());
                }
                let value = self.moving(tail)?;
                self.assign(result, Rvalue::Use(value), &tail.span);
                self.release_from(mark, &e.span)?;
                self.cleanups.truncate(mark);
                return Ok(Operand::Copy(Place::from_local(result)));
            }
            K::Array(values) => {
                let T::Array(element, _) = self.program.ty_ctx.kind(e.ty) else {
                    return Err("invalid array type".into());
                };
                let ops = values
                    .iter()
                    .map(|v| self.operand(v))
                    .collect::<Result<_, _>>()?;
                Rvalue::Aggregate(
                    crate::AggregateKind::Array(
                        concrete(self.program, element)?,
                        element.0 as usize,
                    ),
                    ops,
                )
            }
            K::Index { base, index } => return self.index_place(base, index).map(Operand::Copy),
            K::Deref(reference) => {
                let Operand::Copy(place) = self.operand(reference)? else {
                    return Err("invalid dereference".into());
                };
                return Ok(Operand::Copy(place.project(crate::ProjectionElem::Deref)));
            }
            K::Borrow { mutability, target } => {
                let Operand::Copy(place) = self.operand(target)? else {
                    return Err("invalid borrow target".into());
                };
                if *mutability == ae_ty::TyMut::Mut {
                    self.check_subject(&place)?;
                }
                let borrow_kind = match mutability {
                    ae_ty::TyMut::Mut => crate::BorrowKind::Mut,
                    ae_ty::TyMut::Not => crate::BorrowKind::Shared,
                };
                Rvalue::Ref { borrow_kind, place }
            }
            K::Field { base, field } => {
                let Operand::Copy(place) = self.operand(base)? else {
                    return Err("invalid field base".into());
                };
                return Ok(Operand::Copy(
                    place.project(crate::ProjectionElem::Field(*field as usize)),
                ));
            }
            K::LiteralInt(n) => return Ok(constant(ConstValue::Int(*n))),
            K::LiteralBool(b) => return Ok(constant(ConstValue::Bool(*b))),
            K::LiteralStr(text) => return Ok(constant(ConstValue::String(text.clone()))),
            K::LiteralChar(c) => return Ok(constant(ConstValue::Char(*c))),
            K::LiteralFloat(n) => return Ok(constant(ConstValue::Float(ConstFloat::from_f64(*n)))),
            K::Unit => return Ok(constant(ConstValue::Unit)),
            K::Cast { expr, target } => {
                let from = concrete(self.program, expr.ty)?;
                let to = concrete(self.program, *target)?;
                Rvalue::Cast(crate::classify_cast(from, to), self.operand(expr)?, to)
            }
            K::Unary { op, operand } => {
                let mark = self.cleanups.len();
                let value = self.operand(operand)?;
                match op {
                    ThirUnaryOp::Len => {
                        let place = match value {
                            Operand::Copy(p) | Operand::Move(p) => p,
                            Operand::Constant(_) => {
                                let slot =
                                    self.local(operand.ty, LocalKind::Temp, &operand.span)?;
                                self.assign(slot, Rvalue::Use(value), &operand.span);
                                Place::from_local(slot)
                            }
                        };
                        let result = self.local(e.ty, LocalKind::Temp, &e.span)?;
                        self.assign(result, Rvalue::Len(place), &e.span);
                        self.release_from(mark, &e.span)?;
                        self.cleanups.truncate(mark);
                        return Ok(Operand::Copy(Place::from_local(result)));
                    }
                    ThirUnaryOp::Neg => Rvalue::UnaryOp(UnOp::Neg, value),
                    ThirUnaryOp::Not => Rvalue::UnaryOp(UnOp::Not, value),
                }
            }
            K::Binary { op, lhs, rhs } => {
                if matches!(op, B::And | B::Or) {
                    return self.logical(e, lhs, rhs, *op == B::And);
                }
                Rvalue::BinaryOp(binary(*op)?, self.operand(lhs)?, self.operand(rhs)?)
            }
            K::Call { callee, args } => {
                let func = self.operand(callee)?;
                let intrinsic = match callee.kind {
                    K::Global(id) => self.body.meta.intrinsics.get(&id).map(String::as_str),
                    _ => None,
                };
                let view = intrinsic == Some("string_view");
                let borrowed = matches!(
                    intrinsic,
                    Some("print" | "str_eq" | "str_ne" | "slice_view" | "vec_index" | "vec_check")
                );
                let edits_vector = matches!(
                    intrinsic,
                    Some(
                        "vec_push"
                            | "vec_pop"
                            | "vec_insert"
                            | "vec_remove_at"
                            | "vec_store"
                            | "sort"
                            | "reverse"
                    )
                );
                let mark = self.cleanups.len();
                let args = args
                    .iter()
                    .enumerate()
                    .map(|(i, v)| {
                        // string_view may refer to an owned temporary. Its
                        // owner must survive until the enclosing call returns.
                        if borrowed || view || (edits_vector && i == 0) {
                            self.operand(v)
                        } else {
                            self.moving(v)
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let destination = Place::from_local(self.local(e.ty, LocalKind::Temp, &e.span)?);
                let next = self.new_block();
                self.end(
                    End::Call {
                        func,
                        args,
                        destination: destination.clone(),
                        target: Some(next),
                    },
                    &e.span,
                );
                self.current = next;
                if borrowed {
                    // Read-only intrinsics return a non-owning value. End the argument
                    // temporaries here, leaving caller-owned places untouched.
                    debug_assert!(!self.owns(ty));
                    self.release_from(mark, &e.span)?;
                    self.cleanups.truncate(mark);
                }
                return Ok(Operand::Copy(destination));
            }
            _ => {
                return Err(format!(
                    "unsupported THIR operand at {}:{}",
                    e.span.line, e.span.column
                ));
            }
        };
        let id = self.local(e.ty, LocalKind::Temp, &e.span)?;
        self.assign(id, value, &e.span);
        Ok(Operand::Copy(Place::from_local(id)))
    }
}
