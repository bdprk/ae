//! CFG-to-legacy-MIR lowering for functions, blocks, statements, expressions, and intrinsics.

use std::rc::Rc;

use super::types::{expr_type, vector_type};
use super::{MirBinding, MirBlock, MirFunction, MirLowering, MirOperand, MirPlace, MirRvalue, SourceSpan};
use crate::frontend::cfg::{CfgBlock, build_cfg};
use crate::frontend::{
    Argument, CompileContext, Expr, Function, IntTy, Kind, MATH_FNS, Printed, Statement,
    Type,
};

mod expr_intrinsic;
mod spans;
mod statements;
use expr_intrinsic::expr_intrinsic;
use spans::expr_source_span;
use statements::{map_place_operand, statement_intrinsic, string_base_operand};

// Lower the whole function: the CFG's blocks, each statement decomposed.
pub(in crate::frontend) fn lower_function(
    function: &Function,
    ctx: &CompileContext,
) -> MirFunction {
    let graph = build_cfg(function, ctx);
    let mut lowering = MirLowering { next_temp: 0, ctx };
    let blocks = graph
        .blocks
        .iter()
        .map(|block| lower_block(block, &mut lowering))
        .collect();
    MirFunction {
        id: function.id,
        is_main: function.is_main,
        params: function.params.clone(),
        returns: function.returns,
        blocks,
    }
}

fn lower_block(block: &CfgBlock, lowering: &mut MirLowering) -> MirBlock {
    let mut bindings = Vec::new();
    for (index, statement) in block.statements.iter().enumerate() {
        let start = bindings.len();
        lower_statement(statement, &mut bindings, lowering);
        for binding in &mut bindings[start..] {
            binding.owner = index;
        }
    }
    MirBlock {
        id: block.id,
        statements: block.statements.clone(),
        bindings,
        terminator: block.terminator.clone(),
    }
}

fn lower_statement(
    statement: &Statement,
    bindings: &mut Vec<MirBinding>,
    lowering: &mut MirLowering,
) {
    match statement {
        Statement::Declare(id, expr) => {
            let rvalue = lower_expr(expr, bindings, lowering);
            bindings.push(MirBinding {
                span: SourceSpan::default(),
                owner: 0,
                target: MirPlace::Local(*id, expr_type(expr, lowering.ctx)),
                rvalue,
            });
        }
        // ADR-0250: the destination binding is the same shape as a Declare;
        // the field-specific forfeit is emitted by the codegen and the
        // source's whole-struct release stays, releasing the remaining
        // fields exactly once.
        Statement::DeclareFromField {
            dest: id,
            value: expr,
            ..
        } => {
            let rvalue = lower_expr(expr, bindings, lowering);
            bindings.push(MirBinding {
                span: SourceSpan::default(),
                owner: 0,
                target: MirPlace::Local(*id, expr_type(expr, lowering.ctx)),
                rvalue,
            });
        }
        // ADR-0250 vector rung: the element read names the moved place; the
        // destination is the owned element type and the codegen forfeits only
        // the source slot.
        Statement::DeclareFromElement {
            dest: id,
            value: expr,
            element_move,
            ..
        } => {
            let rvalue = lower_expr(expr, bindings, lowering);
            bindings.push(MirBinding {
                span: SourceSpan::default(),
                owner: 0,
                target: MirPlace::Local(*id, element_move.elem_ty),
                rvalue,
            });
        }
        Statement::Assign(id, expr, _) => {
            let rvalue = lower_expr(expr, bindings, lowering);
            bindings.push(MirBinding {
                span: SourceSpan::default(),
                owner: 0,
                target: MirPlace::Local(*id, expr_type(expr, lowering.ctx)),
                rvalue,
            });
        }
        Statement::AssignFromField {
            dest: id,
            value: expr,
            ..
        } => {
            let rvalue = lower_expr(expr, bindings, lowering);
            bindings.push(MirBinding {
                span: SourceSpan::default(),
                owner: 0,
                target: MirPlace::Local(*id, expr_type(expr, lowering.ctx)),
                rvalue,
            });
        }
        Statement::FieldStore(id, path, fty, value, base_ty, _) => {
            let rvalue = lower_expr(value, bindings, lowering);
            let mut place = MirPlace::Local(*id, *base_ty);
            for (name, step_ty) in path {
                place = MirPlace::Field(Box::new(place), name.clone(), *step_ty);
            }
            let target = match place {
                MirPlace::Field(..) => place,
                local => MirPlace::Field(Box::new(local), String::new(), *fty),
            };
            bindings.push(MirBinding { owner: 0, target, rvalue, span: spans::field_store_value_span(value) });
        }
        Statement::Return(expr, _) | Statement::ReturnField { value: expr, .. } => {
            let rvalue = lower_expr(expr, bindings, lowering);
            let temp = lowering.fresh(expr_type(expr, lowering.ctx));
            bindings.push(MirBinding {
                span: SourceSpan::default(),
                owner: 0,
                target: temp,
                rvalue,
            });
        }
        Statement::Print(Printed::Expr(e @ (Expr::Number(_) | Expr::BoolLit(_) | Expr::CharLit(_)))) => {
            // Distinguish a literal print from an ordinary temporary assignment.
            let ty = expr_type(e, lowering.ctx);
            let operand = lower_operand(e, bindings, lowering);
            bindings.push(MirBinding {
                span: SourceSpan::default(),
                owner: 0,
                target: lowering.fresh(ty),
                rvalue: MirRvalue::Intrinsic("print_scalar", vec![operand], ty),
            });
        }
        Statement::Print(Printed::Expr(e)) => {
            // Every non-literal print is an explicit MIR effect over its
            // operand, so the MIR printer and the C emitter see the print even
            // when the optimizer folded the value to a constant.
            let ty = expr_type(e, lowering.ctx);
            let operand = lower_operand(e, bindings, lowering);
            let temp = lowering.fresh(ty);
            bindings.push(MirBinding {
                span: SourceSpan::default(),
                owner: 0,
                target: temp,
                rvalue: MirRvalue::Intrinsic("print_value", vec![operand], ty),
            });
        }
        Statement::Frees(list) => {
            // A release list renders as an intrinsic with one operand per
            // slot, so the printed graph shows exactly which releases
            // survived drop elaboration (M2.4) — the same lists the C
            // backend emits — instead of a bare stmt() placeholder.
            let operands = list
                .iter()
                .map(|(id, ty)| MirOperand::Place(MirPlace::Local(*id, *ty)))
                .collect();
            let temp = lowering.fresh(Type::Int(IntTy::I64));
            bindings.push(MirBinding {
                span: SourceSpan::default(),
                owner: 0,
                target: temp,
                rvalue: MirRvalue::Intrinsic("releases", operands, Type::Int(IntTy::I64)),
            });
        }
        other => {
            // Container updates, asserts, and the remaining statement shapes
            // render as named intrinsics with their slot and operands: the
            // MIR shows the operation the C backend owns end to end, without
            // inventing semantics for it. Control shapes (the CFG lowered
            // them into blocks and edges) keep the bare placeholder as a
            // tripwire: one should never reach a MIR block.
            let (name, operands) = statement_intrinsic(other, bindings, lowering);
            let temp = lowering.fresh(Type::Int(IntTy::I64));
            bindings.push(MirBinding {
                span: spans::statement_source_span(other),
                owner: 0,
                target: temp,
                rvalue: MirRvalue::Intrinsic(name, operands, Type::Int(IntTy::I64)),
            });
        }
    }
}

fn lower_expr(
    expr: &Expr,
    bindings: &mut Vec<MirBinding>,
    lowering: &mut MirLowering,
) -> MirRvalue {
    match expr {
        Expr::Number(n) => MirRvalue::Use(MirOperand::Int(*n)),
        Expr::FloatLit(x) => MirRvalue::Use(MirOperand::Float(*x)),
        Expr::BoolLit(b) => MirRvalue::Use(MirOperand::Bool(*b)),
        Expr::CharLit(c) => MirRvalue::Use(MirOperand::Char(*c)),
        Expr::Unit => MirRvalue::Use(MirOperand::Unit),
        Expr::StrLit(text, line, col) => {
            MirRvalue::Use(MirOperand::Str(Rc::from(text.as_str()), *line, *col))
        }
        Expr::Variable(id, ty, ..) => MirRvalue::Use(MirOperand::Place(MirPlace::Local(*id, *ty))),
        Expr::Field(base, fname, fty) => MirRvalue::Use(MirOperand::Place(MirPlace::Field(
            Box::new(base_place(base, bindings, lowering)),
            fname.clone(),
            *fty,
        ))),
        Expr::Binary(a, op, b, ..) if matches!(op, Kind::And | Kind::Or) => {
            // The right operand may trap or have side effects. Preserve its
            // source form, like a CFG condition, so it stays conditional.
            let lhs = lower_operand(a, bindings, lowering);
            MirRvalue::ShortCircuit(lhs, op.clone(), (**b).clone())
        }
        Expr::Binary(a, op, b, line, column, _) => {
            let lhs = lower_operand(a, bindings, lowering);
            let rhs = lower_operand(b, bindings, lowering);
            MirRvalue::Binary(lhs, op.clone(), rhs, expr_type(expr, lowering.ctx), *line, *column)
        }
        Expr::Call(id, args, ret) => {
            MirRvalue::Call(*id, lower_args(args, bindings, lowering), *ret)
        }
        Expr::FnCall(id, args, ret, _) => {
            MirRvalue::FnCall(*id, lower_args(args, bindings, lowering), *ret)
        }
        Expr::FnExprCall(callee, args, ret, _) => MirRvalue::FnExprCall(
            lower_operand(callee, bindings, lowering),
            lower_args(args, bindings, lowering),
            *ret,
        ),
        Expr::FnRef(id, _) => MirRvalue::Use(MirOperand::FnPtr(*id)),
        Expr::ClosureLit(cid) => MirRvalue::ClosureLit(*cid),
        // The decomposed view records the spawn as a named side effect over
        // its capture slots and callable; the C emission goes through the
        // statement's original expression (M2.3's whole-shape rule).
        Expr::Spawn(slots, callable, tid, ..) => {
            let mut operands: Vec<MirOperand> = slots
                .iter()
                .map(|slot| lower_operand(slot, bindings, lowering))
                .collect();
            operands.push(lower_operand(callable, bindings, lowering));
            MirRvalue::Intrinsic("thread_spawn", operands, Type::Thread(*tid))
        }
        Expr::Wait(handle, ret, ..) => MirRvalue::Intrinsic(
            "thread_wait",
            vec![lower_operand(handle, bindings, lowering)],
            *ret,
        ),
        Expr::StructLit(sid, values) => MirRvalue::Aggregate(
            *sid,
            values
                .iter()
                .map(|v| lower_expr(v, bindings, lowering))
                .collect(),
        ),
        Expr::EnumLit(name, eid, vidx, values) => MirRvalue::AdtAggregate(
            name,
            *eid,
            *vidx,
            values
                .iter()
                .map(|v| lower_expr(v, bindings, lowering))
                .collect(),
        ),
        Expr::VecLit(values, ty, line, column) => {
            let elem_ty = match *ty {
                Type::Vector(id) => lowering.ctx.vector_elem(id),
                _ => Type::Int(IntTy::I64),
            };
            MirRvalue::VecNew(
                values
                    .iter()
                    .map(|v| lower_expr(v, bindings, lowering))
                    .collect(),
                *ty,
                elem_ty,
                *line,
                *column,
            )
        }
        other => {
            // Built-in reads and conversions render as named intrinsics
            // with their operands; an unhandled shape keeps the bare
            // placeholder so a missing arm is visible, not silent.
            let (name, operands) = expr_intrinsic(other, bindings, lowering);
            let ty = expr_type(other, lowering.ctx);
            let temp = lowering.fresh(ty);
            bindings.push(MirBinding {
                span: expr_source_span(other),
                owner: 0,
                target: temp.clone(),
                rvalue: MirRvalue::Intrinsic(name, operands, ty),
            });
            MirRvalue::Use(MirOperand::Place(temp))
        }
    }
}

fn lower_operand(
    expr: &Expr,
    bindings: &mut Vec<MirBinding>,
    lowering: &mut MirLowering,
) -> MirOperand {
    match expr {
        Expr::Number(n) => MirOperand::Int(*n),
        Expr::FloatLit(x) => MirOperand::Float(*x),
        Expr::BoolLit(b) => MirOperand::Bool(*b),
        Expr::CharLit(c) => MirOperand::Char(*c),
        Expr::Unit => MirOperand::Unit,
        Expr::StrLit(text, line, col) => MirOperand::Str(Rc::from(text.as_str()), *line, *col),
        Expr::Variable(id, ty, ..) => MirOperand::Place(MirPlace::Local(*id, *ty)),
        other => {
            let rvalue = lower_expr(other, bindings, lowering);
            let temp = lowering.fresh(expr_type(other, lowering.ctx));
            bindings.push(MirBinding {
                span: SourceSpan::default(),
                owner: 0,
                target: temp.clone(),
                rvalue,
            });
            MirOperand::Place(temp)
        }
    }
}

fn base_place(base: &Expr, bindings: &mut Vec<MirBinding>, lowering: &mut MirLowering) -> MirPlace {
    match base {
        Expr::Variable(id, ty, ..) => MirPlace::Local(*id, *ty),
        Expr::Field(inner, fname, fty) => MirPlace::Field(
            Box::new(base_place(inner, bindings, lowering)),
            fname.clone(),
            *fty,
        ),
        other => {
            let rvalue = lower_expr(other, bindings, lowering);
            let temp = lowering.fresh(expr_type(other, lowering.ctx));
            bindings.push(MirBinding {
                span: SourceSpan::default(),
                owner: 0,
                target: temp.clone(),
                rvalue,
            });
            temp
        }
    }
}

fn lower_args(
    args: &[Argument],
    bindings: &mut Vec<MirBinding>,
    lowering: &mut MirLowering,
) -> Vec<MirOperand> {
    args.iter()
        .map(|arg| match arg {
            Argument::Value(e) => lower_operand(e, bindings, lowering),
            Argument::View(e) => {
                let value = lower_operand(e, bindings, lowering);
                if expr_type(e, lowering.ctx) == Type::StrView {
                    return value;
                }
                let target = lowering.fresh(Type::StrView);
                // The view's moved-string probe reports the variable occurrence.
                let span = match e {
                    Expr::Variable(_, _, line, col) => SourceSpan {
                        line: *line,
                        col: *col,
                        base_line: *line,
                        base_col: *col,
                    },
                    _ => SourceSpan::default(),
                };
                bindings.push(MirBinding {
                    span,
                    owner: 0,
                    target: target.clone(),
                    rvalue: MirRvalue::Intrinsic("string_view", vec![value], Type::StrView),
                });
                MirOperand::Place(target)
            }
            Argument::Borrow(slot, take_address) => MirOperand::Borrow {
                slot: *slot,
                take_address: *take_address,
            },
            Argument::FnPtr(id, _) => MirOperand::FnPtr(*id),
        })
        .collect()
}

#[cfg(test)]
mod emission_tests;
