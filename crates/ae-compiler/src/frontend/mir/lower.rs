//! CFG-to-legacy-MIR lowering for functions, blocks, statements, expressions, and intrinsics.

use std::rc::Rc;

use super::types::{expr_type, map_kind_type, vector_type};
use super::{MirBinding, MirBlock, MirFunction, MirLowering, MirOperand, MirPlace, MirRvalue};
use crate::frontend::cfg::{CfgBlock, build_cfg};
use crate::frontend::{
    Argument, CompileContext, Expr, Function, IntTy, Kind, MATH_FNS, MapPlace, Printed, Statement,
    Type,
};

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
    for statement in &block.statements {
        lower_statement(statement, &mut bindings, lowering);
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
                target: MirPlace::Local(*id, element_move.elem_ty),
                rvalue,
            });
        }
        Statement::Assign(id, expr, _) => {
            let rvalue = lower_expr(expr, bindings, lowering);
            bindings.push(MirBinding {
                target: MirPlace::Local(*id, expr_type(expr, lowering.ctx)),
                rvalue,
            });
        }
        Statement::FieldStore(id, path, fty, value, base_ty) => {
            let rvalue = lower_expr(value, bindings, lowering);
            let mut place = MirPlace::Local(*id, *base_ty);
            for (name, step_ty) in path {
                place = MirPlace::Field(Box::new(place), name.clone(), *step_ty);
            }
            let target = match place {
                MirPlace::Field(..) => place,
                local => MirPlace::Field(Box::new(local), String::new(), *fty),
            };
            bindings.push(MirBinding { target, rvalue });
        }
        Statement::Return(expr, _) | Statement::ReturnField { value: expr, .. } => {
            let rvalue = lower_expr(expr, bindings, lowering);
            let temp = lowering.fresh(expr_type(expr, lowering.ctx));
            bindings.push(MirBinding {
                target: temp,
                rvalue,
            });
        }
        Statement::Print(printed) => {
            if let Printed::Expr(e) = printed {
                let rvalue = lower_expr(e, bindings, lowering);
                let temp = lowering.fresh(expr_type(e, lowering.ctx));
                bindings.push(MirBinding {
                    target: temp,
                    rvalue,
                });
            }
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
        Expr::Binary(a, op, b, ..) => {
            let lhs = lower_operand(a, bindings, lowering);
            let rhs = lower_operand(b, bindings, lowering);
            MirRvalue::Binary(lhs, op.clone(), rhs, expr_type(expr, lowering.ctx))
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
        Statement::BindPayload(bid, _, path, ty) => {
            let mut ops = vec![MirOperand::Place(MirPlace::Local(*bid, *ty))];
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

// The named intrinsic for a built-in read or conversion, with one operand
// per input. Every arm mirrors what the C backend computes for the shape.
fn expr_intrinsic(
    expr: &Expr,
    bindings: &mut Vec<MirBinding>,
    lowering: &mut MirLowering,
) -> (&'static str, Vec<MirOperand>) {
    match expr {
        // M2.12 slice 2: the raw-pointer shapes ride the intrinsic path like
        // the built-in reads.
        Expr::BorrowAs(e, ..) => ("borrow_as_ptr", vec![lower_operand(e, bindings, lowering)]),
        Expr::DerefPtr(e, ..) => ("deref_ptr", vec![lower_operand(e, bindings, lowering)]),
        Expr::PtrOffset(e, c, bytewise, ..) => (
            if *bytewise {
                "byte_offset"
            } else {
                "ptr_offset"
            },
            vec![
                lower_operand(e, bindings, lowering),
                lower_operand(c, bindings, lowering),
            ],
        ),
        Expr::ScalarCast(e, ..) => ("scalar_cast", vec![lower_operand(e, bindings, lowering)]),
        Expr::IntMethod(kind, recv, arg, ..) => {
            let mut operands = vec![lower_operand(recv, bindings, lowering)];
            if let Some(arg) = arg {
                operands.push(lower_operand(arg, bindings, lowering));
            }
            (kind.mir_name(), operands)
        }
        Expr::PtrCast(e, mutable, _pointee_id, ..) => (
            if *mutable { "ptr_cast_mut" } else { "ptr_cast" },
            vec![lower_operand(e, bindings, lowering)],
        ),
        Expr::PtrNull(..) => ("ptr_null", vec![]),
        Expr::PtrIsNull(e) => ("ptr_is_null", vec![lower_operand(e, bindings, lowering)]),
        Expr::PtrDropInPlace(e, ..) => (
            "ptr_drop_in_place",
            vec![lower_operand(e, bindings, lowering)],
        ),
        Expr::PtrWrite(p, v, ..) => (
            "ptr_write",
            vec![
                lower_operand(p, bindings, lowering),
                lower_operand(v, bindings, lowering),
            ],
        ),
        Expr::Len(e, ..) => ("len", vec![lower_operand(e, bindings, lowering)]),
        Expr::Index(id, len, index, _, _, elem_ty) => (
            "index",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    Type::ArrayOf(lowering.ctx.find_array_elem(*elem_ty).unwrap_or(0), *len),
                )),
                lower_operand(index, bindings, lowering),
            ],
        ),
        Expr::VecIndex(id, index, _, _, borrowed, element) => {
            let vector = vector_type(lowering.ctx, *element, *borrowed);
            (
                "index",
                vec![
                    MirOperand::Place(MirPlace::Local(*id, vector)),
                    lower_operand(index, bindings, lowering),
                ],
            )
        }
        Expr::StrVecIndex(id, index, _, _, borrowed) => {
            let vector = vector_type(lowering.ctx, Type::String, *borrowed);
            (
                "index",
                vec![
                    MirOperand::Place(MirPlace::Local(*id, vector)),
                    lower_operand(index, bindings, lowering),
                ],
            )
        }
        Expr::VecIndexOf(base, index, _, _, _) => (
            "index_of",
            vec![
                lower_operand(base, bindings, lowering),
                lower_operand(index, bindings, lowering),
            ],
        ),
        Expr::SliceOf(slot, source, elem, ..) => (
            "slice_of",
            vec![MirOperand::Place(MirPlace::Local(
                *slot,
                match *source {
                    Type::Slice(_) => Type::Slice(lowering.ctx.find_slice_elem(*elem).unwrap_or(0)),
                    other => other,
                },
            ))],
        ),
        Expr::SliceIndex(slot, index, _, _, elem) => (
            "slice_index",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *slot,
                    Type::Slice(lowering.ctx.find_slice_elem(*elem).unwrap_or(0)),
                )),
                lower_operand(index, bindings, lowering),
            ],
        ),
        Expr::SliceRange(slot, source, elem, start, end, ..) => (
            "slice_range",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *slot,
                    match *source {
                        Type::Slice(_) => {
                            Type::Slice(lowering.ctx.find_slice_elem(*elem).unwrap_or(0))
                        }
                        other => other,
                    },
                )),
                lower_operand(start, bindings, lowering),
                lower_operand(end, bindings, lowering),
            ],
        ),
        Expr::Join(id, sep, ..) => (
            "join",
            vec![
                MirOperand::Place(MirPlace::Local(
                    *id,
                    vector_type(lowering.ctx, Type::String, false),
                )),
                lower_operand(sep, bindings, lowering),
            ],
        ),
        Expr::Split(base, sep, ..) => (
            "split",
            vec![
                lower_operand(base, bindings, lowering),
                lower_operand(sep, bindings, lowering),
            ],
        ),
        Expr::StrReplace(s, from, to, ..) => (
            "replace",
            vec![
                lower_operand(s, bindings, lowering),
                lower_operand(from, bindings, lowering),
                lower_operand(to, bindings, lowering),
            ],
        ),
        Expr::StrRepeat(s, n, ..) => (
            "repeat",
            vec![
                lower_operand(s, bindings, lowering),
                lower_operand(n, bindings, lowering),
            ],
        ),
        Expr::Args(..) => ("args", vec![]),
        Expr::ReadFile(path, ..) => ("read_file", vec![lower_operand(path, bindings, lowering)]),
        Expr::ReadFileBytes(path, offset, limit, ..) => (
            "read_file_bytes",
            vec![
                lower_operand(path, bindings, lowering),
                lower_operand(offset, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::WriteFile(path, text, ..) => (
            "write_file",
            vec![
                lower_operand(path, bindings, lowering),
                lower_operand(text, bindings, lowering),
            ],
        ),
        Expr::Bytes(e, ..) => ("bytes", vec![lower_operand(e, bindings, lowering)]),
        Expr::Contains(haystack, needle, ..) => (
            "contains",
            vec![
                lower_operand(haystack, bindings, lowering),
                lower_operand(needle, bindings, lowering),
            ],
        ),
        Expr::Slice(base, start, end, ..) => (
            "slice",
            vec![
                lower_operand(base, bindings, lowering),
                lower_operand(start, bindings, lowering),
                lower_operand(end, bindings, lowering),
            ],
        ),
        Expr::SliceView(id, field, start, end, ..) => (
            "slice_view",
            vec![
                string_base_operand(*id, field),
                lower_operand(start, bindings, lowering),
                lower_operand(end, bindings, lowering),
            ],
        ),
        Expr::Tokens(id, field, sep, ..) => (
            "tokens",
            vec![
                string_base_operand(*id, field),
                lower_operand(sep, bindings, lowering),
            ],
        ),
        Expr::ToF64(e, ..) => ("to_f64", vec![lower_operand(e, bindings, lowering)]),
        Expr::ToI64(e, ..) => ("to_i64", vec![lower_operand(e, bindings, lowering)]),
        Expr::FloatToString(e, ..) => (
            "float_to_string",
            vec![lower_operand(e, bindings, lowering)],
        ),
        Expr::StrEq(a, b, ..) => (
            "str_eq",
            vec![
                lower_operand(a, bindings, lowering),
                lower_operand(b, bindings, lowering),
            ],
        ),
        Expr::MapKeys(place, ..) => ("keys", vec![map_place_operand(place, bindings, lowering)]),
        Expr::MapValues(place, ..) => {
            ("values", vec![map_place_operand(place, bindings, lowering)])
        }
        // Native TCP (M4.4 first rung): the runtime owns the socket layer;
        // these intrinsics carry plain operands.
        Expr::TcpListen(port, ..) => ("tcp_listen", vec![lower_operand(port, bindings, lowering)]),
        Expr::TcpAccept(handle, ..) => (
            "tcp_accept",
            vec![lower_operand(handle, bindings, lowering)],
        ),
        Expr::TcpConnect(host, port, ..) => (
            "tcp_connect",
            vec![
                lower_operand(host, bindings, lowering),
                lower_operand(port, bindings, lowering),
            ],
        ),
        Expr::TlsConnect(host, port, ..) => (
            "tls_connect",
            vec![
                lower_operand(host, bindings, lowering),
                lower_operand(port, bindings, lowering),
            ],
        ),
        Expr::TlsSend(handle, data, ..) => (
            "tls_send",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(data, bindings, lowering),
            ],
        ),
        Expr::TlsRecv(handle, limit, ..) => (
            "tls_recv",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::TlsClose(handle, ..) => {
            ("tls_close", vec![lower_operand(handle, bindings, lowering)])
        }
        Expr::TcpSend(handle, data, ..) => (
            "tcp_send",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(data, bindings, lowering),
            ],
        ),
        Expr::TcpRecv(handle, limit, ..) => (
            "tcp_recv",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::TcpRecvExact(handle, limit, ..) => (
            "tcp_recv_exact",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::TcpRecvTimeout(handle, limit, wait, ..) => (
            "tcp_recv_timeout",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
                lower_operand(wait, bindings, lowering),
            ],
        ),
        Expr::TcpSetNonblocking(handle, on, ..) => (
            "tcp_set_nonblocking",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(on, bindings, lowering),
            ],
        ),
        Expr::TcpAcceptTimeout(handle, wait, ..) => (
            "tcp_accept_timeout",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(wait, bindings, lowering),
            ],
        ),
        Expr::TcpShutdownWrite(handle, ..) => (
            "tcp_shutdown_write",
            vec![lower_operand(handle, bindings, lowering)],
        ),
        Expr::UdpBind(port, ..) => ("udp_bind", vec![lower_operand(port, bindings, lowering)]),
        Expr::UdpPort(handle, ..) => ("udp_port", vec![lower_operand(handle, bindings, lowering)]),
        Expr::UdpSendTo(handle, host, port, text, ..) => (
            "udp_send_to",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(host, bindings, lowering),
                lower_operand(port, bindings, lowering),
                lower_operand(text, bindings, lowering),
            ],
        ),
        Expr::UdpRecvFrom(handle, limit, ..) => (
            "udp_recv_from",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::UdpRecvTimeout(handle, limit, wait, ..) => (
            "udp_recv_timeout",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
                lower_operand(wait, bindings, lowering),
            ],
        ),
        Expr::TcpWaitRead(handle, wait, ..) => (
            "tcp_wait_read",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(wait, bindings, lowering),
            ],
        ),
        Expr::TcpTryRecv(handle, limit, ..) => (
            "tcp_try_recv",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::TcpClose(handle, ..) => {
            ("tcp_close", vec![lower_operand(handle, bindings, lowering)])
        }
        Expr::TcpPort(handle, ..) => ("tcp_port", vec![lower_operand(handle, bindings, lowering)]),
        Expr::TcpRecvQueued(handle, ..) => (
            "tcp_recv_queued",
            vec![lower_operand(handle, bindings, lowering)],
        ),
        Expr::RunCommand(program, vid, ..) => (
            "run_command",
            vec![
                lower_operand(program, bindings, lowering),
                MirOperand::Place(MirPlace::Local(
                    *vid,
                    vector_type(lowering.ctx, Type::String, false),
                )),
            ],
        ),
        Expr::ToString(e, ..) => ("to_string", vec![lower_operand(e, bindings, lowering)]),
        Expr::Lines(e, ..) => ("lines", vec![lower_operand(e, bindings, lowering)]),
        Expr::CountLinesWith(text, pattern, ..) => (
            "count_lines_with",
            vec![
                lower_operand(text, bindings, lowering),
                lower_operand(pattern, bindings, lowering),
            ],
        ),
        Expr::TryReadFile(path, ..) => ("read_file", vec![lower_operand(path, bindings, lowering)]),
        Expr::TryReadLink(path, ..) => ("read_link", vec![lower_operand(path, bindings, lowering)]),
        Expr::TryRealPath(path, ..) => ("real_path", vec![lower_operand(path, bindings, lowering)]),
        Expr::TryListDir(path, ..) => ("list_dir", vec![lower_operand(path, bindings, lowering)]),
        Expr::PathExists(path, ..) => {
            ("path_exists", vec![lower_operand(path, bindings, lowering)])
        }
        Expr::PathIsDir(path, ..) => ("path_is_dir", vec![lower_operand(path, bindings, lowering)]),
        Expr::TryWriteFile(path, text, ..) => (
            "write_file",
            vec![
                lower_operand(path, bindings, lowering),
                lower_operand(text, bindings, lowering),
            ],
        ),
        Expr::ParseInt(text, ..) => ("parse_int", vec![lower_operand(text, bindings, lowering)]),
        Expr::ParseF64(text, ..) => ("parse_f64", vec![lower_operand(text, bindings, lowering)]),
        Expr::PathJoin(a, b, ..) => (
            "path_join",
            vec![
                lower_operand(a, bindings, lowering),
                lower_operand(b, bindings, lowering),
            ],
        ),
        Expr::PathName(path, ..) => ("path_name", vec![lower_operand(path, bindings, lowering)]),
        Expr::PathParent(path, ..) => {
            ("path_parent", vec![lower_operand(path, bindings, lowering)])
        }
        Expr::TryFileInfo(path, ..) => ("file_info", vec![lower_operand(path, bindings, lowering)]),
        Expr::TryCopyFile(a, b, ..) => (
            "copy_file",
            vec![
                lower_operand(a, bindings, lowering),
                lower_operand(b, bindings, lowering),
            ],
        ),
        Expr::TryRenamePath(a, b, ..) => (
            "rename_path",
            vec![
                lower_operand(a, bindings, lowering),
                lower_operand(b, bindings, lowering),
            ],
        ),
        Expr::TryRemoveFile(path, ..) => {
            ("remove_file", vec![lower_operand(path, bindings, lowering)])
        }
        Expr::TryRemoveDir(path, ..) => {
            ("remove_dir", vec![lower_operand(path, bindings, lowering)])
        }
        Expr::TryCreateDir(path, ..) => {
            ("create_dir", vec![lower_operand(path, bindings, lowering)])
        }
        Expr::TrySymlink(target, link, ..) => (
            "symlink",
            vec![
                lower_operand(target, bindings, lowering),
                lower_operand(link, bindings, lowering),
            ],
        ),
        Expr::SetCwd(path, ..) => ("set_cwd", vec![lower_operand(path, bindings, lowering)]),
        Expr::MapNew(..) => ("map_new", vec![]),
        Expr::MapGet(place, key, ..) => (
            "map_get",
            vec![
                map_place_operand(place, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::MapHas(place, key, ..) => (
            "map_has",
            vec![
                map_place_operand(place, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::MapRemove(place, key, ..) => (
            "map_remove",
            vec![
                map_place_operand(place, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::MapInc(place, key, value, ..) => (
            "map_inc",
            vec![
                map_place_operand(place, bindings, lowering),
                lower_operand(key, bindings, lowering),
                lower_operand(value, bindings, lowering),
            ],
        ),
        Expr::Utf8Len(e, ..) => ("utf8_len", vec![lower_operand(e, bindings, lowering)]),
        Expr::Utf8Prefix(e, n, ..) => (
            "utf8_prefix",
            vec![
                lower_operand(e, bindings, lowering),
                lower_operand(n, bindings, lowering),
            ],
        ),
        Expr::Trim(e, ..) => ("trim", vec![lower_operand(e, bindings, lowering)]),
        Expr::StartsWith(a, b, ..) => (
            "starts_with",
            vec![
                lower_operand(a, bindings, lowering),
                lower_operand(b, bindings, lowering),
            ],
        ),
        Expr::EndsWith(a, b, ..) => (
            "ends_with",
            vec![
                lower_operand(a, bindings, lowering),
                lower_operand(b, bindings, lowering),
            ],
        ),
        Expr::TryAppendFile(path, text, ..) => (
            "append_file",
            vec![
                lower_operand(path, bindings, lowering),
                lower_operand(text, bindings, lowering),
            ],
        ),
        Expr::Env(name, ..) => ("env", vec![lower_operand(name, bindings, lowering)]),
        Expr::JsonGet(src, key, ..) => (
            "json_get",
            vec![
                lower_operand(src, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::JsonInt(src, key, ..) => (
            "json_int",
            vec![
                lower_operand(src, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::JsonBool(src, key, ..) => (
            "json_bool",
            vec![
                lower_operand(src, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::JsonLen(src, key, ..) => (
            "json_len",
            vec![
                lower_operand(src, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::JsonHas(src, key, ..) => (
            "json_has",
            vec![
                lower_operand(src, bindings, lowering),
                lower_operand(key, bindings, lowering),
            ],
        ),
        Expr::Find(text, pattern, ..) => (
            "find",
            vec![
                lower_operand(text, bindings, lowering),
                lower_operand(pattern, bindings, lowering),
            ],
        ),
        Expr::ReadStdin(..) => ("read_stdin", vec![]),
        Expr::Cwd(..) => ("cwd", vec![]),
        Expr::StrVecNew(..) => ("strvec_new", vec![]),
        Expr::F64VecNew(..) => ("f64vec_new", vec![]),
        Expr::TermRawOn(..) => ("term_raw_on", vec![]),
        Expr::TermRawOff(..) => ("term_raw_off", vec![]),
        Expr::TermCols(..) => ("term_cols", Vec::new()),
        Expr::TermRows(..) => ("term_rows", Vec::new()),
        Expr::TermReadKey(timeout, ..) => (
            "term_read_key",
            vec![lower_operand(timeout, bindings, lowering)],
        ),
        Expr::ProcSpawn(command, ..) => (
            "proc_spawn",
            vec![lower_operand(command, bindings, lowering)],
        ),
        Expr::ProcSpawnPty(command, ..) => (
            "proc_spawn_pty",
            vec![lower_operand(command, bindings, lowering)],
        ),
        Expr::ProcPtyResize(handle, rows, cols, ..) => (
            "proc_pty_resize",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(rows, bindings, lowering),
                lower_operand(cols, bindings, lowering),
            ],
        ),
        Expr::ProcRead(handle, which, limit, ..) => (
            "proc_read",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(which, bindings, lowering),
                lower_operand(limit, bindings, lowering),
            ],
        ),
        Expr::ProcWrite(handle, data, ..) => (
            "proc_write",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(data, bindings, lowering),
            ],
        ),
        Expr::ProcWait(handle, ..) => {
            ("proc_wait", vec![lower_operand(handle, bindings, lowering)])
        }
        Expr::ProcKill(handle, ..) => {
            ("proc_kill", vec![lower_operand(handle, bindings, lowering)])
        }
        Expr::ProcClose(handle, ..) => (
            "proc_close",
            vec![lower_operand(handle, bindings, lowering)],
        ),
        Expr::PluginOpen(path, ..) => {
            ("plugin_open", vec![lower_operand(path, bindings, lowering)])
        }
        Expr::PluginCall(handle, symbol, input, ..) => (
            "plugin_call",
            vec![
                lower_operand(handle, bindings, lowering),
                lower_operand(symbol, bindings, lowering),
                lower_operand(input, bindings, lowering),
            ],
        ),
        Expr::PluginClose(handle, ..) => (
            "plugin_close",
            vec![lower_operand(handle, bindings, lowering)],
        ),
        Expr::LockFile(path, exclusive, wait, ..) => (
            "lock_file",
            vec![
                lower_operand(path, bindings, lowering),
                lower_operand(exclusive, bindings, lowering),
                lower_operand(wait, bindings, lowering),
            ],
        ),
        Expr::UnlockFile(handle, ..) => (
            "unlock_file",
            vec![lower_operand(handle, bindings, lowering)],
        ),
        Expr::NowMs => ("now_ms", vec![]),
        Expr::NowS => ("now_s", vec![]),
        Expr::Neg(e, ..) => ("neg", vec![lower_operand(e, bindings, lowering)]),
        Expr::Not(e, ..) => ("not", vec![lower_operand(e, bindings, lowering)]),
        // The math calls are indexed into a name table; the printed name is
        // the source spelling, and the operands are the call's arguments.
        Expr::MathCall(index, args, ..) => {
            let mut operands: Vec<MirOperand> = args
                .iter()
                .map(|a| lower_operand(a, bindings, lowering))
                .collect();
            operands.insert(
                0,
                MirOperand::Str(Rc::from(MATH_FNS[*index as usize].0), 0, 0),
            );
            ("math", operands)
        }
        Expr::IntMathCall(kind, a, b, ..) => {
            // Integer math builtins (min/max/abs) on i64, distinct from the
            // f64 MathCall surface.
            let mut operands = vec![lower_operand(a, bindings, lowering)];
            if let Some(b) = b {
                operands.push(lower_operand(b, bindings, lowering));
            }
            (kind.name(), operands)
        }
        _ => ("expr", vec![]),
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
