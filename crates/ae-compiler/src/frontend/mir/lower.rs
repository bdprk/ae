//! CFG-to-legacy-MIR lowering for functions, blocks, statements, expressions, and intrinsics.

use std::rc::Rc;

use super::types::{expr_type, map_kind_type, vector_type};
use super::{MirBinding, MirBlock, MirFunction, MirLowering, MirOperand, MirPlace, MirRvalue, SourceSpan};
use crate::frontend::cfg::{CfgBlock, build_cfg};
use crate::frontend::{
    Argument, CompileContext, Expr, Function, IntTy, Kind, MATH_FNS, MapPlace, Printed, Statement,
    Type,
};

mod expr_intrinsic;
use expr_intrinsic::expr_intrinsic;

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
            bindings.push(MirBinding { owner: 0, target, rvalue, span: SourceSpan::default() });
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
                span: SourceSpan::default(),
                owner: 0,
                target: temp,
                rvalue: MirRvalue::Intrinsic(name, operands, Type::Int(IntTy::I64)),
            });
        }
    }
}

// The source position of a builtin expression that materialises a temporary,
// plus the base variable's position for the container readers whose moved
// probe reports the variable occurrence.
fn expr_source_span(expr: &Expr) -> SourceSpan {
    let variable = |e: &Expr| match e {
        Expr::Variable(_, _, line, col) => (*line, *col),
        _ => (0, 0),
    };
    match expr {
        Expr::Len(inner, line, col) => {
            let (base_line, base_col) = variable(inner);
            SourceSpan { line: *line, col: *col, base_line, base_col }
        }
        Expr::Bytes(inner, line, col) => {
            let (base_line, base_col) = variable(inner);
            SourceSpan { line: *line, col: *col, base_line, base_col }
        }
        Expr::Slice(base, _, _, line, col) => {
            let (base_line, base_col) = variable(base);
            SourceSpan { line: *line, col: *col, base_line, base_col }
        }
        Expr::Neg(_, line, col) => SourceSpan { line: *line, col: *col, base_line: 0, base_col: 0 },
        _ => SourceSpan::default(),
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
        Expr::VecLit(values, ty, ..) => MirRvalue::VecNew(
            values
                .iter()
                .map(|v| lower_expr(v, bindings, lowering))
                .collect(),
            *ty,
        ),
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
                bindings.push(MirBinding {
                    span: SourceSpan::default(),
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

// The named intrinsic for a statement the C backend owns end to end, with
// one operand per slot and sub-expression. Sub-expressions decompose through
// the same helpers the structured statements use, so the operands are the
// rvalues the program computes.
fn statement_intrinsic(
    statement: &Statement,
    bindings: &mut Vec<MirBinding>,
    lowering: &mut MirLowering,
) -> (&'static str, Vec<MirOperand>) {
    match statement {
        Statement::Array(id, values, elem_ty) => {
            let mut operands = vec![MirOperand::Place(MirPlace::Local(
                *id,
                Type::ArrayOf(
                    lowering.ctx.find_array_elem(*elem_ty).unwrap_or(0),
                    values.len(),
                ),
            ))];
            operands.extend(values.iter().map(|v| lower_operand(v, bindings, lowering)));
            ("array", operands)
        }
        Statement::Store(id, len, index, value, _, _, elem_ty) => (
            "store",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    Type::ArrayOf(lowering.ctx.find_array_elem(*elem_ty).unwrap_or(0), *len),
                )),
                lower_operand(index, bindings, lowering),
                lower_operand(value, bindings, lowering),
            ],
        ),
        Statement::StrVecPush(id, value, ..) => (
            "push",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    vector_type(lowering.ctx, Type::String, false),
                )),
                lower_operand(value, bindings, lowering),
            ],
        ),
        Statement::GVecPush(id, value, elem_ty, ..) => (
            "push",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    vector_type(lowering.ctx, *elem_ty, false),
                )),
                lower_operand(value, bindings, lowering),
            ],
        ),
        Statement::StrVecPop(id, ..) => (
            "pop",
            vec![MirOperand::Place(MirPlace::Local(
                *id,
                vector_type(lowering.ctx, Type::String, false),
            ))],
        ),
        Statement::GVecPop(id, elem_ty, ..) => (
            "pop",
            vec![MirOperand::Place(MirPlace::Local(
                *id,
                vector_type(lowering.ctx, *elem_ty, false),
            ))],
        ),
        Statement::StrVecStore(id, index, value, ..) => (
            "store",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    vector_type(lowering.ctx, Type::String, false),
                )),
                lower_operand(index, bindings, lowering),
                lower_operand(value, bindings, lowering),
            ],
        ),
        Statement::GVecStore(id, index, value, elem_ty, ..) => (
            "store",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    vector_type(lowering.ctx, *elem_ty, false),
                )),
                lower_operand(index, bindings, lowering),
                lower_operand(value, bindings, lowering),
            ],
        ),
        Statement::SliceStore(id, index, value, elem_ty, ..) => (
            "slice_store",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    Type::SliceMut(lowering.ctx.find_slice_elem(*elem_ty).unwrap_or(0)),
                )),
                lower_operand(index, bindings, lowering),
                lower_operand(value, bindings, lowering),
            ],
        ),
        // The element type names the storage the sort/reverse runs over; the
        // backend picks its family from it (string bytes, i64, or f64 by the
        // documented total order).
        Statement::Sort(id, elem_ty, ..) => (
            "sort",
            vec![MirOperand::Place(MirPlace::Local(
                *id,
                vector_type(lowering.ctx, *elem_ty, false),
            ))],
        ),
        Statement::Reverse(id, elem_ty, ..) => (
            "reverse",
            vec![MirOperand::Place(MirPlace::Local(
                *id,
                vector_type(lowering.ctx, *elem_ty, false),
            ))],
        ),
        // `swap(v, i, j)`: the element kind names the family the legacy
        // runtime serves it from; the pure runtime has one implementation.
        Statement::VecSwap(id, elem_ty, first, second, ..) => (
            if *elem_ty == Type::String {
                "swap_strings"
            } else {
                "swap"
            },
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    vector_type(lowering.ctx, *elem_ty, false),
                )),
                lower_operand(first, bindings, lowering),
                lower_operand(second, bindings, lowering),
            ],
        ),
        // `insert(v, i, x)` / `remove_at(v, i)`: the element kind picks the
        // family's runtime function on the legacy path; the pure runtime has
        // one implementation per operation.
        Statement::VecInsert(id, index, value, elem_ty, ..) => (
            if *elem_ty == Type::String {
                "insert_strings"
            } else {
                "insert"
            },
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    vector_type(lowering.ctx, *elem_ty, false),
                )),
                lower_operand(index, bindings, lowering),
                lower_operand(value, bindings, lowering),
            ],
        ),
        Statement::VecRemoveAt(id, index, elem_ty, ..) => (
            if *elem_ty == Type::String {
                "remove_at_strings"
            } else {
                "remove_at"
            },
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    vector_type(lowering.ctx, *elem_ty, false),
                )),
                lower_operand(index, bindings, lowering),
            ],
        ),
        Statement::MapPut(place, key, value, ..) => (
            "put",
            vec![
                map_place_operand(place, bindings, lowering),
                lower_operand(key, bindings, lowering),
                lower_operand(value, bindings, lowering),
            ],
        ),
        Statement::Assert(condition, ..) => {
            ("assert", vec![lower_operand(condition, bindings, lowering)])
        }
        Statement::Print(Printed::Text(text)) => (
            "print",
            vec![MirOperand::Str(Rc::from(text.as_str()), 0, 0)],
        ),
        // The match subject rides the switch terminator, so the payload
        // binding's operands are the binding itself and the variant indices.
        Statement::BindPayload(bid, subject, path, ty) => {
            let mut ops = vec![
                MirOperand::Place(MirPlace::Local(*bid, *ty)),
                MirOperand::Int(*subject as i64),
            ];
            for (variant, index) in path {
                ops.push(MirOperand::Int(*variant as i64));
                ops.push(MirOperand::Int(*index as i64));
            }
            ("bind_payload", ops)
        }
        // The `?`'s error-path releases ride inside the statement (the C
        // backend emits them where the error path exits); the continuing
        // path's operand is the unwrapped expression.
        Statement::ResetTokens(cursor, iteration) => (
            "reset_tokens",
            vec![
                MirOperand::Place(MirPlace::Local(*iteration, Type::Tokens)),
                MirOperand::Place(MirPlace::Local(*cursor, Type::Tokens)),
            ],
        ),
        Statement::AdvanceTokens(_, cursor, element, advanced) => (
            "advance_tokens",
            vec![
                MirOperand::Place(MirPlace::Local(*cursor, Type::Tokens)),
                MirOperand::Place(MirPlace::Local(*element, Type::StrView)),
                MirOperand::Place(MirPlace::Local(*advanced, Type::Bool)),
            ],
        ),
        Statement::TakePropagationPayload(subject, ty, _, _, binding) => {
            let mut operands = vec![MirOperand::Place(MirPlace::Local(*subject, *ty))];
            if let Some((id, ty)) = binding {
                operands.push(MirOperand::Place(MirPlace::Local(*id, *ty)));
            }
            ("take_propagation_payload", operands)
        }
        Statement::Break => ("break", vec![]),
        Statement::Continue(label) => (
            "continue",
            label.iter().map(|l| MirOperand::Int(*l as i64)).collect(),
        ),
        // P2.4: vector operations on a struct's vector field. The receiver is
        // the field place; the value/index operands are the statement's own.
        Statement::VecPushField(id, field, base_ty, value, elem_ty, ..) => (
            "push_field",
            vec![
                field_vector_operand(*id, field, *base_ty, *elem_ty, lowering.ctx),
                lower_operand(value, bindings, lowering),
            ],
        ),
        Statement::VecPopField(id, field, base_ty, elem_ty, ..) => (
            "pop_field",
            vec![field_vector_operand(
                *id,
                field,
                *base_ty,
                *elem_ty,
                lowering.ctx,
            )],
        ),
        Statement::VecStoreField(id, field, base_ty, index, value, elem_ty, ..) => (
            "store_field",
            vec![
                field_vector_operand(*id, field, *base_ty, *elem_ty, lowering.ctx),
                lower_operand(index, bindings, lowering),
                lower_operand(value, bindings, lowering),
            ],
        ),
        Statement::VecSortField(id, field, base_ty, elem_ty, reverse, ..) => (
            if *reverse {
                "reverse_field"
            } else {
                "sort_field"
            },
            vec![field_vector_operand(
                *id,
                field,
                *base_ty,
                *elem_ty,
                lowering.ctx,
            )],
        ),
        // Control shapes never survive into a MIR block; a bare placeholder
        // here is a tripwire, not a rendering.
        _ => ("stmt", vec![]),
    }
}

/// The receiver of a vector-field operation: `root.field` typed with the
/// field's vector type. The element type was interned when the field's type
/// spelling was parsed, so the lookup always answers.
fn field_vector_operand(
    id: usize,
    path: &[(String, Type)],
    base_ty: Type,
    elem_ty: Type,
    ctx: &CompileContext,
) -> MirOperand {
    let vector_ty = ctx
        .find_vector_elem(elem_ty)
        .map(Type::Vector)
        .unwrap_or(Type::Vector(0));
    let last = path.len().saturating_sub(1);
    let mut place = MirPlace::Local(id, base_ty);
    for (index, (name, ty)) in path.iter().enumerate() {
        let place_ty = if index == last { vector_ty } else { *ty };
        place = MirPlace::Field(Box::new(place), name.clone(), place_ty);
    }
    MirOperand::Place(place)
}

fn map_place_operand(
    place: &MapPlace,
    bindings: &mut Vec<MirBinding>,
    lowering: &mut MirLowering,
) -> MirOperand {
    match place {
        MapPlace::Var(id, kind) | MapPlace::VarBorrow(id, kind) => {
            MirOperand::Place(MirPlace::Local(*id, map_kind_type(kind, lowering.ctx)))
        }
        MapPlace::Field(id, name, kind) | MapPlace::FieldPtr(id, name, kind) => {
            MirOperand::Place(MirPlace::Field(
                Box::new(MirPlace::Local(*id, map_kind_type(kind, lowering.ctx))),
                name.clone(),
                map_kind_type(kind, lowering.ctx),
            ))
        }
        // A nested map field: the legacy MIR projection keeps only the field
        // names (the C emitter renders the chain), with the map type on the
        // final step.
        MapPlace::FieldPath(id, path, _, kind) => {
            let map_ty = map_kind_type(kind, lowering.ctx);
            let mut place = MirPlace::Local(*id, map_ty);
            for name in path {
                place = MirPlace::Field(Box::new(place), name.clone(), map_ty);
            }
            MirOperand::Place(place)
        }
        // An unbound deref chain (ADR-0245 rung 5): the deref expression
        // lowers as the operand (its own intrinsic renders the borrow).
        MapPlace::Pointer(expr, _) => lower_operand(expr, bindings, lowering),
    }
}

// A slice view or token cursor reads a string variable, or a string field of
// one; the field name rides along when present.
fn string_base_operand(id: usize, field: &Option<String>) -> MirOperand {
    match field {
        Some(name) => MirOperand::Place(MirPlace::Field(
            Box::new(MirPlace::Local(id, Type::String)),
            name.clone(),
            Type::String,
        )),
        None => MirOperand::Place(MirPlace::Local(id, Type::String)),
    }
}

#[cfg(test)]
mod emission_tests;
