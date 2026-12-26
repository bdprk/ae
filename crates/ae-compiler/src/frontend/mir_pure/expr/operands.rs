use super::*;

impl PureMirBuilder<'_> {
    pub(in super::super) fn lower_operand(&mut self, expr: &Expr) -> Operand {
        match expr {
            Expr::Number(n) => Operand::Constant(Constant::new(
                TyKind::Int(IntTy::I64),
                ConstValue::Int(*n as i128),
            )),
            Expr::FloatLit(x) => Operand::Constant(Constant::new(
                TyKind::Float(FloatTy::F64),
                ConstValue::Float(ConstFloat::from_f64(*x)),
            )),
            Expr::BoolLit(b) => Operand::Constant(Constant::new(
                TyKind::Bool,
                ConstValue::Bool(*b),
            )),
            Expr::CharLit(c) => Operand::Constant(Constant::new(
                TyKind::Char,
                ConstValue::Char(*c),
            )),
            Expr::Unit => Operand::Constant(Constant::new(TyKind::Unit, ConstValue::Unit)),
            Expr::StrLit(s, ..) => Operand::Constant(Constant::new(
                TyKind::String,
                ConstValue::String(s.clone()),
            )),
            Expr::Variable(id, ty, line, column) => {
                let (local, _) = self.ensure_var(*id, *ty);
                if *line > 0 {
                    self.pending_span = Some(self.span_at(*line, *column));
                    self.last_source_pos = Some((*line, *column));
                }
                Operand::Copy(Place::from_local(local))
            }
            // A field or dereference read borrows the place itself. Reading
            // through a materialized shallow copy would hand one buffer to a
            // release helper twice (once for the copy, once for the owner).
            Expr::Field(..) | Expr::DerefPtr(..) => Operand::Copy(self.lower_place(expr)),
            other => {
                let ty = expr_type(other, self.ctx);
                match self.lower_expr(other) {
                    // The lowerer already parked a call or intrinsic result
                    // in a temporary; using it directly avoids a second
                    // shallow copy of an owned buffer.
                    Rvalue::Use(operand) => operand,
                    rvalue => {
                        let temp = self.assign_to_temp(ty, rvalue);
                        Operand::Copy(Place::from_local(temp))
                    }
                }
            }
        }
    }

    /// Lower an expression in a moving position. A bare owned variable is
    /// consumed (the emitter leaves its slot empty, so a conservative release
    /// of that slot frees nothing); a field or element read is a borrow and
    /// stays a copy; a private temporary is transferred rather than copied.
    pub(in super::super) fn lower_operand_moving(&mut self, expr: &Expr) -> Operand {
        match expr {
            Expr::Variable(id, ty, line, column) => {
                let (local, _) = self.ensure_var(*id, *ty);
                self.keep_closure_loans_live(local);
                if *line > 0 {
                    self.pending_span = Some(self.span_at(*line, *column));
                    self.last_source_pos = Some((*line, *column));
                }
                let place = Place::from_local(local);
                if ty.owned() && !self.is_copy_ty(*ty) {
                    Operand::Move(place)
                } else {
                    Operand::Copy(place)
                }
            }
            Expr::Field(..)
            | Expr::Index(..)
            | Expr::VecIndex(..)
            | Expr::StrVecIndex(..)
            | Expr::DerefPtr(..) => self.lower_operand(expr),
            other => {
                let ty = expr_type(other, self.ctx);
                match self.lower_expr(other) {
                    // A call or intrinsic result lives in its own temporary.
                    // A moving consumer takes that temporary's ownership
                    // instead of cloning a second copy of the buffer.
                    Rvalue::Use(Operand::Copy(place))
                        if ty.owned() && !self.is_copy_ty(ty) =>
                    {
                        Operand::Move(place)
                    }
                    Rvalue::Use(operand) => operand,
                    rvalue => {
                        let temp = self.assign_to_temp(ty, rvalue);
                        let place = Place::from_local(temp);
                        if ty.owned() && !self.is_copy_ty(ty) {
                            Operand::Move(place)
                        } else {
                            Operand::Copy(place)
                        }
                    }
                }
            }
        }
    }

    /// The root of a `let`/assignment/return: a bare owned binding moves,
    /// every composite expression lowers normally (its own sub-expressions
    /// carry the moving positions).
    pub(in super::super) fn lower_moving_expr(&mut self, expr: &Expr) -> Rvalue {
        match expr {
            Expr::Variable(..) | Expr::Field(..) | Expr::Index(..) | Expr::DerefPtr(..) => {
                Rvalue::Use(self.lower_operand_moving(expr))
            }
            other => self.lower_expr(other),
        }
    }

    /// Lower an operand that a read-only consumer (print, string comparison)
    /// merely reads: a variable or place is borrowed, and an owned temporary
    /// is reported so the consumer can release it after the read.
    pub(in super::super) fn lower_readonly_operand(&mut self, expr: &Expr) -> (Operand, Option<LocalId>) {
        let ty = expr_type(expr, self.ctx);
        let place_read = matches!(
            expr,
            Expr::Variable(..)
                | Expr::Field(..)
                | Expr::Index(..)
                | Expr::VecIndex(..)
                | Expr::StrVecIndex(..)
                | Expr::DerefPtr(..)
        );
        if place_read || !ty.owned() || self.is_copy_ty(ty) {
            return (self.lower_operand(expr), None);
        }
        let rvalue = self.lower_expr(expr);
        // A call or intrinsic result already sits in its own temporary, which
        // is the owner the consumer must release; a second shallow copy would
        // just duplicate the header.
        if let Rvalue::Use(operand @ Operand::Copy(place)) = &rvalue
            && place.projection.is_empty()
            && self
                .locals
                .get(place.local.index())
                .is_some_and(|decl| decl.kind == LocalKind::Temp)
        {
            return (operand.clone(), Some(place.local));
        }
        let temp = self.assign_to_temp(ty, rvalue);
        (Operand::Copy(Place::from_local(temp)), Some(temp))
    }

    /// The type and value of a match/propagation payload binding. Owned
    /// payloads bind as views (a string view, a vector reference, a struct
    /// reference); the enum keeps ownership. Scalars and enums copy.
    pub(in super::super) fn binding_rvalue(
        &mut self,
        src_place: Place,
        payload_ty: TyKind,
    ) -> (TyKind, Rvalue) {
        match payload_ty {
            TyKind::String => {
                let view = self.emit_intrinsic_call(
                    "string_view",
                    vec![Operand::Copy(src_place)],
                    TyKind::StrView,
                );
                (
                    TyKind::StrView,
                    Rvalue::Use(Operand::Copy(Place::from_local(view))),
                )
            }
            TyKind::Vector(id) => (
                TyKind::VectorRef(id),
                Rvalue::Ref {
                    borrow_kind: BorrowKind::Shared,
                    place: src_place,
                },
            ),
            TyKind::Struct(sid) => (
                TyKind::StructRef(sid),
                Rvalue::Ref {
                    borrow_kind: BorrowKind::Shared,
                    place: src_place,
                },
            ),
            other => (other, Rvalue::Use(Operand::Copy(src_place))),
        }
    }
}
