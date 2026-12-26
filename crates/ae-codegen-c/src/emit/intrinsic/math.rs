//! Numeric intrinsics: integer and float arithmetic, checked and wrapping
//! operations, parsing, and bounds checks.

use std::fmt::Write as _;

use ae_ty::{IntTy, TyKind};

use super::IntrinsicCall;
use crate::emit::expr::{
    emit_operand, emit_place, finish_value, finish_value_releasing, string_temp_releases,
};
use crate::CodegenError;
use crate::types::ModuleTypes;

pub(super) fn emit(
    call: IntrinsicCall<'_>,
    types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    let IntrinsicCall { body, name, args, arg_exprs, destination, target, def_map, span } = call;
    let (line, column) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
    match name {
        "to_f64_checked" => {
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = format!(
                "ae_f64_from_i64((int64_t)({value}), (size_t){line}, (size_t){column})"
            );
            finish_value(out, body, types, destination, target, &call)
        }
        "to_i64" => {
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("to_i64 result is {other:?}, not an IntResult enum"),
                    });
                }
            };
            let layouts = body.meta.enum_layouts.get(&eid).ok_or_else(|| {
                CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("enum layout for id {eid} is not carried on the body"),
                }
            })?;
            let ok_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::Int(IntTy::I64)])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("to_i64 result enum {eid} has no i64 Ok variant"),
                })?;
            let err_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("to_i64 result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = _parsed.value }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = ((ae_str){{ .ptr = _message, .len = (int64_t)strlen(_message), .owned = false }}) }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_f64_to_i64_result _parsed = ae_f64_to_i64_checked((double)({value}));\n      if (_parsed.status == 0) {{ {dest_expr} = {ok}; }}\n      else {{ const char *_message = _parsed.status == 1 ? \"f64 value is not finite\" : (_parsed.status == 2 ? \"f64 value is outside the i64 range\" : \"f64 value is not an exact integer\"); {dest_expr} = {err}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "parse_f64" => {
            let expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = format!("ae_parse_f64({expr}, (size_t){line}, (size_t){column})");
            let releases = string_temp_releases(body, args);
            finish_value_releasing(out, body, types, destination, target, &call, &releases)
        }
        "parse_int" => {
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("parse_int result is {other:?}, not a Result enum"),
                    });
                }
            };
            let layouts = body.meta.enum_layouts.get(&eid).ok_or_else(|| {
                CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("enum layout for id {eid} is not carried on the body"),
                }
            })?;
            let ok_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::Int(IntTy::I64)])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("parse_int result enum {eid} has no i64 Ok variant"),
                })?;
            let err_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("parse_int result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = _parsed.value }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = ((ae_str){{ .ptr = _message, .len = (int64_t)strlen(_message), .owned = false }}) }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_parse_i64_result _parsed = ae_parse_i64({text});\n      if (_parsed.status == 0) {{ {dest_expr} = {ok}; }}\n      else {{ const char *_message = _parsed.status == 1 ? \"empty or sign-only integer\" : (_parsed.status == 2 ? \"not a base-10 integer\" : \"integer out of i64 range\"); {dest_expr} = {err}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "wrapping_add" | "wrapping_sub" | "wrapping_mul" | "wrapping_neg"
        | "saturating_add" | "saturating_sub" | "saturating_mul" => {
            let width = match types.infer_operand_ty(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs a receiver"),
                })?,
            ) {
                Some(TyKind::Int(width)) => width,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("{name} receiver is {other:?}, not an integer"),
                    });
                }
            };
            let prefix = match name {
                "wrapping_add" => "ae_wrap_add",
                "wrapping_sub" => "ae_wrap_sub",
                "wrapping_mul" => "ae_wrap_mul",
                "wrapping_neg" => "ae_wrap_neg",
                "saturating_add" => "ae_sat_add",
                "saturating_sub" => "ae_sat_sub",
                _ => "ae_sat_mul",
            };
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = if args.len() == 1 {
                format!("{prefix}_{}({a})", width.name())
            } else {
                let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
                format!("{prefix}_{}({a}, {b})", width.name())
            };
            finish_value(out, body, types, destination, target, &call)
        }
        "checked_add" | "checked_sub" | "checked_mul" | "checked_div" | "checked_rem"
        | "checked_neg" => {
            let width = match types.infer_operand_ty(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs a receiver"),
                })?,
            ) {
                Some(TyKind::Int(width)) => width,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("{name} receiver is {other:?}, not an integer"),
                    });
                }
            };
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("{name} result is {other:?}, not an Option enum"),
                    });
                }
            };
            let prefix = match name {
                "checked_add" => "ae_opt_add",
                "checked_sub" => "ae_opt_sub",
                "checked_mul" => "ae_opt_mul",
                "checked_div" => "ae_opt_div",
                "checked_rem" => "ae_opt_mod",
                _ => "ae_opt_neg",
            };
            let c_w = width.c_name();
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = if args.len() == 1 {
                format!("{prefix}_{}({a}, &_opt)", width.name())
            } else {
                let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
                format!("{prefix}_{}({a}, {b}, &_opt)", width.name())
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let some = format!("((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _opt }} }} }})");
            let none = format!("((ae_enum_{eid}){{ .tag = 1 }})");
            let _ = writeln!(
                out,
                "    {{ {c_w} _opt = 0; if ({call}) {{ {dest_expr} = {some}; }} else {{ {dest_expr} = {none}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "sqrt" | "floor" | "ceil" | "round" | "exp" | "log" | "sin" | "cos" | "abs" => {
            let arg = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let symbol = if name == "abs" { "fabs" } else { name };
            finish_value(out, body, types, destination, target, &format!("{symbol}((double)({arg}))"))
        }
        "pow" | "atan2" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let symbol = name;
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("(double)({symbol}((double)({a}), (double)({b})))"),
            )
        }
        "min" | "max" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_f64_{name}((double)({a}), (double)({b}))"),
            )
        }
        "int_abs" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_int_abs({a}, (size_t){line}, (size_t){column})"),
            )
        }
        "int_min" | "int_max" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_{name}({a}, {b})"),
            )
        }
        "array_index" => {
            // A fixed array's length is part of its type, so only an index the
            // frontend could not prove in range reaches this call (M2.10).
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "array_index needs an index and a length".to_owned(),
                });
            }
            let index = emit_operand(body, &args[0], types, def_map)?;
            let len = emit_operand(body, &args[1], types, def_map)?;
            let call = format!(
                "((int64_t)ae_array_index((int64_t)({index}), (size_t)({len}), (size_t){line}, (size_t){column}))"
            );
            finish_value(out, body, types, destination, target, &call)
        }
        other => Err(CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("intrinsic '{other}' is not supported by the pure C backend yet"),
        }),
    }
}
