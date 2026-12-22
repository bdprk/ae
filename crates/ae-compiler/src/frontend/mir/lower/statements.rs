//! Statement-level intrinsic lowering: container updates, asserts, token
//! iteration and the other statement shapes the C backend owns end to end.
//! Each statement renders as a named intrinsic whose operands are the rvalues
//! the program computes.

use super::{lower_operand, MirBinding};
use super::super::{MirLowering, MirOperand, MirPlace};
use super::super::types::{map_kind_type, vector_type};
use super::super::{Statement, Type};
use crate::frontend::{CompileContext, MapPlace, Printed};
use std::rc::Rc;

pub(super) // The named intrinsic for a statement the C backend owns end to end, with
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
pub(super) fn field_vector_operand(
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

pub(super) fn map_place_operand(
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
pub(super) fn string_base_operand(id: usize, field: &Option<String>) -> MirOperand {
    match field {
        Some(name) => MirOperand::Place(MirPlace::Field(
            Box::new(MirPlace::Local(id, Type::String)),
            name.clone(),
            Type::String,
        )),
        None => MirOperand::Place(MirPlace::Local(id, Type::String)),
    }
}
