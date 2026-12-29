use super::*;

impl<'a> TreePrinter<'a> {
    pub(super) fn statement(&mut self, statement: &Statement) {
        match statement {
            Statement::AtomicStore(handle, value) => {
                let a = self.expression_text(handle);
                let v = self.expression_text(value);
                self.line(&format!("cell_store({}, {})", a, v));
            }
            Statement::SharedSet(handle, value, _) => {
                let h = self.expression_text(handle);
                let v = self.expression_text(value);
                self.line(&format!("shared_set({}, {})", h, v));
            }
            Statement::ChanClose(handle) => {
                let h = self.expression_text(handle);
                self.line(&format!("chan_close({})", h));
            }
            Statement::TaskSpawn(ex, slots, callable, ..) => {
                let e = self.expression_text(ex);
                let c = self.expression_text(callable);
                let caps: Vec<String> = slots.iter().map(|s| self.expression_text(s)).collect();
                if caps.is_empty() {
                    self.line(&format!("task_spawn({}, {})", e, c));
                } else {
                    self.line(&format!("task_spawn({}, {}, [{}])", e, c, caps.join(", ")));
                }
            }
            Statement::TaskYield => {
                self.line("task_yield()");
            }
            Statement::ScopeSpawn(sc, slots, callable, ..) => {
                let s = self.expression_text(sc);
                let c = self.expression_text(callable);
                let caps: Vec<String> = slots.iter().map(|x| self.expression_text(x)).collect();
                self.line(&format!("scope_spawn({}, {}, [{}])", s, c, caps.join(", ")));
            }
            Statement::PoolSpawn(p, slots, callable, ..) => {
                let s = self.expression_text(p);
                let c = self.expression_text(callable);
                let caps: Vec<String> = slots.iter().map(|x| self.expression_text(x)).collect();
                self.line(&format!("pool_spawn({}, {}, [{}])", s, c, caps.join(", ")));
            }
            Statement::Return(expr, frees) => {
                let value = self.expression_text(expr);
                let drops = self.frees_text(frees);
                self.line(&format!("return {}{}", value, drops));
            }
            Statement::ReturnField {
                value: expr,
                field_move,
                frees,
            } => {
                let value = self.expression_text(expr);
                let drops = self.frees_text(frees);
                let path = field_path_text(&field_move.path);
                self.line(&format!(
                    "return {} (forfeit v{}.{}: {}){}",
                    value,
                    field_move.source,
                    path,
                    field_move.field_ty().name(self.ctx),
                    drops,
                ));
            }
            Statement::Declare(id, expr) => {
                let ty = expr_type_name(expr);
                let value = self.expression_text(expr);
                self.line(&format!("v{}: {} = {}", id, ty, value));
            }
            Statement::DeclareFromField {
                dest: id,
                value: expr,
                field_move,
            } => {
                let ty = expr_type_name(expr);
                let value = self.expression_text(expr);
                let path = field_path_text(&field_move.path);
                self.line(&format!(
                    "v{}: {} = {} (forfeit v{}.{}: {})",
                    id,
                    ty,
                    value,
                    field_move.source,
                    path,
                    field_move.field_ty().name(self.ctx),
                ));
            }
            Statement::DeclareFromElement {
                dest: id,
                element_move,
                ..
            } => {
                let ElementMove {
                    source,
                    index,
                    elem_ty,
                    ..
                } = element_move;
                let index = self.expression_text(index);
                self.line(&format!(
                    "v{}: {} = v{}[{}] (element move forfeits v{}[{}])",
                    id,
                    elem_ty.name(self.ctx),
                    source,
                    index,
                    source,
                    index
                ));
            }
            Statement::Array(id, values, elem_ty) => {
                let items = self.expressions_text(values);
                self.line(&format!(
                    "v{}: &[{}; {}] = [{}]",
                    id,
                    elem_ty.name(self.ctx),
                    values.len(),
                    items
                ));
            }
            Statement::Assign(id, expr, releases, _, _) => {
                let value = self.expression_text(expr);
                let drops = if *releases { " (releases old)" } else { "" };
                self.line(&format!("v{} = {}{}", id, value, drops));
            }
            Statement::AssignFromField {
                dest,
                value: expr,
                field_move,
            } => {
                let value = self.expression_text(expr);
                let path = field_path_text(&field_move.path);
                self.line(&format!(
                    "v{} = {} (releases old; forfeit v{}.{}: {})",
                    dest,
                    value,
                    field_move.source,
                    path,
                    field_move.field_ty().name(self.ctx),
                ));
            }
            Statement::Store(id, len, index, value, ..) => {
                let index_text = self.expression_text(index);
                let value_text = self.expression_text(value);
                self.line(&format!(
                    "v{}[{}] = {} (len {})",
                    id, index_text, value_text, len
                ));
            }
            Statement::StrVecPush(id, value, line, col, is_view) => {
                let value_text = self.expression_text(value);
                self.line(&format!(
                    "push v{} <- {}{} @ {}:{}",
                    id,
                    if *is_view { "view " } else { "" },
                    value_text,
                    line,
                    col
                ));
            }
            Statement::GVecPush(id, value, _, line, col) => {
                let value_text = self.expression_text(value);
                self.line(&format!(
                    "push v{} <- {} @ {}:{}",
                    id, value_text, line, col
                ));
            }
            Statement::StrVecPop(id, line, col) | Statement::GVecPop(id, _, line, col) => {
                self.line(&format!("pop v{} @ {}:{}", id, line, col));
            }
            Statement::VecPushField(id, field, _, value, elem, _, line, col) => {
                let path = field_path_text(field);
                let value_text = self.expression_text(value);
                self.line(&format!(
                    "push v{}.{} <- {} ({}) @ {}:{}",
                    id,
                    path,
                    value_text,
                    elem.name(self.ctx),
                    line,
                    col
                ));
            }
            Statement::VecPopField(id, field, _, elem, line, col) => {
                let path = field_path_text(field);
                self.line(&format!(
                    "pop v{}.{} ({}) @ {}:{}",
                    id,
                    path,
                    elem.name(self.ctx),
                    line,
                    col
                ));
            }
            Statement::VecStoreField(id, field, _, index, value, elem, _, line, col) => {
                let path = field_path_text(field);
                let index_text = self.expression_text(index);
                let value_text = self.expression_text(value);
                self.line(&format!(
                    "v{}.{}[{}] = {} ({}) @ {}:{}",
                    id,
                    path,
                    index_text,
                    value_text,
                    elem.name(self.ctx),
                    line,
                    col
                ));
            }
            Statement::VecSortField(id, field, _, elem, reverse, line, col) => {
                let path = field_path_text(field);
                self.line(&format!(
                    "{}(v{}.{}) ({}) @ {}:{}",
                    if *reverse { "reverse" } else { "sort" },
                    id,
                    path,
                    elem.name(self.ctx),
                    line,
                    col
                ));
            }
            Statement::StrVecStore(id, index, value, line, col, _)
            | Statement::GVecStore(id, index, value, _, line, col)
            | Statement::SliceStore(id, index, value, _, line, col) => {
                let index_text = self.expression_text(index);
                let value_text = self.expression_text(value);
                self.line(&format!(
                    "v{}[{}] = {} @ {}:{}",
                    id, index_text, value_text, line, col
                ));
            }
            Statement::FieldStore(id, path, fty, value, base_ty, field_move) => {
                let value_text = self.expression_text(value);
                let access = if matches!(base_ty, Type::StructMut(_)) {
                    "->"
                } else {
                    "."
                };
                let path_text = field_path_text(path);
                let moved = field_move
                    .as_ref()
                    .map(|field_move| {
                        format!(
                            " (forfeit v{}.{}: {})",
                            field_move.source,
                            field_path_text(&field_move.path),
                            field_move.field_ty().name(self.ctx)
                        )
                    })
                    .unwrap_or_default();
                self.line(&format!(
                    "v{}{}{} = {} (field {}){}",
                    id,
                    access,
                    path_text,
                    value_text,
                    fty.name(self.ctx),
                    moved
                ));
            }
            Statement::Sort(id, elem_ty, line, col) => {
                self.line(&format!(
                    "sort v{} ({}) @ {}:{}",
                    id,
                    elem_ty.name(self.ctx),
                    line,
                    col
                ));
            }
            Statement::Reverse(id, elem_ty, line, col) => {
                self.line(&format!(
                    "reverse v{} ({}) @ {}:{}",
                    id,
                    elem_ty.name(self.ctx),
                    line,
                    col
                ));
            }
            Statement::VecSwap(id, elem_ty, first, second, line, col) => {
                let a = self.expression_text(first);
                let b = self.expression_text(second);
                self.line(&format!(
                    "swap v{} {} {} ({}) @ {}:{}",
                    id,
                    elem_ty.name(self.ctx),
                    a,
                    b,
                    line,
                    col
                ));
            }
            Statement::VecInsert(id, index, value, elem_ty, line, col) => {
                let at = self.expression_text(index);
                let placed = self.expression_text(value);
                self.line(&format!(
                    "insert v{} {} {} ({}) @ {}:{}",
                    id,
                    at,
                    placed,
                    elem_ty.name(self.ctx),
                    line,
                    col
                ));
            }
            Statement::VecRemoveAt(id, index, elem_ty, line, col) => {
                let at = self.expression_text(index);
                self.line(&format!(
                    "remove_at v{} {} ({}) @ {}:{}",
                    id,
                    at,
                    elem_ty.name(self.ctx),
                    line,
                    col
                ));
            }
            Statement::Print(printed) => {
                let text = match printed {
                    Printed::Expr(e) => self.expression_text(e),
                    Printed::Text(t) => format!("{:?}", t),
                };
                self.line(&format!("print {}", text));
            }
            Statement::Assert(cond, line, col) => {
                let cond_text = self.expression_text(cond);
                self.line(&format!("assert {} @ {}:{}", cond_text, line, col));
            }
            Statement::If(cond, yes, no) => {
                let cond_text = self.expression_text(cond);
                self.line(&format!("if {} {{", cond_text));
                self.nested(|this| this.statements(yes));
                self.line("} else {");
                self.nested(|this| this.statements(no));
                self.line("}");
            }
            Statement::While(cond, body) => {
                let cond_text = self.expression_text(cond);
                self.line(&format!("while {} {{", cond_text));
                self.nested(|this| this.statements(body));
                self.line("}");
            }
            Statement::For(var, container, body, line, col, label) => {
                self.line(&format!(
                    "for v{} in v{} @ {}:{} (label #{}) {{",
                    var, container, line, col, label
                ));
                self.nested(|this| this.statements(body));
                self.line("}");
            }
            Statement::ForTokens(var, base, body, line, col, label) => {
                self.line(&format!(
                    "for v{} in tokens of v{} @ {}:{} (label #{}) {{",
                    var, base, line, col, label
                ));
                self.nested(|this| this.statements(body));
                self.line("}");
            }
            Statement::Match(subject, ty, arms) => {
                self.line(&format!("match v{} ({}) {{", subject, ty.name(self.ctx)));
                self.nested(|this| {
                    for arm in arms {
                        let bindings = arm
                            .bindings
                            .iter()
                            .map(|(id, t, path)| {
                                let p = path
                                    .iter()
                                    .map(|(v, f)| format!("{v}.{f}"))
                                    .collect::<Vec<_>>()
                                    .join(".");
                                format!("v{}: {}#{}", id, t.name(this.ctx), p)
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        let head = match &arm.pattern {
                            CompiledPattern::Wildcard => "_".to_owned(),
                            CompiledPattern::Binding => "_".to_owned(),
                            CompiledPattern::Variant { variant, .. } => {
                                format!("variant #{variant}")
                            }
                        };
                        this.line(&format!("{head} ({bindings}) => {{"));
                        this.nested(|inner| inner.statements(&arm.body));
                        this.line("}");
                    }
                });
                self.line("}");
            }
            Statement::MapPut(place, key, value, line, col) => {
                let place_text = self.map_place_text(place);
                let key_text = self.expression_text(key);
                let value_text = self.expression_text(value);
                self.line(&format!(
                    "{}[{}] = {} @ {}:{}",
                    place_text, key_text, value_text, line, col
                ));
            }
            // CFG-only (M2.3): a match arm's payload binding, printed where
            // the lowering placed it — the top of the arm's block.
            Statement::ResetTokens(cursor, iteration) => {
                self.line(&format!("v{iteration} = restart token cursor v{cursor}"))
            }
            Statement::AdvanceTokens(_, cursor, element, advanced) => {
                self.line(&format!(
                    "v{advanced}: bool = advance cursor v{cursor} into v{element}"
                ));
            }
            Statement::TakePropagationPayload(subject, ty, variant, _, binding) => {
                let destination = match binding {
                    Some((id, ty)) => format!(" into v{id}: {}", ty.name(self.ctx)),
                    None => " and discard it".to_owned(),
                };
                let variant_name = if *variant == 0 { "success" } else { "failure" };
                self.line(&format!(
                    "take {variant_name} payload of v{subject}: {}{destination}",
                    ty.name(self.ctx)
                ));
            }
            Statement::BindPayload(bid, subject, path, ty) => {
                let p = path
                    .iter()
                    .map(|(v, f)| format!("#{v}.#{f}"))
                    .collect::<Vec<_>>()
                    .join(".");
                self.line(&format!(
                    "bind v{bid} = payload {p} of v{subject} ({})",
                    ty.name(self.ctx)
                ));
            }
            Statement::Propagate(expr, ty, ok_types, binding, frees, target) => {
                let expr_text = self.expression_text(expr);
                let bound = match binding {
                    Some((id, t)) => format!(" bind v{}: {}", id, t.name(self.ctx)),
                    None => String::new(),
                };
                let oks = ok_types
                    .iter()
                    .map(|t| t.name(self.ctx))
                    .collect::<Vec<_>>()
                    .join(", ");
                let drops = self.frees_text(frees);
                let conversion = match target {
                    PropagationTarget::Same => String::new(),
                    PropagationTarget::ErrorContextFromString {
                        target_ty, context, ..
                    } => {
                        format!(
                            " convert to {} with context '{}'",
                            target_ty.name(self.ctx),
                            context
                        )
                    }
                    PropagationTarget::FromFn {
                        target_ty, fn_id, ..
                    } => {
                        format!(" convert to {} via fn#{fn_id}", target_ty.name(self.ctx))
                    }
                };
                self.line(&format!(
                    "propagate {} ({}) -> {}{}{}{}",
                    expr_text,
                    oks,
                    ty.name(self.ctx),
                    conversion,
                    bound,
                    drops
                ));
            }
            Statement::Break => self.line("break"),
            Statement::Continue(depth) => {
                self.line(&format!("continue (depth {})", depth.unwrap_or(0)))
            }
            Statement::Exit(code, frees) => {
                let code_text = self.expression_text(code);
                let drops = self.frees_text(frees);
                self.line(&format!("exit {}{}", code_text, drops));
            }
            Statement::Frees(owned) => {
                // The lowering can attach an empty release list on paths with
                // nothing owned; printing it would be noise. The list is the
                // content itself — `frees_text` is for annotations.
                if owned.is_empty() {
                    return;
                }
                let list = owned
                    .iter()
                    .map(|(id, t)| format!("v{}: {}", id, t.name(self.ctx)))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.line(&format!("release {}", list));
            }
            Statement::Unsafe(inner) | Statement::Defer(inner) => {
                self.line(if matches!(statement, Statement::Defer(_)) { "defer {" } else { "unsafe {" });
                self.indent += 1;
                for statement in inner {
                    self.statement(statement);
                }
                self.indent -= 1;
                self.line("}");
            }
            Statement::PtrStore(id, value, ..) => {
                let value_text = self.expression_text(value);
                self.line(&format!("*v{id} = {}", value_text));
            }
            Statement::LoopBorrow(guard, container, line, col) => {
                let container_text = self.expression_text(container);
                self.line(&format!(
                    "loop-borrow v{guard} = {container_text} @ {line}:{col}"
                ));
            }
            Statement::LoopRelease(guard) => {
                self.line(&format!("loop-release v{guard}"));
            }
        }
    }
}
