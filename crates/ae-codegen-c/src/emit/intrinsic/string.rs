//! String intrinsics: construction, comparison, searching, splitting and the
//! tokenizer.

use std::fmt::Write as _;

use ae_ty::{FloatTy, IntTy, TyKind};

use super::IntrinsicCall;
use crate::emit::expr::{
    cursor_operand, emit_operand, emit_owned_operand, emit_place, finish_value,
    string_temp_releases, vector_operand,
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
        "str_concat" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "str_concat needs two string operands".to_owned(),
                });
            }
            let a = emit_owned_operand(body, &args[0], types, def_map)?;
            let b = emit_owned_operand(body, &args[1], types, def_map)?;
            // The result allocation names the concat's position, so an
            // exhausted AE_ALLOC_LIMIT reports the expression, not ae:0:0.
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_str_concat_at({a}, {b}, (size_t){line}, (size_t){column})"),
            )
        }
        "str_eq" | "str_ne" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs two string operands"),
                });
            }
            let a = emit_operand(body, &args[0], types, def_map)?;
            let b = emit_operand(body, &args[1], types, def_map)?;
            let call = format!("ae_str_eq({a}, {b})");
            let call = if name == "str_ne" { format!("(!{call})") } else { call };
            finish_value(out, body, types, destination, target, &call)
        }
        "string_view" => {
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_str_view({value})"),
            )
        }
        "slice" | "slice_view" => {
            if args.len() != 3 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs a base, a start and an end"),
                });
            }
            let base = emit_operand(body, &args[0], types, def_map)?;
            let start = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let end = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            let helper = if name == "slice" { "ae_str_slice" } else { "ae_str_slice_view" };
            let call = format!("{helper}({base}, (int64_t)({start}), (int64_t)({end}), (size_t){line}, (size_t){column})");
            if name == "slice" {
                let dest_ty = types.infer_place_ty(body, destination);
                let dest_expr = emit_place(body, destination, types, dest_ty)?;
                let _ = writeln!(out, "    {dest_expr} = {call};");
                for release in string_temp_releases(body, &args[..1]) {
                    let _ = writeln!(out, "    {release};");
                }
                if let Some(next_bb) = target {
                    let _ = writeln!(out, "    goto bb{};", next_bb.0);
                } else {
                    out.push_str("    ae_trap(\"diverging call returned\");\n");
                }
                Ok(())
            } else {
                finish_value(out, body, types, destination, target, &call)
            }
        }
        "to_string" => {
            let arg = args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: "to_string needs one value".to_owned(),
            })?;
            let expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = match types.infer_operand_ty(body, arg) {
                Some(TyKind::Int(IntTy::U64 | IntTy::Usize)) => {
                    format!("ae_str_from_u64((uint64_t)({expr}))")
                }
                Some(TyKind::Int(_)) => format!("ae_str_from_i64((int64_t)({expr}))"),
                Some(TyKind::Char) => format!("ae_str_from_char({expr})"),
                Some(TyKind::Bool) => format!("ae_str_from_bool((int64_t)({expr}))"),
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("to_string of {other:?} is not supported"),
                    });
                }
            };
            finish_value(out, body, types, destination, target, &call)
        }
        "float_to_string" => {
            let arg = args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: "float_to_string needs one value".to_owned(),
            })?;
            let expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = match types.infer_operand_ty(body, arg) {
                Some(TyKind::Float(FloatTy::F32)) => {
                    format!("ae_str_from_f64((double)({expr}))")
                }
                Some(TyKind::Float(FloatTy::F64)) => format!("ae_str_from_f64({expr})"),
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("float_to_string of {other:?} is not supported"),
                    });
                }
            };
            finish_value(out, body, types, destination, target, &call)
        }
        "join" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "join needs a string vector and a separator".to_owned(),
                });
            }
            let (ptr, elem) = vector_operand(body, &args[0], types, def_map)?;
            if elem != TyKind::String {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("join of {elem:?} elements is not supported yet"),
                });
            }
            let sep = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_vec_join({ptr}, {sep})"))
        }
        "starts_with" | "ends_with" | "contains" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs two strings"),
                });
            }
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let helper = match name {
                "starts_with" => "ae_str_starts_with",
                "ends_with" => "ae_str_ends_with",
                _ => "ae_str_contains",
            };
            finish_value(out, body, types, destination, target, &format!("{helper}({a}, {b})"))
        }
        "find" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "find needs two strings".to_owned(),
                });
            }
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            // `find` returns IntResult: Ok(index) or Err("substring not
            // found"), like the main runtime.
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("find result is {other:?}, not an IntResult enum"),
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
                    detail: format!("find result enum {eid} has no i64 Ok variant"),
                })?;
            let err_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("find result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = _at }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = ((ae_str){{ .ptr = \"substring not found\", .len = (int64_t)(sizeof(\"substring not found\") - 1), .owned = false }}) }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ int64_t _at = ae_str_find({a}, {b}); if (_at >= 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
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
        "count_lines_with" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "count_lines_with needs text and a pattern".to_owned(),
                });
            }
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let pattern = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_count_lines_with({text}, {pattern})"),
            )
        }
        "tokens" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "tokens needs the base text and a separator".to_owned(),
                });
            }
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let sep = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            // The cursor carries its call site: an empty separator reports
            // the tokenize call, not ae:0:0.
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_tokens_new_at({text}, {sep}, (size_t){line}, (size_t){column})"),
            )
        }
        "reset_tokens" => {
            let expr = cursor_operand(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "reset_tokens needs a cursor".to_owned(),
                })?,
                types,
                def_map,
            )?;
            let _ = writeln!(out, "    ae_tokens_reset(&{expr});");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "advance_tokens" => {
            let expr = cursor_operand(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "advance_tokens needs a cursor".to_owned(),
                })?,
                types,
                def_map,
            )?;
            finish_value(out, body, types, destination, target, &format!("ae_tokens_next(&{expr})"))
        }
        "tokens_current" => {
            let expr = cursor_operand(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "tokens_current needs a cursor".to_owned(),
                })?,
                types,
                def_map,
            )?;
            finish_value(out, body, types, destination, target, &format!("ae_tokens_current(&{expr})"))
        }
        "split" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "split needs text and a separator".to_owned(),
                });
            }
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let sep = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_vec_split({text}, {sep}, (size_t){line}, (size_t){column})"),
            )
        }
        "lines" => {
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_vec_lines({text})"))
        }
        "utf8_len" => {
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(out, "    {dest_expr} = ae_utf8_len({text});");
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
        "utf8_prefix" => {
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let count = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_utf8_prefix({text}, (int64_t)({count}), (size_t){line}, (size_t){column})"),
            )
        }
        "trim" => {
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_str_trim({text})"))
        }
        "replace" => {
            if args.len() != 3 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "replace needs a string and two patterns".to_owned(),
                });
            }
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let from = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let to = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_str_replace({text}, {from}, {to}, (size_t){line}, (size_t){column})"),
            )
        }
        "repeat" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "repeat needs a string and a count".to_owned(),
                });
            }
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let count = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_str_repeat({text}, (int64_t)({count}), (size_t){line}, (size_t){column})"),
            )
        }
        other => Err(CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("intrinsic '{other}' is not supported by the pure C backend yet"),
        }),
    }
}
