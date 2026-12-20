//! MIR rvalue and binary operator emission into C expressions.

use std::collections::BTreeMap;

use ae_mir::{AggregateKind, BinOp, Body, Rvalue, UnOp};
use ae_ty::{DefId, FloatTy, TyKind};

use crate::CodegenError;
use crate::types::ModuleTypes;

use super::containers::map_family;
use super::operands::emit_operand;
use super::place::{emit_place, emit_place_at};

pub(in super::super) fn emit_rvalue(
    body: &Body,
    rvalue: &Rvalue,
    expected_ty: Option<TyKind>,
    types: &ModuleTypes,
    def_map: &BTreeMap<DefId, String>,
    span: Option<ae_span::Span>,
) -> Result<String, CodegenError> {
    match rvalue {
        Rvalue::Use(op) => emit_operand(body, op, types, def_map),
        Rvalue::Ref { place, .. } | Rvalue::AddressOf(place) => {
            // A borrow of an indexed place traps inside the place expression:
            // carry the borrow's own source position so the runtime names it.
            let place_expr = emit_place_at(body, place, types, None, span.as_ref())?;
            Ok(format!("((void *)&({place_expr}))"))
        }
        Rvalue::UnaryOp(op, operand) => {
            let expr = emit_operand(body, operand, types, def_map)?;
            let ty = types.infer_operand_ty(body, operand);
            match (op, ty) {
                (UnOp::Not, Some(TyKind::Bool)) => Ok(format!("(!({expr}))")),
                (UnOp::Not, Some(TyKind::Int(ity))) => {
                    let c_ty = ity.c_name();
                    Ok(format!("(({c_ty})(~({expr})))"))
                }
                (UnOp::Neg, Some(TyKind::Int(ity))) if ity.signed() => {
                    let (line, column) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
                    Ok(format!(
                        "ae_neg_{}({expr}, (size_t){line}, (size_t){column})",
                        ity.name()
                    ))
                }
                (UnOp::Neg, Some(TyKind::Float(_))) => Ok(format!("(-({expr}))")),
                _ => Err(CodegenError::UnsupportedType {
                    body_name: body.name.clone(),
                    detail: format!("unsupported unary op {op:?} on {ty:?}"),
                }),
            }
        }
        Rvalue::BinaryOp(op, lhs, rhs) => {
            let l_expr = emit_operand(body, lhs, types, def_map)?;
            let r_expr = emit_operand(body, rhs, types, def_map)?;
            let ty = types.infer_operand_ty(body, lhs);
            emit_binary(body, *op, ty, &l_expr, &r_expr, span)
        }
        Rvalue::Cast(kind, operand, target_ty) => {
            let expr = emit_operand(body, operand, types, def_map)?;
            let src_ty = types.infer_operand_ty(body, operand);
            let target_c_ty = types.c_type(*target_ty);
            if matches!(kind, ae_mir::CastKind::Misc) && matches!(src_ty, Some(TyKind::Bool)) {
                return Ok(format!("(({target_c_ty})(({expr}) ? 1 : 0))"));
            }
            if matches!(src_ty, Some(TyKind::Float(_)))
                && let TyKind::Int(ity) = target_ty
            {
                let width = ity.name();
                let (line, column) = span.as_ref().map(|s| (s.line, s.column)).unwrap_or((0, 0));
                return Ok(format!(
                    "ae_f64_to_{width}_trunc((double)({expr}), (size_t){line}, (size_t){column})"
                ));
            }
            if matches!(src_ty, Some(TyKind::Int(_))) && matches!(target_ty, TyKind::Char) {
                let (line, column) = span.as_ref().map(|s| (s.line, s.column)).unwrap_or((0, 0));
                return Ok(format!(
                    "ae_u32_to_char((uint32_t)({expr}), (size_t){line}, (size_t){column})"
                ));
            }
            Ok(format!("(({target_c_ty})({expr}))"))
        }
        Rvalue::Aggregate(kind, ops) => {
            let mut op_exprs = Vec::with_capacity(ops.len());
            for op in ops {
                op_exprs.push(emit_operand(body, op, types, def_map)?);
            }
            match kind {
                AggregateKind::Struct(id) => {
                    // An empty live name means a repr(C) struct: no hidden
                    // liveness flag participates in its layout.
                    let live = types
                        .drop_fns
                        .get(id)
                        .map(|(_, _, live)| live.as_str())
                        .filter(|live| !live.is_empty());
                    let mut fields: Vec<String> = op_exprs
                        .iter()
                        .enumerate()
                        .map(|(i, e)| format!(".f{i} = {e}"))
                        .collect();
                    if let Some(live) = live {
                        fields.push(format!(".{live} = true"));
                    }
                    if fields.is_empty() {
                        Ok(format!("((ae_struct_{id}){{ 0 }})"))
                    } else {
                        Ok(format!("((ae_struct_{id}){{ {} }})", fields.join(", ")))
                    }
                }
                AggregateKind::Closure(id) => {
                    if op_exprs.is_empty() {
                        Ok(format!("((ae_closure_{id}){{ 0 }})"))
                    } else {
                        let fields: Vec<String> = op_exprs
                            .iter()
                            .enumerate()
                            .map(|(i, e)| format!(".f{i} = {e}"))
                            .collect();
                        Ok(format!("((ae_closure_{id}){{ {} }})", fields.join(", ")))
                    }
                }
                AggregateKind::Enum(id, variant) => {
                    if op_exprs.is_empty() {
                        Ok(format!("((ae_enum_{id}){{ .tag = {variant} }})"))
                    } else {
                        let fields: Vec<String> = op_exprs
                            .iter()
                            .enumerate()
                            .map(|(i, e)| format!(".f{i} = {e}"))
                            .collect();
                        Ok(format!(
                            "((ae_enum_{id}){{ .tag = {variant}, .u = {{ .v{variant} = {{ {} }} }} }})",
                            fields.join(", ")
                        ))
                    }
                }
                AggregateKind::Array(_, _) => {
                    let arr_ty = expected_ty
                        .or_else(|| types.infer_rvalue_ty(body, rvalue))
                        .ok_or_else(|| CodegenError::UnsupportedType {
                            body_name: body.name.clone(),
                            detail: "cannot determine ArrayOf type for AggregateKind::Array"
                                .to_owned(),
                        })?;
                    let c_ty = types.c_type(arr_ty);
                    if op_exprs.is_empty() {
                        Ok(format!("(({c_ty}){{ 0 }})"))
                    } else {
                        Ok(format!(
                            "(({c_ty}){{ .data = {{ {} }} }})",
                            op_exprs.join(", ")
                        ))
                    }
                }
                AggregateKind::Tuple => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "AggregateKind::Tuple is not supported without a tuple TyKind"
                        .to_owned(),
                }),
            }
        }
        Rvalue::Len(place) => {
            let ty = types.infer_place_ty(body, place);
            match ty {
                Some(TyKind::ArrayOf(_, len)) => Ok(format!("((uintptr_t){len}ULL)")),
                Some(TyKind::String | TyKind::StrView) => {
                    let place_expr = emit_place(body, place, types, None)?;
                    Ok(format!("((uintptr_t)ae_str_len({place_expr}))"))
                }
                Some(TyKind::Vector(_)) => {
                    let place_expr = emit_place(body, place, types, None)?;
                    Ok(format!("((uintptr_t)ae_vec_len(&{place_expr}))"))
                }
                Some(TyKind::VectorRef(_)) => {
                    let place_expr = emit_place(body, place, types, ty)?;
                    Ok(format!("((uintptr_t)ae_vec_len({place_expr}))"))
                }
                Some(TyKind::MapOf(id)) => {
                    let place_expr = emit_place(body, place, types, None)?;
                    let family = map_family(types, id);
                    Ok(format!("((uintptr_t){family}_len(&{place_expr}))"))
                }
                Some(TyKind::MapRef(id)) => {
                    let place_expr = emit_place(body, place, types, ty)?;
                    let family = map_family(types, id);
                    Ok(format!("((uintptr_t){family}_len({place_expr}))"))
                }
                Some(TyKind::Slice(_) | TyKind::SliceMut(_)) => {
                    let place_expr = emit_place(body, place, types, None)?;
                    Ok(format!("((uintptr_t)ae_slice_len({place_expr}))"))
                }
                _ => Err(CodegenError::UnsupportedType {
                    body_name: body.name.clone(),
                    detail: format!("Rvalue::Len requires array or string, found {ty:?}"),
                }),
            }
        }
        Rvalue::Discriminant(place) => {
            let place_expr = emit_place(body, place, types, None)?;
            Ok(format!("((int64_t)({place_expr}.tag))"))
        }
    }
}

fn emit_binary(
    body: &Body,
    op: BinOp,
    ty: Option<TyKind>,
    l: &str,
    r: &str,
    span: Option<ae_span::Span>,
) -> Result<String, CodegenError> {
    let (line, column) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
    if op.is_comparison() {
        let cmp = match op {
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            _ => unreachable!(),
        };
        return Ok(format!("(({l}) {cmp} ({r}))"));
    }

    match ty {
        Some(TyKind::Int(ity)) => {
            let name = ity.name();
            let c_ty = ity.c_name();
            match op {
                BinOp::Add => Ok(format!(
                    "ae_add_{name}(({l}), ({r}), (size_t){line}, (size_t){column})"
                )),
                BinOp::Sub => Ok(format!(
                    "ae_sub_{name}(({l}), ({r}), (size_t){line}, (size_t){column})"
                )),
                BinOp::Mul => Ok(format!(
                    "ae_mul_{name}(({l}), ({r}), (size_t){line}, (size_t){column})"
                )),
                BinOp::Div => Ok(format!(
                    "ae_div_{name}(({l}), ({r}), (size_t){line}, (size_t){column})"
                )),
                BinOp::Rem => Ok(format!(
                    "ae_rem_{name}(({l}), ({r}), (size_t){line}, (size_t){column})"
                )),
                BinOp::Shl => Ok(format!(
                    "ae_shl_{name}(({l}), ({r}), (size_t){line}, (size_t){column})"
                )),
                BinOp::Shr => Ok(format!(
                    "ae_shr_{name}(({l}), ({r}), (size_t){line}, (size_t){column})"
                )),
                BinOp::BitAnd => Ok(format!("(({c_ty})(({l}) & ({r})))")),
                BinOp::BitOr => Ok(format!("(({c_ty})(({l}) | ({r})))")),
                BinOp::BitXor => Ok(format!("(({c_ty})(({l}) ^ ({r})))")),
                _ => unreachable!(),
            }
        }
        Some(TyKind::Bool) => match op {
            BinOp::BitAnd => Ok(format!("((bool)(({l}) & ({r})))")),
            BinOp::BitOr => Ok(format!("((bool)(({l}) | ({r})))")),
            BinOp::BitXor => Ok(format!("((bool)(({l}) ^ ({r})))")),
            _ => Err(CodegenError::UnsupportedType {
                body_name: body.name.clone(),
                detail: format!("unsupported binary op {op:?} on Bool"),
            }),
        },
        Some(TyKind::Float(fty)) => match op {
            BinOp::Add => Ok(format!("(({l}) + ({r}))")),
            BinOp::Sub => Ok(format!("(({l}) - ({r}))")),
            BinOp::Mul => Ok(format!("(({l}) * ({r}))")),
            BinOp::Div => {
                let guard = match fty {
                    FloatTy::F32 => "ae_f32_div",
                    FloatTy::F64 => "ae_f64_div",
                };
                Ok(format!(
                    "{guard}(({l}), ({r}), (size_t){line}, (size_t){column})"
                ))
            }
            BinOp::Rem => match fty {
                FloatTy::F32 => Ok(format!("fmodf(({l}), ({r}))")),
                FloatTy::F64 => Ok(format!("fmod(({l}), ({r}))")),
            },
            _ => Err(CodegenError::UnsupportedType {
                body_name: body.name.clone(),
                detail: format!("unsupported binary op {op:?} on Float"),
            }),
        },
        other => Err(CodegenError::UnsupportedType {
            body_name: body.name.clone(),
            detail: format!("unsupported binary op {op:?} on {other:?}"),
        }),
    }
}
