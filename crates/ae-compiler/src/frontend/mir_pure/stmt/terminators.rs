use super::*;

impl PureMirBuilder<'_> {
    pub(in super::super) fn lower_terminator(&mut self, term: &CfgTerminator) {
        match term {
            CfgTerminator::Goto(target) => {
                let target_bb = self.cfg_entry_bbs[*target];
                self.set_terminator(TerminatorKind::Goto { target: target_bb });
            }
            CfgTerminator::Branch(cond, yes, no) => {
                let yes_bb = self.cfg_entry_bbs[*yes];
                let no_bb = self.cfg_entry_bbs[*no];
                self.lower_branch(cond, yes_bb, no_bb);
            }
            CfgTerminator::Switch(subject, path, _layout, targets, default) => {
                let (subj_local, _) = self.ensure_var(*subject, TyKind::Enum("", 0));
                let mut place = Place::from_local(subj_local);
                for &(variant, field_idx) in path {
                    place.projection.push(ProjectionElem::Downcast(variant));
                    place.projection.push(ProjectionElem::Field(field_idx));
                }
                let discr_local = self.assign_to_temp(
                    TyKind::Int(IntTy::I64),
                    Rvalue::Discriminant(place),
                );
                let mut cases: Vec<(u128, BasicBlockId)> = targets
                    .iter()
                    .map(|&(v, bb)| (v as u128, self.cfg_entry_bbs[bb]))
                    .collect();
                let otherwise = if let Some(def_bb) = default {
                    self.cfg_entry_bbs[*def_bb]
                } else if let Some((_, last_bb)) = cases.pop() {
                    last_bb
                } else {
                    self.set_terminator(TerminatorKind::Unreachable);
                    return;
                };
                self.set_terminator(TerminatorKind::SwitchInt {
                    discr: Operand::Copy(Place::from_local(discr_local)),
                    targets: SwitchTargets::new(cases, otherwise),
                });
            }
            CfgTerminator::Return(expr) => {
                let val_ty = expr_type(expr, self.ctx);
                // The returned expression is a moving position: a bare
                // binding is taken, leaving its slot empty for the release
                // list below.
                let val_op = self.lower_operand_moving(expr);
                self.stamp_expr_span(expr);
                if self.pending_span.is_none()
                    && let Some((line, column)) = self.last_source_pos
                {
                    self.pending_span = Some(self.span_at(line, column));
                }
                let ret_ty = self.locals[0].ty;
                // The parser's scope releases ride the return (the legacy
                // backends run them *after* the value is copied out). The CFG
                // appends them as trailing `Drop` statements, so the return
                // assignment is inserted before that run: a drop of the
                // returned binding must not precede the copy that moves it.
                let insert_at = {
                    let statements = &self.blocks[self.cur_bb.index()].statements;
                    let mut at = statements.len();
                    while at > 0 && matches!(statements[at - 1].kind, StatementKind::Drop(_)) {
                        at -= 1;
                    }
                    at
                };
                let mark = self.blocks[self.cur_bb.index()].statements.len();
                self.assign_checked(
                    Place::from_local(LocalId::RETURN_PLACE),
                    ret_ty,
                    Rvalue::Use(val_op),
                    val_ty,
                );
                let tail = self.blocks[self.cur_bb.index()].statements.split_off(mark);
                self.blocks[self.cur_bb.index()]
                    .statements
                    .splice(insert_at..insert_at, tail);
                self.set_terminator(TerminatorKind::Return);
            }
            CfgTerminator::Exit(expr) => {
                let code_op = self.lower_operand(expr);
                let dest = self.fresh_temp(TyKind::Unit);
                let func = self.intrinsic_fn("exit");
                self.set_terminator(TerminatorKind::Call {
                    func,
                    args: vec![code_op],
                    destination: Place::from_local(dest),
                    target: None,
                });
            }
            CfgTerminator::Unreachable => {
                // `flow::build_cfg` leaves `main`'s implicit fallthrough as `CfgTerminator::Unreachable`
                // (meaning implicit exit-0); initialize `_0` and return normally instead of trapping.
                if self.name == "main" {
                    let ret_ty = self.locals[0].ty;
                    let default_val = match ret_ty {
                        TyKind::Int(_) => ConstValue::Int(0),
                        _ => ConstValue::Unit,
                    };
                    let val_ty = match ret_ty {
                        TyKind::Int(_) => ret_ty,
                        _ => TyKind::Unit,
                    };
                    self.push_stmt(StatementKind::Assign(
                        Place::from_local(LocalId::RETURN_PLACE),
                        Rvalue::Use(Operand::Constant(Constant::new(val_ty, default_val))),
                    ));
                    self.set_terminator(TerminatorKind::Return);
                } else {
                    self.set_terminator(TerminatorKind::Unreachable);
                }
            }
        }
    }

    pub(super) fn lower_branch(&mut self, cond: &Expr, yes_bb: BasicBlockId, no_bb: BasicBlockId) {
        match cond {
            Expr::Binary(lhs, Kind::And, rhs, ..) => {
                let rhs_bb = self.new_block();
                self.lower_branch(lhs, rhs_bb, no_bb);
                self.cur_bb = rhs_bb;
                self.lower_branch(rhs, yes_bb, no_bb);
            }
            Expr::Binary(lhs, Kind::Or, rhs, ..) => {
                let rhs_bb = self.new_block();
                self.lower_branch(lhs, yes_bb, rhs_bb);
                self.cur_bb = rhs_bb;
                self.lower_branch(rhs, yes_bb, no_bb);
            }
            Expr::Not(inner) => {
                self.lower_branch(inner, no_bb, yes_bb);
            }
            other => {
                let discr = self.lower_operand(other);
                self.set_terminator(TerminatorKind::SwitchInt {
                    discr,
                    targets: SwitchTargets::if_bool(yes_bb, no_bb),
                });
            }
        }
    }
}
