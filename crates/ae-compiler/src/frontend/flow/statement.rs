use super::*;

// Lower one statement; returns the continuation block and whether every
// path through it ended unconditionally.
pub(super) fn lower_statement<'a>(
    statement: &'a Statement,
    current: usize,
    lowering: &mut Lowering<'a>,
) -> (usize, bool) {
    match statement {
        Statement::If(cond, yes, no) => {
            let then_block = lowering.new_block();
            let else_block = lowering.new_block();
            lower_condition(cond, current, then_block, else_block, lowering);
            let (after_then, ended_then) = lower_statements(yes, then_block, lowering);
            let (after_else, ended_else) = lower_statements(no, else_block, lowering);
            let joined = join(after_then, after_else, lowering);
            // The join is a continuation only when some arm continues.
            (joined, ended_then && ended_else)
        }
        Statement::While(cond, body) => {
            // The head is a dedicated block holding only the condition's
            // branch. Making `current` the head would send every `continue`
            // — and the body's back edge — through the statements *before*
            // the loop, re-running them each iteration (a `var i = 0` in the
            // same block would reset the counter forever).
            let head = lowering.new_block();
            lowering.block(current).terminator = CfgTerminator::Goto(head);
            let body_block = lowering.new_block();
            let exit = lowering.new_block();
            lower_condition(cond, head, body_block, exit, lowering);
            lowering.loop_exits.push(exit);
            lowering.loop_continues.push(head);
            let (after_body, _) = lower_statements(body, body_block, lowering);
            lowering.loop_exits.pop();
            lowering.loop_continues.pop();
            redirect(after_body, head, lowering);
            // The exit is a continuation whatever the body did.
            (exit, false)
        }
        Statement::For(var, end_var, body, _label, line, col) => {
            // A counted loop lowers into its full shape (M2.3): a head whose
            // branch is the real `counter < limit` test, a body, and a step
            // block that carries the hidden checked increment — the landing
            // `continue` targets, matching the tree's `ae_next_{label}`.
            // The parser declares both slots as i64 and bounds evaluate once
            // before the loop, so the head re-reads them each iteration.
            let head = lowering.new_block();
            lowering.block(current).terminator = CfgTerminator::Goto(head);
            let body_block = lowering.new_block();
            let step = lowering.new_block();
            let exit = lowering.new_block();
            let condition = Expr::Binary(
                Box::new(Expr::Variable(*var, Type::Int(IntTy::I64), *line, *col)),
                Kind::Less,
                Box::new(Expr::Variable(*end_var, Type::Int(IntTy::I64), *line, *col)),
                *line,
                *col,
                Type::Bool,
            );
            lowering.block(head).terminator = CfgTerminator::Branch(condition, body_block, exit);
            lowering.loop_exits.push(exit);
            lowering.loop_continues.push(step);
            let (after_body, _) = lower_statements(body, body_block, lowering);
            lowering.loop_exits.pop();
            lowering.loop_continues.pop();
            redirect(after_body, step, lowering);
            // The increment is the tree's own statement shape: an Assign of
            // `counter + 1` at the For's position, so the checked-add
            // diagnostic points at the loop header like the tree backend's.
            let increment = Expr::Binary(
                Box::new(Expr::Variable(*var, Type::Int(IntTy::I64), *line, *col)),
                Kind::Plus,
                Box::new(Expr::Number(1)),
                *line,
                *col,
                Type::Int(IntTy::I64),
            );
            lowering
                .block(step)
                .statements
                .push(Statement::Assign(*var, increment, false, *line, *col));
            lowering.block(step).terminator = CfgTerminator::Goto(head);
            (exit, false)
        }
        Statement::ForTokens(cursor, element, body, ..) => {
            let iteration = lowering.synthetic_local();
            lowering
                .block(current)
                .statements
                .push(Statement::ResetTokens(*cursor, iteration));
            let head = lowering.new_block();
            lowering.block(current).terminator = CfgTerminator::Goto(head);
            let body_block = lowering.new_block();
            let exit = lowering.new_block();
            let advanced = lowering.synthetic_local();
            lowering
                .block(head)
                .statements
                .push(Statement::AdvanceTokens(
                    *cursor, iteration, *element, advanced,
                ));
            let has_element = Expr::Variable(advanced, Type::Bool, 0, 0);

            lowering.block(head).terminator = CfgTerminator::Branch(has_element, body_block, exit);
            lowering.loop_exits.push(exit);
            lowering.loop_continues.push(head);
            let (after_body, _) = lower_statements(body, body_block, lowering);
            lowering.loop_exits.pop();
            lowering.loop_continues.pop();
            redirect(after_body, head, lowering);
            (exit, false)
        }
        Statement::Match(subject, ty, arms) => {
            if !matches!(*ty, Type::Enum(_, _)) {
                // The statement tree guarantees an enum subject; the arm is a
                // defensive default that the validator would flag.
                return (current, false);
            }
            let mut arm_blocks = Vec::with_capacity(arms.len());
            let mut joins = Vec::new();
            let mut all_ended = true;
            for arm in arms {
                let block = lowering.new_block();
                for (bid, pty, path) in &arm.bindings {
                    lowering
                        .block(block)
                        .statements
                        .push(Statement::BindPayload(*bid, *subject, path.clone(), *pty));
                }
                let (after, ended) = lower_statements(&arm.body, block, lowering);
                arm_blocks.push(block);
                joins.push((after, ended));
                all_ended = all_ended && ended;
            }
            let rows: Vec<MatchRow<'_>> = arms
                .iter()
                .enumerate()
                .map(|(idx, arm)| MatchRow {
                    tests: vec![(Vec::new(), &arm.pattern)],
                    arm_block: arm_blocks[idx],
                })
                .collect();
            lower_match_matrix(*subject, &rows, current, lowering);
            // Every continuing arm converges here, like an `if`'s join: code
            // after the match — and the enclosing loop's back edge — lives in
            // the join block, not in whichever arm happened to be first.
            let joined = join_all(&joins, lowering);
            (joined, all_ended)
        }
        Statement::Unsafe(stmts) => {
            let (after, ended) = lower_statements(stmts, current, lowering);
            (after, ended)
        }
        _ => lower_non_branch(statement, current, lowering),
    }
}

// Avoid reserving space for propagation and exit temporaries at every
// nesting level while descending into structured control flow.
fn lower_non_branch(
    statement: &Statement,
    current: usize,
    lowering: &mut Lowering,
) -> (usize, bool) {
    match statement {
        Statement::Declare(id, value) if is_short_circuit(value) => {
            let (join, value) = lower_boolean_value(value, current, lowering);
            lowering
                .block(join)
                .statements
                .push(Statement::Declare(*id, value));
            (join, false)
        }
        Statement::Assign(id, value, release_old, line, column) if is_short_circuit(value) => {
            let (join, value) = lower_boolean_value(value, current, lowering);
            lowering
                .block(join)
                .statements
                .push(Statement::Assign(*id, value, *release_old, *line, *column));
            (join, false)
        }
        Statement::Propagate(value, ty, fields, binding, frees, target) => {
            let Type::Enum(_, layout) = *ty else {
                unreachable!("propagation requires an enum")
            };
            // Source locals use dense increasing IDs. Compiler-generated slots
            // occupy the opposite end of the ID space.
            let subject = lowering.synthetic_local();
            let success = lowering.new_block();
            let failure = lowering.new_block();
            let entry = lowering.block(current);
            entry
                .statements
                .push(Statement::Declare(subject, value.clone()));
            entry.terminator = CfgTerminator::Switch(
                subject,
                Vec::new(),
                layout,
                vec![(0, success), (1, failure)],
                None,
            );
            let failure = run_deferred(0, failure, lowering);
            if !frees.is_empty() {
                lowering
                    .block(failure)
                    .statements
                    .push(Statement::Frees(frees.clone()));
            }
            match target {
                PropagationTarget::Same => {
                    lowering.block(failure).terminator =
                        CfgTerminator::Return(Expr::Variable(subject, *ty, 0, 0));
                }
                PropagationTarget::ErrorContextFromString {
                    target_ty,
                    target_error,
                    struct_id,
                    context,
                } => {
                    let Type::Enum(target_name, target_eid) = *target_ty else {
                        unreachable!("the parser admits only result-shaped conversion targets");
                    };
                    let message = lowering.synthetic_local();
                    let error = lowering.synthetic_local();
                    let converted = lowering.synthetic_local();
                    let failed = lowering.block(failure);
                    failed.statements.push(Statement::TakePropagationPayload(
                        subject,
                        *ty,
                        1,
                        vec![Type::String],
                        Some((message, Type::String)),
                    ));
                    failed.statements.push(Statement::Declare(
                        error,
                        Expr::StructLit(
                            *struct_id,
                            vec![
                                Expr::Number(0),
                                Expr::Variable(message, Type::String, 0, 0),
                                Expr::StrLit(context.clone(), 0, 0),
                            ],
                        ),
                    ));
                    failed.statements.push(Statement::Declare(
                        converted,
                        Expr::EnumLit(
                            target_name,
                            target_eid,
                            1,
                            vec![Expr::Variable(error, *target_error, 0, 0)],
                        ),
                    ));
                    failed.terminator =
                        CfgTerminator::Return(Expr::Variable(converted, *target_ty, 0, 0));
                }
                PropagationTarget::FromFn {
                    target_ty,
                    target_error,
                    source_error,
                    fn_id,
                } => {
                    let Type::Enum(target_name, target_eid) = *target_ty else {
                        unreachable!("the parser admits only result-shaped conversion targets");
                    };
                    let raw = lowering.synthetic_local();
                    let error = lowering.synthetic_local();
                    let converted = lowering.synthetic_local();
                    let failed = lowering.block(failure);
                    failed.statements.push(Statement::TakePropagationPayload(
                        subject,
                        *ty,
                        1,
                        vec![*source_error],
                        Some((raw, *source_error)),
                    ));
                    failed.statements.push(Statement::Declare(
                        error,
                        Expr::Call(
                            *fn_id,
                            vec![Argument::Value(Expr::Variable(raw, *source_error, 0, 0))],
                            *target_error,
                            0,
                            0,
                        ),
                    ));
                    failed.statements.push(Statement::Declare(
                        converted,
                        Expr::EnumLit(
                            target_name,
                            target_eid,
                            1,
                            vec![Expr::Variable(error, *target_error, 0, 0)],
                        ),
                    ));
                    failed.terminator =
                        CfgTerminator::Return(Expr::Variable(converted, *target_ty, 0, 0));
                }
            }
            lowering
                .block(success)
                .statements
                .push(Statement::TakePropagationPayload(
                    subject,
                    *ty,
                    0,
                    fields.clone(),
                    *binding,
                ));
            (success, false)
        }
        Statement::Print(Printed::Expr(value)) if is_short_circuit(value) => {
            let (join, value) = lower_boolean_value(value, current, lowering);
            lowering
                .block(join)
                .statements
                .push(Statement::Print(Printed::Expr(value)));
            (join, false)
        }
        Statement::Assert(value, line, column) if is_short_circuit(value) => {
            let (join, value) = lower_boolean_value(value, current, lowering);
            lowering
                .block(join)
                .statements
                .push(Statement::Assert(value, *line, *column));
            (join, false)
        }
        Statement::Return(expr, frees) => {
            let (current, value) = lower_exit_operand(expr, current, lowering);
            // The release annotations ride the return: they are statements
            // the lowering keeps in order, then the return edge.
            let current = run_deferred(0, current, lowering);
            if !frees.is_empty() {
                lowering
                    .block(current)
                    .statements
                    .push(Statement::Frees(frees.clone()));
            }
            lowering.block(current).terminator = CfgTerminator::Return(value);
            (lowering.new_block(), true)
        }
        Statement::ReturnField {
            value: expr,
            field_move,
            frees,
        } => {
            // ADR-0250: materialize the moved field into a synthetic local
            // (the DeclareFromField statement performs the field forfeit),
            // run the scope releases, then return that local. The MIR and
            // pure-MIR backends see the same statement shapes a `let` field
            // move produces.
            let temp = lowering.synthetic_local();
            lowering
                .block(current)
                .statements
                .push(Statement::DeclareFromField {
                    dest: temp,
                    value: expr.clone(),
                    field_move: field_move.clone(),
                });
            let current = run_deferred(0, current, lowering);
            if !frees.is_empty() {
                lowering
                    .block(current)
                    .statements
                    .push(Statement::Frees(frees.clone()));
            }
            lowering.block(current).terminator =
                CfgTerminator::Return(Expr::Variable(temp, field_move.field_ty(), 0, 0));
            (lowering.new_block(), true)
        }
        Statement::Exit(code, frees) => {
            let (current, value) = lower_exit_operand(code, current, lowering);
            let current = run_deferred(0, current, lowering);
            if !frees.is_empty() {
                lowering
                    .block(current)
                    .statements
                    .push(Statement::Frees(frees.clone()));
            }
            lowering.block(current).terminator = CfgTerminator::Exit(value);
            (lowering.new_block(), true)
        }
        // An `unsafe` block is a scoping container (M2.12 slice 1): its inner
        // statements lower inline, like the branches of an `if` minus the
        // branch, so the graph and every pass over it see flat statements.
        Statement::Break => {
            let Some(exit) = lowering.loop_exits.last().copied() else {
                // The parser rejects break outside loops; the arm is a guard.
                lowering.block(current).terminator = CfgTerminator::Unreachable;
                return (lowering.new_block(), true);
            };
            lowering.block(current).terminator = CfgTerminator::Goto(exit);
            (lowering.new_block(), true)
        }
        Statement::Continue(depth) => {
            let index = match depth {
                Some(d) if *d > 0 && *d <= lowering.loop_continues.len() => {
                    lowering.loop_continues.len() - *d
                }
                _ => lowering.loop_continues.len().saturating_sub(1),
            };
            let Some(head) = lowering.loop_continues.get(index).copied() else {
                lowering.block(current).terminator = CfgTerminator::Unreachable;
                return (lowering.new_block(), true);
            };
            lowering.block(current).terminator = CfgTerminator::Goto(head);
            (lowering.new_block(), true)
        }
        // Every other non-control statement stays whole in the current block.
        other => {
            lowering.block(current).statements.push(other.clone());
            (current, false)
        }
    }
}
