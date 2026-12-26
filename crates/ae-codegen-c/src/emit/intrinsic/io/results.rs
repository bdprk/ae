use super::*;

pub(super) fn emit(
    call: IntrinsicCall<'_>,
    types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    let IntrinsicCall { body, name, args, arg_exprs, destination, target, def_map, span } = call;
    let (line, column) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
    match name {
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
