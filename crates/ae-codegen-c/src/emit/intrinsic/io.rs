//! I/O intrinsics: stdio, files, paths, JSON, process spawning and process-wide
//! arguments.

use std::fmt::Write as _;

use ae_ty::{FloatTy, IntTy, TyKind};

use super::IntrinsicCall;
use crate::emit::expr::{
    emit_place, finish_value, finish_value_releasing, string_temp_releases, vector_operand,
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
        "print" => {
            let arg = args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: "print needs one value".to_owned(),
            })?;
            let expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let (printer, rendered) = match types.infer_operand_ty(body, arg) {
                Some(TyKind::Int(width)) if width.signed() => {
                    ("ae_print_i64", format!("(int64_t)({expr})"))
                }
                Some(TyKind::Int(_)) => ("ae_print_u64", format!("(uint64_t)({expr})")),
                Some(TyKind::Bool) => ("ae_print_bool", expr.to_owned()),
                Some(TyKind::Char) => ("ae_print_char", expr.to_owned()),
                Some(TyKind::Float(FloatTy::F32)) => ("ae_print_f64", format!("(double)({expr})")),
                Some(TyKind::Float(FloatTy::F64)) => ("ae_print_f64", expr.to_owned()),
                Some(TyKind::String | TyKind::StrView) => ("ae_print_str", expr.to_owned()),
                Some(other) => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("print of {other:?} is not supported by the pure C backend yet"),
                    });
                }
                None => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: "print operand has no inferable type".to_owned(),
                    });
                }
            };
            let _ = writeln!(out, "    {printer}({rendered});");
            let dest_ty = types.infer_place_ty(body, destination);
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(out, "    {dest_expr} = (ae_unit_t){{ 0 }};");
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
        "exit" => {
            let expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let _ = writeln!(out, "    ae_exit((int)({expr}));");
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            }
            Ok(())
        }
        "args" => {
            match types.infer_place_ty(body, destination) {
                Some(TyKind::Vector(id)) if types.vector_elem(id) == Some(TyKind::String) => {
                    finish_value(out, body, types, destination, target, "ae_args_value()")
                }
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("args() into {other:?} is not supported yet"),
                }),
            }
        }
        "read_file" | "read_link" | "real_path" => {
            let path = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let helper = match name {
                "read_file" => "ae_try_read_file_value",
                "read_link" => "ae_try_read_link_value",
                _ => "ae_try_real_path_value",
            };
            let dest_ty = types.infer_place_ty(body, destination);
            match dest_ty {
                Some(TyKind::String) if name == "read_file" => finish_value_releasing(
                    out,
                    body,
                    types,
                    destination,
                    target,
                    &format!("ae_read_file_value({path}, (size_t){line}, (size_t){column})"),
                    &string_temp_releases(body, args),
                ),
                Some(TyKind::Enum(_, eid)) => {
                    let dest_expr = emit_place(body, destination, types, dest_ty)?;
                    let ok = format!(
                        "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }})"
                    );
                    let err = format!(
                        "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }})"
                    );
                    let _ = writeln!(
                        out,
                        "    {{ ae_read_result _read = {helper}({path});\n      if (_read.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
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
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} into {other:?} is not supported yet"),
                }),
            }
        }
        "read_file_bytes" => {
            if args.len() != 3 {
            return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "read_file_bytes needs a path, an offset and a limit".to_owned(),
                });
            }
            let path = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let offset = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            match dest_ty {
                // The Ok payload is a byte vector (an i64 `vec`); tag 0 is
                // Ok and tag 1 is Err, matching every preset family.
                Some(TyKind::Enum(_, eid)) => {
                    let dest_expr = emit_place(body, destination, types, dest_ty)?;
                    let ok = format!("((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _chunk }} }} }})");
                    let err = format!("((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = ae_str_from_parts(_failure, (int64_t)strlen(_failure), false) }} }} }})");
                    let _ = writeln!(
                        out,
                         "    {{ ae_vec _chunk; const char *_failure = ae_read_file_bytes_into({path}, (int64_t)({offset}), (int64_t)({limit}), &_chunk);\n      if (_failure == NULL) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
                    );
                    for release in string_temp_releases(body, args) {
                        let _ = writeln!(out, "{release};");
                    }
                    if let Some(next_bb) = target {
                        let _ = writeln!(out, "    goto bb{};", next_bb.0);
                    } else {
                        out.push_str("    ae_trap(\"diverging call returned\");\n");
                    }
                    Ok(())
                }
                Some(TyKind::Vector(elem_id)) if matches!(types.vector_elem(elem_id), Some(TyKind::Int(IntTy::I64))) => {
                    finish_value_releasing(
                        out,
                        body,
                        types,
                        destination,
                        target,
                        &format!("ae_read_file_bytes_value({path}, (int64_t)({offset}), (int64_t)({limit}), (size_t){line}, (size_t){column})"),
                        &string_temp_releases(body, args),
                    )
                }
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("read_file_bytes into {other:?} is not supported yet"),
                }),
            }
        }
        "read_stdin" => {
            let dest_ty = types.infer_place_ty(body, destination);
            match dest_ty {
                Some(TyKind::Enum(_, eid)) => {
                    let dest_expr = emit_place(body, destination, types, dest_ty)?;
                    let ok = format!(
                        "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }})"
                    );
                    let err = format!(
                        "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }})"
                    );
                    let _ = writeln!(
                        out,
                        "    {{ ae_read_result _read = ae_try_read_stdin_value();\n      if (_read.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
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
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("read_stdin into {other:?} is not supported yet"),
                }),
            }
        }
        "read_stdin_line" => {
            let dest_ty = types.infer_place_ty(body, destination);
            match dest_ty {
                Some(TyKind::Enum(_, eid)) => {
                    let dest_expr = emit_place(body, destination, types, dest_ty)?;
                    let ok = format!(
                        "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }})"
                    );
                    let err = format!(
                        "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }})"
                    );
                    let _ = writeln!(
                        out,
                        "    {{ ae_read_result _read = ae_try_read_stdin_line_value();\n      if (_read.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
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
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("read_stdin_line into {other:?} is not supported yet"),
                }),
            }
        }
        "write_file" => {
            let path = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let content = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            match dest_ty {
                Some(TyKind::Int(_)) => finish_value_releasing(
                    out,
                    body,
                    types,
                    destination,
                    target,
                    &format!("ae_write_file_value({path}, {content}, (size_t){line}, (size_t){column})"),
                    &string_temp_releases(body, args),
                ),
                Some(TyKind::Enum(_, eid)) => {
                    let dest_expr = emit_place(body, destination, types, dest_ty)?;
                    let ok = format!(
                        "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _write.written }} }} }})"
                    );
                    let err = format!(
                        "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _write.error }} }} }})"
                    );
                    let _ = writeln!(
                        out,
                        "    {{ ae_write_result _write = ae_try_write_file_value({path}, {content});\n      if (_write.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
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
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("write_file into {other:?} is not supported yet"),
                }),
            }
        }
        "write_stdout" | "write_stderr" => {
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let helper = if name == "write_stdout" {
                "ae_write_stdout_value"
            } else {
                "ae_write_stderr_value"
            };
            finish_value_releasing(
                out,
                body,
                types,
                destination,
                target,
                &format!("{helper}({text})"),
                &string_temp_releases(body, args),
            )
        }
        "sleep_ms" => {
            let ms = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value_releasing(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_sleep_ms_value({ms})"),
                &string_temp_releases(body, args),
            )
        }
        "path_join" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value_releasing(out, body, types, destination, target, &format!("ae_path_join_value({a}, {b})"), &string_temp_releases(body, args))
        }
        "path_name" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value_releasing(out, body, types, destination, target, &format!("ae_path_name_value({a})"), &string_temp_releases(body, args))
        }
        "path_parent" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value_releasing(out, body, types, destination, target, &format!("ae_path_parent_value({a})"), &string_temp_releases(body, args))
        }
        "path_exists" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_path_exists_value({a})"))
        }
        "path_is_dir" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_path_is_dir_value({a})"))
        }
        "list_dir" => {
            let path_expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("list_dir result is {other:?}, not a DirResult enum"),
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
                .position(|fields| matches!(fields.as_slice(), [TyKind::Vector(_)]))
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("list_dir result enum {eid} has no vector Ok variant"),
                })?;
            let err_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("list_dir result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = _dir.names }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = _dir.error }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_dir_result _dir = ae_try_list_dir_value({path_expr});\n      if (_dir.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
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
        "file_info" => {
            let path_expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("file_info result is {other:?}, not a FileResult enum"),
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
                .position(|fields| matches!(fields.as_slice(), [TyKind::Struct(_)]))
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("file_info result enum {eid} has no struct Ok variant"),
                })?;
            let sid = match layouts.get(ok_variant).and_then(|fields| fields.first()) {
                Some(TyKind::Struct(sid)) => *sid,
                _ => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("file_info Ok payload of enum {eid} is not a struct"),
                    });
                }
            };
            let err_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("file_info result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = ((ae_struct_{sid}){{ .f0 = _info.size, .f1 = _info.mtime, .f2 = _info.is_dir }}) }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = _info.error }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_file_info_result _info = ae_try_file_info_value({path_expr});\n      if (_info.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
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
        "run_command" => {
            let program = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let (args_ptr, elem) = vector_operand(
                body,
                args.get(1).ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "run_command needs an argument vector".to_owned(),
                })?,
                types,
                def_map,
            )?;
            if elem != TyKind::String {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("run_command arguments must be strings, found {elem:?}"),
                });
            }
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("run_command result is {other:?}, not a CommandResult enum"),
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
                .position(|fields| matches!(fields.as_slice(), [TyKind::Struct(_)]))
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("run_command result enum {eid} has no struct Ok variant"),
                })?;
            let sid = match layouts.get(ok_variant).and_then(|fields| fields.first()) {
                Some(TyKind::Struct(sid)) => *sid,
                _ => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("run_command Ok payload of enum {eid} is not a struct"),
                    });
                }
            };
            let err_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("run_command result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = ((ae_struct_{sid}){{ .f0 = _cmd.code, .f1 = _cmd.output }}) }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = _cmd.error }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_command_result _cmd = ae_run_command_value({program}, {args_ptr}, (size_t){line}, (size_t){column});\n      if (_cmd.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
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
        "json_get" => {
            let doc = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let path = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("json_get result is {other:?}, not a ReadResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _json.u.v0.f0 }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _json.u.v1.f0 }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_json_read_result _json = ae_json_get({doc}, {path}, (size_t){line}, (size_t){column});\n      if (_json.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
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
        "json_int" | "json_len" => {
            let doc = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let path = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("{name} result is {other:?}, not an IntResult enum"),
                    });
                }
            };
            let helper = if name == "json_len" { "ae_json_len" } else { "ae_json_int" };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _json.u.v0.f0 }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _json.u.v1.f0 }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_json_int_result _json = {helper}({doc}, {path}, (size_t){line}, (size_t){column});\n      if (_json.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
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
        "json_bool" => {
            let doc = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let path = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("json_bool result is {other:?}, not a BoolResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _json.u.v0.f0 }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _json.u.v1.f0 }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_json_bool_result _json = ae_json_bool({doc}, {path}, (size_t){line}, (size_t){column});\n      if (_json.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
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
        "json_has" => {
            let doc = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let path = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value_releasing(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_json_has({doc}, {path}, (size_t){line}, (size_t){column})"),
                &string_temp_releases(body, args),
            )
        }
        "append_file" => {
            // `try_append_file` reports the byte count, so its WriteResult enum
            // shares the write_file shape rather than the status family.
            let path = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let content = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            match dest_ty {
                Some(TyKind::Int(_)) => finish_value_releasing(
                    out,
                    body,
                    types,
                    destination,
                    target,
                    &format!("ae_append_file_value({path}, {content}, (size_t){line}, (size_t){column})"),
                    &string_temp_releases(body, args),
                ),
                Some(TyKind::Enum(_, eid)) => {
                    let dest_expr = emit_place(body, destination, types, dest_ty)?;
                    let ok = format!(
                        "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _write.written }} }} }})"
                    );
                    let err = format!(
                        "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _write.error }} }} }})"
                    );
                    let _ = writeln!(
                        out,
                        "    {{ ae_write_result _write = ae_try_append_file_value({path}, {content});
      if (_write.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
                    );
                    for release in string_temp_releases(body, args) {
                        let _ = writeln!(out, "    {release};");
                    }
                    if let Some(next_bb) = target {
                        let _ = writeln!(out, "    goto bb{};", next_bb.0);
                    } else {
                        out.push_str("    ae_trap(\"diverging call returned\");
");
                    }
                    Ok(())
                }
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("append_file into {other:?} is not supported yet"),
                }),
            }
        }
        "copy_file" | "rename_path" | "remove_file" | "remove_dir" | "create_dir"
        | "set_cwd" | "symlink" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let call = match name {
                "copy_file" => format!("ae_try_copy_file_value({a}, {b})"),
                "symlink" => format!("ae_try_symlink_value({a}, {b})"),
                "rename_path" => format!("ae_try_rename_path_value({a}, {b})"),
                "remove_file" => format!("ae_try_remove_file_value({a})"),
                "remove_dir" => format!("ae_try_remove_dir_value({a})"),
                "create_dir" => format!("ae_try_create_dir_value({a})"),
                _ => format!("ae_try_set_cwd_value({a})"),
            };
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("{name} result is {other:?}, not a StatusResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_status_result _status = {call};\n      if (_status.status == 0) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0 }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _status.error }} }} }}); }} }}"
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
        other => Err(CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("intrinsic '{other}' is not supported by the pure C backend yet"),
        }),
    }
}
