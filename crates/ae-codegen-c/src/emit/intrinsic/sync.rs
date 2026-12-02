//! Concurrency intrinsics: atomics, channels, shared cells, mutexes, executors,
//! tasks and threads.

use std::fmt::Write as _;

use ae_mir::{ConstValue, Operand};
use ae_ty::{IntTy, TyKind};

use super::IntrinsicCall;
use crate::emit::expr::{emit_operand, emit_place, finish_value, string_temp_releases};
use crate::CodegenError;
use crate::types::ModuleTypes;

pub(super) fn emit(
    call: IntrinsicCall<'_>,
    types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    let IntrinsicCall { body, name, args, arg_exprs, destination, target, def_map, .. } = call;
    match name {
        "atomic_new" => {
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_cell_new((int64_t)({value}))"))
        }
        "atomic_load" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_cell_load({handle})"))
        }
        "atomic_add" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let value = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_cell_add({handle}, (int64_t)({value}))"),
            )
        }
        "atomic_cas" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let expected = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let replacement = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!(
                    "ae_cell_cas({handle}, (int64_t)({expected}), (int64_t)({replacement}))"
                ),
            )
        }
        "atomic_store" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let value = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let _ = writeln!(out, "    ae_cell_store({handle}, (int64_t)({value}));");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "chan_new" => {
            let cap = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_chan_new((int64_t)({cap}))"))
        }
        "chan_send" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let value = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_chan_send({handle}, (int64_t)({value}))"),
            )
        }
        "chan_try_send" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let value = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_chan_try_send({handle}, (int64_t)({value}))"),
            )
        }
        "chan_recv" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_chan_recv({handle})"))
        }
        "chan_close" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let _ = writeln!(out, "    ae_chan_close({handle});");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "chan_select" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_chan_select({a}, {b})"))
        }
        "shared_new" => {
            let arg = args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: "shared_new needs a value".to_owned(),
            })?;
            let value_ty = types
                .infer_operand_ty(body, arg)
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "shared_new value has no inferable type".to_owned(),
                })?;
            let c_ty = types.c_type(value_ty);
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ {c_ty} _tmp = {value}; {dest_expr} = ae_shared_new(&_tmp, sizeof({c_ty})); }}"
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
        "shared_get" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let c_ty = types.c_type(dest_ty.unwrap_or(TyKind::Int(IntTy::I64)));
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(out, "    {dest_expr} = (*(({c_ty} *)(({handle}).box)));");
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
        "shared_set" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "shared_set needs a handle and a value".to_owned(),
                });
            }
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let value_ty = types
                .infer_operand_ty(body, &args[1])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "shared_set value has no inferable type".to_owned(),
                })?;
            let c_ty = types.c_type(value_ty);
            let value = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let _ = writeln!(
                out,
                "    {{ {c_ty} _tmp = {value}; *(({c_ty} *)(({handle}).box)) = _tmp; }}"
            );
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "mutex_new" => {
            finish_value(out, body, types, destination, target, "ae_mutex_new()")
        }
        "mutex_lock" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_mutex_lock({handle})"))
        }
        "exec_new" => {
            finish_value(out, body, types, destination, target, "ae_exec_new()")
        }
        "exec_run" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_exec_run({handle})"))
        }
        "task_yield" => {
            out.push_str("    ae_task_yield();\n");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "task_spawn" | "scope_spawn" | "pool_spawn" => {
            if args.len() < 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs a handle and a callable"),
                });
            }
            let callable = match &args[1] {
                Operand::Constant(c) => match &c.value {
                    ConstValue::FnDef(id) => *id,
                    other => {
                        return Err(CodegenError::UnsupportedFeature {
                            body_name: body.name.clone(),
                            detail: format!("{name} callable constant {other:?} is not supported"),
                        });
                    }
                },
                _ => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("{name} needs a closure literal"),
                    });
                }
            };
            if !types.task_spawns.contains_key(&callable) {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("no recorded context for task callable DefId({})", callable.0),
                });
            }
            let id = callable.0;
            let ctx = format!("ae_task_ctx_{id}");
            let entry = format!("ae_task_entry_{id}");
            let spawn_fn = match name {
                "task_spawn" => "ae_task_spawn",
                "scope_spawn" => "ae_scope_spawn",
                _ => "ae_pool_spawn",
            };
            let executor = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let mut text = format!(
                "    {{ {ctx} *_ctx = ({ctx} *)malloc(sizeof * _ctx);\n"
            );
            for (index, op) in args[2..].iter().enumerate() {
                let value = emit_operand(body, op, types, def_map)?;
                text.push_str(&format!("      _ctx->f{index} = {value};\n"));
            }
            text.push_str(&format!(
                "      {spawn_fn}({executor}, {entry}, (void *)_ctx); }}"
            ));
            let _ = writeln!(out, "{text}");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "scope_new" => {
            finish_value(out, body, types, destination, target, "ae_scope_new()")
        }
        "pool_new" => {
            let workers = arg_exprs.first().map(String::as_str).unwrap_or("1");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_pool_new((int64_t)({workers}))"),
            )
        }
        "pool_join" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_pool_join({handle})"))
        }
        "thread_spawn" => {
            if args.is_empty() {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "thread_spawn needs a callable".to_owned(),
                });
            }
            let callable_ty = args.last().and_then(|op| types.infer_operand_ty(body, op));
            let dest_ty = types.infer_place_ty(body, destination);
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            // A `fn() -> T` value spawns through a signature-wide context:
            // the pointer rides the context and the trampoline calls through
            // it. A closure literal names its own lifted function instead.
            if let Some(TyKind::Fn(sig)) = callable_ty {
                let callable = args.last().map(|op| emit_operand(body, op, types, def_map)).transpose()?;
                let callable = callable.unwrap_or_else(|| "0".to_owned());
                let ctx = format!("ae_thread_fncall_{sig}");
                let entry = format!("ae_thread_entry_f{sig}");
                let mut text = format!("    {{ {ctx} *_ctx = ({ctx} *)malloc(sizeof * _ctx);\n");
                text.push_str(&format!("      _ctx->fn = {callable};\n"));
                text.push_str(&format!(
                    "      {dest_expr} = ae_thread_spawn_ctx({entry}, (void *)_ctx);\n      if (!{dest_expr}) ae_trap(\"out of memory\"); }}"
                ));
                let _ = writeln!(out, "{text}");
                if let Some(next_bb) = target {
                    let _ = writeln!(out, "    goto bb{};", next_bb.0);
                } else {
                    out.push_str("    ae_trap(\"diverging call returned\");\n");
                }
                return Ok(());
            }
            let callable = match args.last() {
                Some(Operand::Constant(c)) => match &c.value {
                    ConstValue::FnDef(id) => *id,
                    other => {
                        return Err(CodegenError::UnsupportedFeature {
                            body_name: body.name.clone(),
                            detail: format!("thread_spawn callable constant {other:?} is not supported"),
                        });
                    }
                },
                _ => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: "thread_spawn needs a closure literal".to_owned(),
                    });
                }
            };
            if !types.thread_spawns.contains_key(&callable) {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("no recorded context for thread callable DefId({})", callable.0),
                });
            }
            let id = callable.0;
            let ctx = format!("ae_thread_ctx_{id}");
            let entry = format!("ae_thread_entry_{id}");
            let mut text = format!(
                "    {{ {ctx} *_ctx = ({ctx} *)malloc(sizeof * _ctx);\n"
            );
            for (index, op) in args[..args.len() - 1].iter().enumerate() {
                let value = emit_operand(body, op, types, def_map)?;
                text.push_str(&format!("      _ctx->f{index} = {value};\n"));
            }
            text.push_str(&format!(
                "      {dest_expr} = ae_thread_spawn_ctx({entry}, (void *)_ctx);\n      if (!{dest_expr}) ae_trap(\"out of memory\"); }}"
            ));
            let _ = writeln!(out, "{text}");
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
        "thread_wait" => {
            if args.len() != 1 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "thread_wait needs a handle".to_owned(),
                });
            }
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let ret_c = types.c_type(dest_ty.unwrap_or(TyKind::Unit));
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_thread_slot *_slot = {handle};\n      if (!_slot) ae_trap(\"use of a moved thread handle\");\n      if (!ae_thread_join(_slot->native)) ae_trap(\"thread join failed\");\n      {dest_expr} = *(({ret_c} *)_slot->ctx);\n      free(_slot->ctx);\n      free(_slot); }}"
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
