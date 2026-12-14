//! OS intrinsics: TCP/UDP networking, clocks, environment and working directory.

use std::fmt::Write as _;

use ae_ty::TyKind;

use super::IntrinsicCall;
use crate::emit::expr::{emit_place, finish_value, finish_value_releasing, string_temp_releases};
use crate::CodegenError;
use crate::types::ModuleTypes;

pub(super) fn emit(
    call: IntrinsicCall<'_>,
    types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    let IntrinsicCall { body, name, args, arg_exprs, destination, target, span, .. } = call;
    let (line, column) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
    match name {
        // Native TCP (M4.4 first rung): the pure runtime carries the same
        // socket layer as the legacy one. String operands are read; an owned
        // temporary releases after the call copied what it needed.
        "tcp_listen" => {
            let port = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_listen((int64_t)({port}), (size_t){line}, (size_t){column})"))
        }
        "tcp_accept" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_accept((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "tcp_connect" => {
            let host = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let port = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let call = format!("ae_net_tcp_connect({host}, (int64_t)({port}), (size_t){line}, (size_t){column})");
            // The call copies/parses the host before the temporary is freed:
            // releases run after the assignment, never before the call.
            finish_value_releasing(out, body, types, destination, target, &call, &string_temp_releases(body, args))
        }
        "tcp_send" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let data = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let call = format!("ae_net_tcp_send((int64_t)({handle}), {data}, (size_t){line}, (size_t){column})");
            finish_value_releasing(out, body, types, destination, target, &call, &string_temp_releases(body, args))
        }
        "tcp_recv" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_recv((int64_t)({handle}), (int64_t)({limit}), (size_t){line}, (size_t){column})"))
        }
        "tcp_recv_exact" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_recv_exact((int64_t)({handle}), (int64_t)({limit}), (size_t){line}, (size_t){column})"))
        }
        // `tcp_recv_timeout`: Ok(text) or Err("timed out"), built into the
        // destination ReadResult layout like the other fallible I/O calls.
        "tcp_recv_timeout" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let wait = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("tcp_recv_timeout result is {other:?}, not a ReadResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_read_result _read = ae_net_tcp_recv_timeout((int64_t)({handle}), (int64_t)({limit}), (int64_t)({wait}), (size_t){line}, (size_t){column});
      if (_read.status == 0) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }}); }} }}"
            );
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");
");
            }
            Ok(())
        }
        // `tcp_accept_timeout`: Ok(handle) inside the budget, Err("timed out")
        // when no connection arrived; the runtime waits for readiness first so
        // the accept itself never blocks.
        "tcp_accept_timeout" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let wait = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("tcp_accept_timeout result is {other:?}, not an IntResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ int64_t _handle = 0; if (ae_net_tcp_accept_timeout((int64_t)({handle}), (int64_t)({wait}), &_handle, (size_t){line}, (size_t){column})) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _handle }} }} }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = ((ae_str){{ .ptr = \"timed out\", .len = 9, .owned = false }}) }} }} }}); }} }}"
            );
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");
");
            }
            Ok(())
        }
        "tcp_set_nonblocking" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let on = arg_exprs.get(1).map(String::as_str).unwrap_or("false");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_set_nonblocking((int64_t)({handle}), (bool)({on}), (size_t){line}, (size_t){column})"))
        }
        "tcp_wait_read" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let wait = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_wait_read((int64_t)({handle}), (int64_t)({wait}), (size_t){line}, (size_t){column})"))
        }
        // `tcp_try_recv`: Ok(text) (empty at EOF) or Err("would block").
        "tcp_try_recv" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("tcp_try_recv result is {other:?}, not a ReadResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_read_result _read = ae_net_tcp_try_recv((int64_t)({handle}), (int64_t)({limit}), (size_t){line}, (size_t){column});
      if (_read.status == 0) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }}); }} }}"
            );
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");
");
            }
            Ok(())
        }
        "tcp_shutdown_write" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_shutdown_write((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "udp_bind" => {
            let port = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_udp_bind((int64_t)({port}), (size_t){line}, (size_t){column})"))
        }
        "udp_port" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_udp_port((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "udp_send_to" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let host = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let port = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            let text = arg_exprs.get(3).map(String::as_str).unwrap_or("0");
            let call = format!("ae_net_udp_send_to((int64_t)({handle}), {host}, (int64_t)({port}), {text}, (size_t){line}, (size_t){column})");
            finish_value_releasing(out, body, types, destination, target, &call, &string_temp_releases(body, args))
        }
        "udp_recv_from" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_udp_recv_from((int64_t)({handle}), (int64_t)({limit}), (size_t){line}, (size_t){column})"))
        }
        // `udp_recv_timeout`: Ok(text) or Err("timed out"); an empty datagram
        // is a valid Ok("").
        "udp_recv_timeout" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let wait = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("udp_recv_timeout result is {other:?}, not a ReadResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_read_result _read = ae_net_udp_recv_timeout((int64_t)({handle}), (int64_t)({limit}), (int64_t)({wait}), (size_t){line}, (size_t){column});
      if (_read.status == 0) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }}); }} }}"
            );
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");
");
            }
            Ok(())
        }
        "tcp_close" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_close((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "tls_connect" => {
            let host = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let port = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let call = format!("ae_tls_connect({host}, (int64_t)({port}), (size_t){line}, (size_t){column})");
            finish_value_releasing(out, body, types, destination, target, &call, &string_temp_releases(body, args))
        }
        "tls_send" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let data = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let call = format!("ae_tls_send((int64_t)({handle}), {data}, (size_t){line}, (size_t){column})");
            finish_value_releasing(out, body, types, destination, target, &call, &string_temp_releases(body, args))
        }
        "tls_recv" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_tls_recv((int64_t)({handle}), (int64_t)({limit}), (size_t){line}, (size_t){column})"))
        }
        "tls_close" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_tls_close((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "term_raw_on" => finish_value(out, body, types, destination, target,
            &format!("ae_term_raw_on((size_t){line}, (size_t){column})")),
        "term_raw_off" => finish_value(out, body, types, destination, target,
            &format!("ae_term_raw_off((size_t){line}, (size_t){column})")),
        "term_read_key" => {
            let timeout = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_term_read_key((int64_t)({timeout}), (size_t){line}, (size_t){column})"))
        }
        "proc_spawn" => {
            let command = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = format!("ae_proc_spawn({command}, (size_t){line}, (size_t){column})");
            finish_value_releasing(out, body, types, destination, target, &call, &string_temp_releases(body, args))
        }
        "proc_spawn_pty" => {
            let command = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = format!("ae_proc_spawn_pty({command}, (size_t){line}, (size_t){column})");
            finish_value_releasing(out, body, types, destination, target, &call, &string_temp_releases(body, args))
        }
        "proc_pty_resize" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let rows = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let cols = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_proc_pty_resize((int64_t)({handle}), (int64_t)({rows}), (int64_t)({cols}), (size_t){line}, (size_t){column})"))
        }
        "proc_read" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let which = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_proc_read((int64_t)({handle}), (int64_t)({which}), (int64_t)({limit}), (size_t){line}, (size_t){column})"))
        }
        "proc_write" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let data = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let call = format!("ae_proc_write((int64_t)({handle}), {data}, (size_t){line}, (size_t){column})");
            finish_value_releasing(out, body, types, destination, target, &call, &string_temp_releases(body, args))
        }
        "proc_wait" | "proc_kill" | "proc_close" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let name = call.name;
            finish_value(out, body, types, destination, target,
                &format!("ae_{name}((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "term_cols" | "term_rows" => {
            let name = call.name;
            finish_value(out, body, types, destination, target,
                &format!("ae_{name}((size_t){line}, (size_t){column})"))
        }
        "lock_file" => {
            let path = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let exclusive = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let wait = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            let call = format!("ae_lock_file({path}, (int64_t)({exclusive}), (int64_t)({wait}), (size_t){line}, (size_t){column})");
            finish_value_releasing(out, body, types, destination, target, &call, &string_temp_releases(body, args))
        }
        "unlock_file" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_unlock_file((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "tcp_port" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_port((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        // Bytes readable in the receive queue (FIONREAD): the
        // language-visible half of the backpressure bound.
        "tcp_recv_queued" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_recv_queued((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "now_s" => {
            finish_value(out, body, types, destination, target, "ae_now_s()")
        }
        "now_ms" => {
            finish_value(out, body, types, destination, target, "ae_now_ms()")
        }
        "env" => {
            let name_expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("env result is {other:?}, not a ReadResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_read_result _read = ae_try_env_value({name_expr});\n      if (_read.status == 0) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }}); }} }}"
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
        "cwd" => {
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("cwd result is {other:?}, not a ReadResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_read_result _read = ae_try_cwd_value();\n      if (_read.status == 0) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }}); }} }}"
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
