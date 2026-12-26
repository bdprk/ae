//! MIR operand and constant emission into C expressions.

use std::collections::BTreeMap;

use ae_mir::{Body, ConstValue, Operand};
use ae_ty::{DefId, FloatTy, IntTy, TyKind};

use crate::CodegenError;
use crate::types::{ModuleTypes, int_c_bounds};

use super::containers::map_family;
use super::place::emit_place;

/// Renders an operand that a consuming operation (concatenation, vector
/// element store) takes ownership of. A moved value transfers ownership; a
/// borrowed read (field, element, view) is copied into a fresh owned buffer
/// for strings so the consumer never touches the owner's bytes; a literal is
/// static and needs neither.
pub(in super::super) fn emit_owned_operand(
    body: &Body,
    op: &Operand,
    types: &ModuleTypes,
    def_map: &BTreeMap<DefId, String>,
) -> Result<String, CodegenError> {
    match op {
        Operand::Move(place) if types.infer_place_ty(body, place) == Some(TyKind::String) => {
            let expr = emit_place(body, place, types, Some(TyKind::String))?;
            Ok(format!("ae_str_take(&{expr})"))
        }
        Operand::Copy(place)
            if matches!(
                types.infer_place_ty(body, place),
                Some(TyKind::String | TyKind::StrView)
            ) =>
        {
            let expr = emit_place(body, place, types, None)?;
            Ok(format!("ae_str_clone({expr})"))
        }
        _ => emit_operand(body, op, types, def_map),
    }
}

pub(in super::super) fn emit_operand(
    body: &Body,
    op: &Operand,
    types: &ModuleTypes,
    def_map: &BTreeMap<DefId, String>,
) -> Result<String, CodegenError> {
    match op {
        Operand::Copy(place) => {
            let ty = types.infer_place_ty(body, place);
            emit_place(body, place, types, ty)
        }
        // A move transfers ownership: leave the source slot empty so its
        // conservative release (or any later one) frees nothing twice.
        Operand::Move(place) => {
            let ty = types.infer_place_ty(body, place);
            let expr = emit_place(body, place, types, ty)?;
            match ty {
                Some(TyKind::String) => Ok(format!("ae_str_take(&{expr})")),
                Some(TyKind::Struct(id)) if types.structs.contains_key(&id) => {
                    Ok(format!("ae_take_struct_{id}(&{expr})"))
                }
                Some(TyKind::Enum(_, id)) if types.enums.contains_key(&id) => {
                    Ok(format!("ae_take_enum_{id}(&{expr})"))
                }
                Some(TyKind::Vector(_)) => Ok(format!("ae_vec_take(&{expr})")),
                Some(TyKind::MapOf(id)) => {
                    let family = map_family(types, id);
                    Ok(format!("{family}_take(&{expr})"))
                }
                Some(TyKind::Thread(_)) => Ok(format!("ae_thread_take(&{expr})")),
                Some(TyKind::Guard) => Ok(format!("ae_guard_take(&{expr})")),
                Some(TyKind::TaskScope) => Ok(format!("ae_task_scope_take(&{expr})")),
                Some(TyKind::DynTrait(_)) => Ok(format!("ae_dyn_take(&{expr})")),
                Some(other) if other.owned() => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("moving a {other:?} value is not supported yet"),
                }),
                _ => Ok(expr),
            }
        }
        Operand::Constant(c) => emit_constant(body, &c.value, c.ty, def_map),
    }
}

fn emit_constant(
    body: &Body,
    value: &ConstValue,
    ty: TyKind,
    def_map: &BTreeMap<DefId, String>,
) -> Result<String, CodegenError> {
    match (value, ty) {
        (ConstValue::Unit, TyKind::Unit) => Ok("((ae_unit_t){ 0 })".to_owned()),
        (ConstValue::Bool(b), TyKind::Bool) => Ok(if *b { "true" } else { "false" }.to_owned()),
        (ConstValue::Char(ch), TyKind::Char) => Ok(format!("UINT32_C(0x{:x})", *ch as u32)),
        (ConstValue::Int(v), TyKind::Int(ity)) => emit_int_constant(*v, ity, &body.name),
        (ConstValue::Float(f), TyKind::Float(fty)) => Ok(emit_float_constant(f.to_f64(), fty)),
        (ConstValue::String(s), TyKind::String | TyKind::StrView) => Ok(format!(
            "((ae_str){{ .ptr = \"{s}\", .len = (int64_t)(sizeof(\"{s}\") - 1), .owned = false }})"
        )),
        (ConstValue::FnDef(def_id), TyKind::Fn(sig)) => {
            let name = def_map.get(def_id).ok_or_else(|| CodegenError::UnresolvedCall {
                body_name: body.name.clone(),
                def_id: *def_id,
            })?;
            Ok(format!("((ae_fn_t{sig}){name})"))
        }
        (ConstValue::FnDef(def_id), TyKind::Closure(_)) => {
            let name = def_map.get(def_id).ok_or_else(|| CodegenError::UnresolvedCall {
                body_name: body.name.clone(),
                def_id: *def_id,
            })?;
            Ok(format!("((void *)(uintptr_t){name})"))
        }
        _ => Err(CodegenError::UnsupportedType {
            body_name: body.name.clone(),
            detail: format!("constant {value:?} incompatible with type {ty:?}"),
        }),
    }
}

fn emit_int_constant(v: i128, ity: IntTy, body_name: &str) -> Result<String, CodegenError> {
    if !ity.contains(v) {
        return Err(CodegenError::UnsupportedFeature {
            body_name: body_name.to_owned(),
            detail: format!("integer constant {v} out of range for {ity:?}"),
        });
    }
    let c_ty = ity.c_name();
    if ity.signed() {
        if v == ity.min_value() {
            let (min_expr, _) = int_c_bounds(ity);
            Ok(min_expr.to_owned())
        } else {
            Ok(format!("(({c_ty}){v}LL)"))
        }
    } else {
        Ok(format!("(({c_ty}){v}ULL)"))
    }
}

fn emit_float_constant(val: f64, fty: FloatTy) -> String {
    let suffix = match fty {
        FloatTy::F32 => "f",
        FloatTy::F64 => "",
    };
    if val.is_nan() {
        return "((double)NAN)".to_owned();
    }
    if val.is_infinite() {
        return if val.is_sign_negative() {
            format!(
                "(-({}INFINITY))",
                if matches!(fty, FloatTy::F32) {
                    "(float)"
                } else {
                    "(double)"
                }
            )
        } else {
            format!(
                "({}INFINITY)",
                if matches!(fty, FloatTy::F32) {
                    "(float)"
                } else {
                    "(double)"
                }
            )
        };
    }
    let mut s = format!("{val:?}");
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        s.push_str(".0");
    }
    format!("{s}{suffix}")
}
