//! Raw-pointer and array intrinsics: offsets, casts, null checks, drop-in-place
//! and writes.

use std::fmt::Write as _;

use ae_ty::TyKind;

use super::IntrinsicCall;
use crate::emit::expr::{emit_operand, finish_value, map_family};
use crate::CodegenError;
use crate::types::{ModuleTypes, c_type_name};

pub(super) fn emit(
    call: IntrinsicCall<'_>,
    types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    let IntrinsicCall { body, name, args, arg_exprs, destination, target, def_map, .. } = call;
    match name {
        "ptr_offset" | "byte_offset" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs a pointer and a count"),
                });
            }
            let base = emit_operand(body, &args[0], types, def_map)?;
            let count = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let call = if name == "byte_offset" {
                format!("((void *)((char *)({base}) + (int64_t)({count})))")
            } else {
                let pointee = match types.infer_operand_ty(body, &args[0]) {
                    Some(TyKind::Ptr(id) | TyKind::PtrMut(id)) => types.pointees.get(&id).copied(),
                    _ => None,
                };
                let pointee = pointee.ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "ptr_offset pointer has no known pointee type".to_owned(),
                })?;
                let c_pointee = types.c_type(pointee);
                format!(
                    "((void *)((char *)({base}) + (int64_t)({count}) * (int64_t)sizeof({c_pointee})))"
                )
            };
            finish_value(out, body, types, destination, target, &call)
        }
        "ptr_cast" | "ptr_cast_mut" => {
            // Both pointer kinds are `void *` in this backend, so a
            // reinterpretation is the same address with no runtime step.
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("((void *){value})"))
        }
        "ptr_null" => {
            // `ptr::null[T]()`: every pointer is `void *` here, so the null
            // constant is the whole story. `is_null` is the only operation
            // that reads it.
            finish_value(out, body, types, destination, target, "((void *)0)")
        }
        "ptr_is_null" => {
            let pointer = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("({pointer} == NULL)"))
        }
        "ptr_drop_in_place" => {
            // The pointer is `void *`; the pointee type decides which release
            // helper runs, exactly like a drop of a local of that type. A
            // scalar pointee has nothing to release.
            let pointer = emit_operand(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "ptr_drop_in_place needs a pointer".to_owned(),
                })?,
                types,
                def_map,
            )?;
            let pointee = match types.infer_operand_ty(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "ptr_drop_in_place needs a pointer".to_owned(),
                })?,
            ) {
                Some(TyKind::Ptr(id) | TyKind::PtrMut(id)) => types.pointees.get(&id).copied(),
                _ => None,
            };
            let call = match pointee {
                Some(TyKind::String) => format!("ae_str_release((ae_str *)({pointer}))"),
                Some(TyKind::Vector(_)) => format!("ae_vec_release((ae_vec *)({pointer}))"),
                Some(TyKind::MapOf(id)) => {
                    let family = map_family(types, id);
                    format!("{family}_release(({family} *)({pointer}))")
                }
                Some(TyKind::Struct(id)) if types.structs.contains_key(&id) => {
                    format!("ae_rel_struct_{id}((ae_struct_{id} *)({pointer}))")
                }
                Some(TyKind::Enum(_, id)) if types.enums.contains_key(&id) => {
                    format!("ae_rel_enum_{id}((ae_enum_{id} *)({pointer}))")
                }
                // A scalar (or an unknown pointee) has no owned state.
                _ => format!("((void)({pointer}))"),
            };
            finish_value(out, body, types, destination, target, &format!("({call}, (int64_t)0)"))
        }
        "ptr_write" => {
            // `ptr_write(pointer, value)` stores through a raw pointer inside
            // `unsafe`. The pointee type selects the C cast, exactly like the
            // pointer-deref assignment the MIR lowering already produces for
            // `*p = v`.
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "ptr_write needs a pointer and a value".to_owned(),
                });
            }
            let pointer = emit_operand(body, &args[0], types, def_map)?;
            let value = emit_operand(body, &args[1], types, def_map)?;
            let pointee = match types.infer_operand_ty(body, &args[0]) {
                Some(TyKind::Ptr(id) | TyKind::PtrMut(id)) => types.pointees.get(&id).copied(),
                _ => None,
            };
            let c_pointee = pointee.map(c_type_name).unwrap_or_else(|| "int64_t".to_owned());
            let _ = writeln!(out, "    *(({c_pointee} *)({pointer})) = {value};");
            finish_value(out, body, types, destination, target, "((int64_t)0)")
        }
        other => Err(CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("intrinsic '{other}' is not supported by the pure C backend yet"),
        }),
    }
}
