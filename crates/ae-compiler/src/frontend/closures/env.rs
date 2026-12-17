use crate::frontend::*;

impl Parser<'_> {
    pub(in crate::frontend) fn materialize_closure_env(
        &mut self,
        cid: usize,
        at_offset: usize,
    ) -> Result<ClosureEnvInfo, ae_span::Diagnostic> {
        if let Some(info) = self.tables.generics.closures[cid].env.clone() {
            return Ok(info);
        }
        let env_sid = self.tables.structs.len();
        let wrapper_fn_id = self.tables.generics.next_fn_id;
        self.tables.generics.next_fn_id += 1;
        self.tables.structs.push(StructDef {
            name: format!("__ae_closure_env_{cid}"),
            fields: Vec::new(),
            file: self.tables.generics.closures[cid].file.clone(),
            public: false,
            repr_c: false,
            is_copy: false,
            drop_fn: None,
            drop_returns_unit: false,
        });
        let info = self.populate_closure_env(cid, env_sid, wrapper_fn_id, false, at_offset)?;
        self.tables.generics.closures[cid].env = Some(info.clone());
        self.tables.generics.closure_envs.insert(env_sid, info.clone());
        Ok(info)
    }

    pub(in crate::frontend) fn materialize_closure_struct_lit(
        &mut self,
        cid: usize,
        for_return: Option<(usize, usize)>,
        at_offset: usize,
    ) -> Result<(Expr, ClosureEnvInfo), ae_span::Diagnostic> {
        let info = if let Some((env_sid, wrapper_fn_id)) = for_return {
            self.populate_closure_env(cid, env_sid, wrapper_fn_id, true, at_offset)?
        } else {
            self.materialize_closure_env(cid, at_offset)?
        };
        let def = self.tables.generics.closures[cid].clone();
        self.seek_scalar_offset(at_offset);
        let (line, column) = self.position();
        let mut field_exprs = Vec::new();
        for &(outer_id, ty) in &def.value_captures {
            self.check_variable_move(outer_id)?;
            if self.is_owned(ty) {
                self.legacy_borrow.moved.insert(outer_id);
            }
            field_exprs.push(Expr::Variable(outer_id, ty, line, column));
        }
        for &(outer_id, ty) in &def.mut_captures {
            self.check_variable_move(outer_id)?;
            if self.is_owned(ty) {
                self.legacy_borrow.moved.insert(outer_id);
            }
            field_exprs.push(Expr::Variable(outer_id, ty, line, column));
        }
        for &(outer_id, hidden_ty) in &def.borrow_captures {
            if for_return.is_some() {
                let outer_ty = self.bindings.names.values().find(|&&(id, _, _)| id == outer_id).map(|&(_, _, t)| t).unwrap_or(hidden_ty);
                self.check_variable_move(outer_id)?;
                if self.is_owned(outer_ty) {
                    self.legacy_borrow.moved.insert(outer_id);
                }
                field_exprs.push(Expr::Variable(outer_id, outer_ty, line, column));
            } else {
                let expr = match hidden_ty {
                    Type::StrView => Expr::SliceView(
                        outer_id,
                        None,
                        Box::new(Expr::Number(0)),
                        Box::new(Expr::Len(Box::new(Expr::Variable(outer_id, Type::String, line, column)), line, column)),
                        line,
                        column,
                    ),
                    _ => Expr::BorrowAs(Box::new(Expr::Variable(outer_id, hidden_ty, line, column)), false, line, column),
                };
                field_exprs.push(expr);
            }
        }
        Ok((Expr::StructLit(info.env_sid, field_exprs), info))
    }

    fn populate_closure_env(
        &mut self,
        cid: usize,
        env_sid: usize,
        wrapper_fn_id: usize,
        for_return: bool,
        at_offset: usize,
    ) -> Result<ClosureEnvInfo, ae_span::Diagnostic> {
        let def = self.tables.generics.closures[cid].clone();
        let mut fields: Vec<(String, Type)> = Vec::new();
        let mut outer_tys: Vec<Type> = Vec::new();
        for (i, &(_, ty)) in def.value_captures.iter().enumerate() {
            if for_return && matches!(ty, Type::StrView | Type::VectorRef(_) | Type::StructRef(_) | Type::StructMut(_) | Type::ArrayOf(..)) {
                return Err(self.error_at(at_offset, "cannot return closure that borrows from the enclosing scope"));
            }
            fields.push((format!("c{i}"), ty));
            outer_tys.push(ty);
        }
        for (i, &(_, ty)) in def.mut_captures.iter().enumerate() {
            if for_return && matches!(ty, Type::StrView | Type::VectorRef(_) | Type::StructRef(_) | Type::StructMut(_) | Type::ArrayOf(..)) {
                return Err(self.error_at(at_offset, "cannot return closure that borrows from the enclosing scope"));
            }
            fields.push((format!("m{i}"), ty));
            outer_tys.push(ty);
        }
        for (i, &(outer_id, hidden_ty)) in def.borrow_captures.iter().enumerate() {
            let stored_ty = if for_return {
                let outer_ty = self.bindings.names.values()
                    .find(|&&(id, _, _)| id == outer_id)
                    .map(|&(_, _, t)| t)
                    .unwrap_or(hidden_ty);
                if matches!(outer_ty, Type::StrView | Type::VectorRef(_) | Type::StructRef(_) | Type::StructMut(_) | Type::ArrayOf(..)) {
                    return Err(self.error_at(at_offset, "cannot return closure that borrows from the enclosing scope"));
                }
                outer_ty
            } else {
                hidden_ty
            };
            fields.push((format!("b{i}"), stored_ty));
            outer_tys.push(stored_ty);
        }
        let is_copy = (for_return || def.borrow_captures.is_empty())
            && def.mut_captures.is_empty()
            && fields.iter().all(|(_, ty)| is_copy_type(*ty, self.tables.structs, self.tables.enums));
        self.tables.structs[env_sid].fields = fields.clone();
        self.tables.structs[env_sid].is_copy = is_copy;

        let env_param_ty = match def.kind {
            CallableKind::Fn => Type::StructRef(env_sid),
            CallableKind::FnMut => Type::StructMut(env_sid),
            CallableKind::FnOnce => Type::Struct(env_sid),
        };
        let mut params = Vec::with_capacity(1 + def.params.len());
        params.push((0, env_param_ty));
        for (i, &pty) in def.params.iter().enumerate() {
            params.push((1 + i, pty));
        }

        let body = if def.mut_captures.is_empty() {
            let mut call_args = Vec::with_capacity(fields.len() + def.params.len());
            let env_var = Expr::Variable(0, env_param_ty, 0, 0);
            for (idx, (fname, fty)) in fields.iter().enumerate() {
                let field_expr = Expr::Field(Box::new(env_var.clone()), fname.clone(), *fty);
                if idx >= def.value_captures.len() + def.mut_captures.len() {
                    let hidden_ty = def.borrow_captures[idx - def.value_captures.len() - def.mut_captures.len()].1;
                    if hidden_ty == Type::StrView && *fty == Type::String {
                        call_args.push(Argument::View(field_expr));
                    } else if matches!(hidden_ty, Type::VectorRef(_) | Type::StructRef(_)) && !matches!(fty, Type::VectorRef(_) | Type::StructRef(_)) {
                        call_args.push(Argument::Value(Expr::BorrowAs(Box::new(field_expr), false, 0, 0)));
                    } else {
                        call_args.push(Argument::Value(field_expr));
                    }
                } else {
                    call_args.push(Argument::Value(field_expr));
                }
            }
            for (i, &pty) in def.params.iter().enumerate() {
                call_args.push(Argument::Value(Expr::Variable(1 + i, pty, 0, 0)));
            }
            let call_expr = Expr::Call(def.fn_id, call_args, def.ret);
            vec![Statement::Return(call_expr, Vec::new())]
        } else {
            let orig = self.tables.pending.iter().find(|f| f.id == def.fn_id)
                .cloned()
                .ok_or_else(|| self.error_at(at_offset, "internal: missing closure body"))?;
            let cap_count = fields.len();
            let mut slot_to_field: HashMap<usize, (String, Type)> = HashMap::new();
            for (i, (fname, fty)) in fields.iter().enumerate() {
                slot_to_field.insert(orig.params[i].0, (fname.clone(), *fty));
            }
            let mut param_remap: HashMap<usize, usize> = HashMap::new();
            for (i, &(slot, _)) in orig.params.iter().enumerate().skip(cap_count) {
                param_remap.insert(slot, 1 + (i - cap_count));
            }
            let mut stmts = orig.body;
            rewrite_mut_closure_stmts(&mut stmts, env_param_ty, &slot_to_field, &param_remap);
            for p in params.iter_mut().skip(1 + def.params.len()) {
                p.0 += 1;
            }
            stmts
        };

        self.tables.pending.push(Function {
            id: wrapper_fn_id,
            params,
            returns: def.ret,
            body,
            is_main: false,
        });
        let sig = self.tables.ctx.intern_fn_sig(def.params, def.ret);
        Ok(ClosureEnvInfo { env_sid, wrapper_fn_id, kind: def.kind, sig })
    }
}

fn rewrite_mut_closure_stmts(
    stmts: &mut [Statement],
    env_ty: Type,
    slot_to_field: &HashMap<usize, (String, Type)>,
    param_remap: &HashMap<usize, usize>,
) {
    for stmt in stmts {
        match stmt {
            Statement::Declare(slot, expr) => {
                *slot += 1;
                rewrite_mut_closure_expr(expr, env_ty, slot_to_field, param_remap);
            }
            Statement::Assign(slot, expr, _) => {
                rewrite_mut_closure_expr(expr, env_ty, slot_to_field, param_remap);
                if let Some((fname, fty)) = slot_to_field.get(slot) {
                    *stmt = Statement::FieldStore(0, vec![(fname.clone(), *fty)], *fty, expr.clone(), env_ty, None);
                } else if let Some(&new_slot) = param_remap.get(slot) {
                    *slot = new_slot;
                } else {
                    *slot += 1;
                }
            }
            Statement::AssignFromField {
                dest,
                value: expr,
                field_move,
            } => {
                rewrite_mut_closure_expr(expr, env_ty, slot_to_field, param_remap);
                rewrite_mut_closure_field_move(field_move, slot_to_field, param_remap);
                if let Some((fname, fty)) = slot_to_field.get(dest) {
                    *stmt = Statement::FieldStore(
                        0,
                        vec![(fname.clone(), *fty)],
                        *fty,
                        expr.clone(),
                        env_ty,
                        Some(field_move.clone()),
                    );
                } else if let Some(&new_slot) = param_remap.get(dest) {
                    *dest = new_slot;
                } else {
                    *dest += 1;
                }
            }
            Statement::FieldStore(slot, _, _, expr, _, field_move) => {
                rewrite_mut_closure_expr(expr, env_ty, slot_to_field, param_remap);
                if let Some(field_move) = field_move {
                    rewrite_mut_closure_field_move(field_move, slot_to_field, param_remap);
                }
                if let Some(&new_slot) = param_remap.get(slot) {
                    *slot = new_slot;
                } else if !slot_to_field.contains_key(slot) {
                    *slot += 1;
                }
            }
            Statement::Print(Printed::Expr(expr)) => {
                rewrite_mut_closure_expr(expr, env_ty, slot_to_field, param_remap);
            }
            Statement::Assert(expr, ..) => {
                rewrite_mut_closure_expr(expr, env_ty, slot_to_field, param_remap);
            }
            Statement::Return(expr, frees) | Statement::ReturnField { value: expr, frees, .. } => {
                rewrite_mut_closure_expr(expr, env_ty, slot_to_field, param_remap);
                frees.retain(|(s, _)| !slot_to_field.contains_key(s));
                for (s, _) in frees.iter_mut() {
                    if let Some(&new_slot) = param_remap.get(s) { *s = new_slot; } else { *s += 1; }
                }
            }
            Statement::Frees(frees) => {
                frees.retain(|(s, _)| !slot_to_field.contains_key(s));
                for (s, _) in frees.iter_mut() {
                    if let Some(&new_slot) = param_remap.get(s) { *s = new_slot; } else { *s += 1; }
                }
            }
            Statement::If(cond, yes, no) => {
                rewrite_mut_closure_expr(cond, env_ty, slot_to_field, param_remap);
                rewrite_mut_closure_stmts(yes, env_ty, slot_to_field, param_remap);
                rewrite_mut_closure_stmts(no, env_ty, slot_to_field, param_remap);
            }
            Statement::While(cond, body) => {
                rewrite_mut_closure_expr(cond, env_ty, slot_to_field, param_remap);
                rewrite_mut_closure_stmts(body, env_ty, slot_to_field, param_remap);
            }
            _ => {}
        }
    }
}

fn rewrite_mut_closure_field_move(
    field_move: &mut FieldMove,
    slot_to_field: &HashMap<usize, (String, Type)>,
    param_remap: &HashMap<usize, usize>,
) {
    if let Some((fname, fty)) = slot_to_field.get(&field_move.source) {
        let mut path = Vec::with_capacity(field_move.path.len() + 1);
        path.push((fname.clone(), *fty));
        path.append(&mut field_move.path);
        field_move.path = path;
        field_move.source = 0;
    } else if let Some(&new_slot) = param_remap.get(&field_move.source) {
        field_move.source = new_slot;
    }
}

fn rewrite_mut_closure_expr(
    expr: &mut Expr,
    env_ty: Type,
    slot_to_field: &HashMap<usize, (String, Type)>,
    param_remap: &HashMap<usize, usize>,
) {
    match expr {
        Expr::Variable(slot, _ty, line, col) => {
            if let Some((fname, fty)) = slot_to_field.get(slot) {
                *expr = Expr::Field(Box::new(Expr::Variable(0, env_ty, *line, *col)), fname.clone(), *fty);
            } else if let Some(&new_slot) = param_remap.get(slot) {
                *slot = new_slot;
            } else {
                *slot += 1;
            }
        }
        Expr::Binary(a, _, b, ..) => {
            rewrite_mut_closure_expr(a, env_ty, slot_to_field, param_remap);
            rewrite_mut_closure_expr(b, env_ty, slot_to_field, param_remap);
        }
        Expr::Neg(a, ..) | Expr::Not(a) | Expr::Field(a, ..) | Expr::ScalarCast(a, ..) => {
            rewrite_mut_closure_expr(a, env_ty, slot_to_field, param_remap);
        }
        Expr::Call(_, args, _) | Expr::FnCall(_, args, _, _) => {
            for arg in args {
                if let Argument::Value(e) | Argument::View(e) = arg {
                    rewrite_mut_closure_expr(e, env_ty, slot_to_field, param_remap);
                }
            }
        }
        Expr::FnExprCall(callee, args, ..) => {
            rewrite_mut_closure_expr(callee, env_ty, slot_to_field, param_remap);
            for arg in args {
                if let Argument::Value(e) | Argument::View(e) = arg {
                    rewrite_mut_closure_expr(e, env_ty, slot_to_field, param_remap);
                }
            }
        }
        Expr::StructLit(_, vals) | Expr::EnumLit(_, _, _, vals) | Expr::VecLit(vals, ..) => {
            for v in vals {
                rewrite_mut_closure_expr(v, env_ty, slot_to_field, param_remap);
            }
        }
        _ => {}
    }
}
