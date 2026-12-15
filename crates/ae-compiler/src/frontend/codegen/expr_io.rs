use super::{CodegenCtx, Emitted, drop_owned_temp, emit_expr};
use crate::frontend::*;

pub(super) fn try_emit(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Option<Emitted> {
    let emitted = match expr {
        Expr::ReadFile(e, line, col) => {
            let t = emit_expr(e, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{id} = ae_read_file({}.ptr, {line}, {col});
",
                t.text
            ));
            // The path is only read: an owned temporary is released here, a
            // named slot keeps owning its buffer.
            if t.owned {
                drop_owned_temp(out, &t, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::String,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::WriteFile(..) => emit_write_file_expr(expr, out, next, moving, ctx),
        Expr::TcpListen(port, line, col) => {
            let p = emit_expr(port, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_net_tcp_listen({}, {line}, {col});\n",
                p.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TcpAccept(handle, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_net_tcp_accept({}, {line}, {col});\n",
                h.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TcpConnect(host, port, line, col) => {
            let h = emit_expr(host, out, next, false, ctx);
            let p = emit_expr(port, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_net_tcp_connect(AE_VIEW({}), {}, {line}, {col});\n",
                h.text, p.text
            ));
            if h.owned {
                drop_owned_temp(out, &h, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TlsConnect(host, port, line, col) => {
            let h = emit_expr(host, out, next, false, ctx);
            let p = emit_expr(port, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_tls_connect(AE_VIEW({}), {}, {line}, {col});\n",
                h.text, p.text
            ));
            if h.owned {
                drop_owned_temp(out, &h, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TcpSend(handle, data, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let d = emit_expr(data, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_net_tcp_send({}, AE_VIEW({}), {line}, {col});\n",
                h.text, d.text
            ));
            if d.owned {
                drop_owned_temp(out, &d, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TlsSend(handle, data, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let d = emit_expr(data, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_tls_send({}, AE_VIEW({}), {line}, {col});\n",
                h.text, d.text
            ));
            if d.owned {
                drop_owned_temp(out, &d, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TcpRecv(handle, limit, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let l = emit_expr(limit, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{id} = ae_net_tcp_recv({}, {}, {line}, {col});\n",
                h.text, l.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::String,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TlsRecv(handle, limit, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let l = emit_expr(limit, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{id} = ae_tls_recv({}, {}, {line}, {col});\n",
                h.text, l.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::String,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        // `tcp_recv_exact`: loop until `limit` bytes or an orderly close, so a
        // frame split across reads comes back whole (or short at EOF).
        Expr::TcpRecvExact(handle, limit, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let l = emit_expr(limit, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{id} = ae_net_tcp_recv_exact({}, {}, {line}, {col});\n",
                h.text, l.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::String,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        // `tcp_recv_timeout`: Ok(data) or Err("timed out"); the deadline
        // applies to this call only, so the next call blocks normally again.
        Expr::TcpRecvTimeout(handle, limit, wait, ty, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let l = emit_expr(limit, out, next, false, ctx);
            let w = emit_expr(wait, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_net_tcp_recv_timeout({}, {}, {}, {line}, {col});
",
                ty.c_temp(ctx),
                h.text,
                l.text,
                w.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        // Readiness surface: nonblocking mode, a readability wait, and one
        // nonblocking receive that reports would-block as data.
        Expr::TcpAcceptTimeout(handle, wait, ty, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let w = emit_expr(wait, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_net_tcp_accept_timeout({}, {}, {line}, {col});
",
                ty.c_temp(ctx),
                h.text,
                w.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TcpSetNonblocking(handle, on, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let o = emit_expr(on, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_net_tcp_set_nonblocking({}, {}, {line}, {col});
",
                h.text, o.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TcpWaitRead(handle, wait, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let w = emit_expr(wait, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    bool t{id} = ae_net_tcp_wait_read({}, {}, {line}, {col});
",
                h.text, w.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Bool,
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TcpTryRecv(handle, limit, ty, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let l = emit_expr(limit, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_net_tcp_try_recv({}, {}, {line}, {col});
",
                ty.c_temp(ctx),
                h.text,
                l.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        // Half-close: the write direction closes; the read side still reads.
        Expr::TcpShutdownWrite(handle, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_net_tcp_shutdown_write({}, {line}, {col});
",
                h.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::UdpBind(port, line, col) => {
            let p = emit_expr(port, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_net_udp_bind({}, {line}, {col});
",
                p.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::UdpPort(handle, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_net_udp_port({}, {line}, {col});
",
                h.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::UdpSendTo(handle, host, port, text, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let ho = emit_expr(host, out, next, false, ctx);
            let p = emit_expr(port, out, next, false, ctx);
            let t = emit_expr(text, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!("    int64_t t{id} = ae_net_udp_send_to({}, AE_VIEW({}), {}, AE_VIEW({}), {line}, {col});
", h.text, ho.text, p.text, t.text));
            if ho.owned {
                drop_owned_temp(out, &ho, ctx);
            }
            if t.owned {
                drop_owned_temp(out, &t, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::UdpRecvFrom(handle, limit, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let l = emit_expr(limit, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{id} = ae_net_udp_recv_from({}, {}, {line}, {col});
",
                h.text, l.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::String,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::UdpRecvTimeout(handle, limit, wait, ty, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let l = emit_expr(limit, out, next, false, ctx);
            let w = emit_expr(wait, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_net_udp_recv_timeout({}, {}, {}, {line}, {col});
",
                ty.c_temp(ctx),
                h.text,
                l.text,
                w.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TcpClose(handle, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_net_tcp_close({}, {line}, {col});\n",
                h.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TlsClose(handle, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_tls_close({}, {line}, {col});\n",
                h.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TcpPort(handle, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_net_tcp_port({}, {line}, {col});\n",
                h.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        // Bytes currently readable in the socket's receive queue (FIONREAD):
        // the language-visible half of the backpressure bound.
        Expr::TcpRecvQueued(handle, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_net_tcp_recv_queued({}, {line}, {col});\n",
                h.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TryReadFile(path, ty, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_read_file({}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::ReadFileBytes(..) => emit_read_file_bytes_expr(expr, out, next, moving, ctx),
        Expr::TryWriteFile(path, content, ty, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let c = emit_expr(content, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_write_file({}.ptr, AE_VIEW({}), {line}, {col});\n",
                ty.c_temp(ctx),
                p.text,
                c.text
            ));
            if c.owned {
                drop_owned_temp(out, &c, ctx);
            }
            // The path may be an owned temporary too (path_join of two views,
            // for instance); it is consumed by the call, not by the caller.
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TryAppendFile(path, content, ty, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let c = emit_expr(content, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_append_file({}.ptr, AE_VIEW({}), {line}, {col});\n",
                ty.c_temp(ctx),
                p.text,
                c.text
            ));
            if c.owned {
                drop_owned_temp(out, &c, ctx);
            }
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::JsonGet(doc, path, ty, line, col) => {
            let d = emit_expr(doc, out, next, false, ctx);
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_json_get({}.ptr, {}.len, {}.ptr, {}.len, {line}, {col});\n",
                ty.c_temp(ctx),
                d.text,
                d.text,
                p.text,
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            if d.owned {
                drop_owned_temp(out, &d, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::JsonInt(doc, path, ty, line, col) => {
            let d = emit_expr(doc, out, next, false, ctx);
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_json_int({}.ptr, {}.len, {}.ptr, {}.len, {line}, {col});\n",
                ty.c_temp(ctx),
                d.text,
                d.text,
                p.text,
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            if d.owned {
                drop_owned_temp(out, &d, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::JsonBool(doc, path, ty, line, col) => {
            let d = emit_expr(doc, out, next, false, ctx);
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_json_bool({}.ptr, {}.len, {}.ptr, {}.len, {line}, {col});\n",
                ty.c_temp(ctx),
                d.text,
                d.text,
                p.text,
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            if d.owned {
                drop_owned_temp(out, &d, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::JsonLen(doc, path, ty, line, col) => {
            let d = emit_expr(doc, out, next, false, ctx);
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_json_len({}.ptr, {}.len, {}.ptr, {}.len, {line}, {col});\n",
                ty.c_temp(ctx),
                d.text,
                d.text,
                p.text,
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            if d.owned {
                drop_owned_temp(out, &d, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::JsonHas(doc, path, line, col) => {
            let d = emit_expr(doc, out, next, false, ctx);
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!("    const bool t{id} = ae_json_has({}.ptr, {}.len, {}.ptr, {}.len, {line}, {col});\n", d.text, d.text, p.text, p.text));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            if d.owned {
                drop_owned_temp(out, &d, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Bool,
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::Env(variable, ty, line, col) => {
            let v = emit_expr(variable, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_env({}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                v.text
            ));
            if v.owned {
                drop_owned_temp(out, &v, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::RunCommand(program, vid, ty, line, col) => {
            out.push_str(&format!(
                "    if (!v{vid}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            let p = emit_expr(program, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_run_command({}.ptr, &v{vid}, {line}, {col});\n",
                ty.c_temp(ctx),
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::F64VecNew(line, col) => Emitted {
            text: format!("ae_gvec_new((int64_t)sizeof(double), NULL, {line}, {col})"),
            ty: vector_type(ctx, Type::Float(FloatTy::F64)),
            owned: true,
            moves: Vec::new(),
            materialized: true,
        },
        Expr::StrVecNew(line, col) => Emitted {
            text: format!("ae_strvec_new({line}, {col})"),
            ty: vector_type(ctx, Type::String),
            owned: true,
            moves: Vec::new(),
            materialized: false,
        },
        Expr::ReadStdin(ty, line, col) => {
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_read_stdin({line}, {col});\n",
                ty.c_temp(ctx)
            ));
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::Cwd(ty, line, col) => {
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_cwd({line}, {col});\n",
                ty.c_temp(ctx)
            ));
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::NowMs => {
            let id = *next;
            *next += 1;
            out.push_str(&format!("    int64_t t{id} = ae_now_ms();\n"));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::NowS => {
            let id = *next;
            *next += 1;
            out.push_str(&format!("    int64_t t{id} = ae_now_s();\n"));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TermRawOn(line, col) => {
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_term_raw_on({line}, {col});\n"
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TermRawOff(line, col) => {
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_term_raw_off({line}, {col});\n"
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TermCols(line, col) => {
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_term_cols({line}, {col});\n"
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TermRows(line, col) => {
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_term_rows({line}, {col});\n"
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TermReadKey(timeout, line, col) => {
            let t = emit_expr(timeout, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{id} = ae_term_read_key({}, {line}, {col});\n",
                t.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::String,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::ProcSpawn(command, line, col) => {
            let c = emit_expr(command, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_proc_spawn(AE_VIEW({}), {line}, {col});\n",
                c.text
            ));
            if c.owned {
                drop_owned_temp(out, &c, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::ProcSpawnPty(command, line, col) => {
            let c = emit_expr(command, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_proc_spawn_pty(AE_VIEW({}), {line}, {col});
",
                c.text
            ));
            if c.owned {
                drop_owned_temp(out, &c, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::ProcPtyResize(handle, rows, cols, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let r = emit_expr(rows, out, next, false, ctx);
            let c = emit_expr(cols, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_proc_pty_resize({}, {}, {}, {line}, {col});
",
                h.text, r.text, c.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::ProcRead(handle, which, limit, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let w = emit_expr(which, out, next, false, ctx);
            let l = emit_expr(limit, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{id} = ae_proc_read({}, {}, {}, {line}, {col});\n",
                h.text, w.text, l.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::String,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::ProcWrite(handle, data, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let d = emit_expr(data, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_proc_write({}, AE_VIEW({}), {line}, {col});\n",
                h.text, d.text
            ));
            if d.owned {
                drop_owned_temp(out, &d, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::ProcWait(handle, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_proc_wait({}, {line}, {col});\n",
                h.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::ProcKill(handle, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_proc_kill({}, {line}, {col});\n",
                h.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::ProcClose(handle, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_proc_close({}, {line}, {col});\n",
                h.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::PluginOpen(path, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_plugin_open(AE_VIEW({}), {line}, {col});\n",
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::PluginCall(handle, symbol, input, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let s = emit_expr(symbol, out, next, false, ctx);
            let i = emit_expr(input, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{id} = ae_plugin_call({}, AE_VIEW({}), AE_VIEW({}), {line}, {col});\n", h.text, s.text, i.text));
            if s.owned {
                drop_owned_temp(out, &s, ctx);
            }
            if i.owned {
                drop_owned_temp(out, &i, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::String,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::PluginClose(handle, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_plugin_close({}, {line}, {col});\n",
                h.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::LockFile(path, exclusive, wait, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let e = emit_expr(exclusive, out, next, false, ctx);
            let w = emit_expr(wait, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_lock_file(AE_VIEW({}), {}, {}, {line}, {col});\n",
                p.text, e.text, w.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::UnlockFile(handle, line, col) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_unlock_file({}, {line}, {col});\n",
                h.text
            ));
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }

        Expr::TryListDir(path, ty, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_list_dir({}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::PathJoin(dir, name, line, col) => {
            let d = emit_expr(dir, out, next, false, ctx);
            let n = emit_expr(name, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{id} = ae_path_join(AE_VIEW({}), AE_VIEW({}), {line}, {col});\n",
                d.text, n.text
            ));
            if d.owned {
                drop_owned_temp(out, &d, ctx);
            }
            if n.owned {
                drop_owned_temp(out, &n, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::String,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::PathName(path, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{id} = ae_path_name(AE_VIEW({}), {line}, {col});\n",
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::String,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::PathParent(path, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{id} = ae_path_parent(AE_VIEW({}), {line}, {col});\n",
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::String,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TryFileInfo(path, ty, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_file_info({}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TryCopyFile(from, to, ty, line, col) => {
            let a = emit_expr(from, out, next, false, ctx);
            let b = emit_expr(to, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_copy_file({}.ptr, {}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                a.text,
                b.text
            ));
            if a.owned {
                drop_owned_temp(out, &a, ctx);
            }
            if b.owned {
                drop_owned_temp(out, &b, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TryReadLink(path, ty, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_read_link({}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TryRealPath(path, ty, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_real_path({}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TrySymlink(target, link, ty, line, col) => {
            let a = emit_expr(target, out, next, false, ctx);
            let b = emit_expr(link, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_symlink({}.ptr, {}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                a.text,
                b.text
            ));
            if a.owned {
                drop_owned_temp(out, &a, ctx);
            }
            if b.owned {
                drop_owned_temp(out, &b, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TryRenamePath(from, to, ty, line, col) => {
            let a = emit_expr(from, out, next, false, ctx);
            let b = emit_expr(to, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_rename_path({}.ptr, {}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                a.text,
                b.text
            ));
            if a.owned {
                drop_owned_temp(out, &a, ctx);
            }
            if b.owned {
                drop_owned_temp(out, &b, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TryRemoveFile(path, ty, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_remove_file({}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TryRemoveDir(path, ty, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_remove_dir({}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::TryCreateDir(path, ty, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_create_dir({}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::SetCwd(path, ty, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_set_cwd({}.ptr, {line}, {col});\n",
                ty.c_temp(ctx),
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::Utf8Len(e, line, col) => {
            let t = emit_expr(e, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{id} = ae_utf8_len(AE_VIEW({}), {line}, {col});\n",
                t.text
            ));
            if t.owned {
                drop_owned_temp(out, &t, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Int(IntTy::I64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::PathExists(path, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    bool t{id} = ae_path_exists({}.ptr, {line}, {col});\n",
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Bool,
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::PathIsDir(path, line, col) => {
            let p = emit_expr(path, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    bool t{id} = ae_path_is_dir({}.ptr, {line}, {col});\n",
                p.text
            ));
            if p.owned {
                drop_owned_temp(out, &p, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Bool,
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::ParseInt(text, ty, line, col) => {
            let t = emit_expr(text, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_parse_int(AE_VIEW({}), {line}, {col});\n",
                ty.c_temp(ctx),
                t.text
            ));
            if t.owned {
                drop_owned_temp(out, &t, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        Expr::ParseF64(text, line, col) => {
            let t = emit_expr(text, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    double t{id} = ae_parse_f64(AE_VIEW({}), {line}, {col});\n",
                t.text
            ));
            if t.owned {
                drop_owned_temp(out, &t, ctx);
            }
            Emitted {
                text: format!("t{id}"),
                ty: Type::Float(FloatTy::F64),
                owned: false,
                moves: Vec::new(),
                materialized: true,
            }
        }
        _ => return None,
    };
    Some(emitted)
}

fn emit_write_file_expr(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    _moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let Expr::WriteFile(path, content, line, col) = expr else {
        unreachable!("emit_write_file_expr is only called for its own expression variant")
    };
    let p = emit_expr(path, out, next, false, ctx);
    let c = emit_expr(content, out, next, false, ctx);
    let id = *next;
    *next += 1;
    // The C entry point takes the path in the owned-shape
    // `ae_string`; a view materializes the value form first (one
    // evaluation — the temporary is bound before use).
    let path_c = if p.ty == Type::StrView {
        let pid = *next;
        *next += 1;
        out.push_str(&format!(
            "    ae_string p{pid} = ((ae_string){{ ({}).ptr, ({}).len }});\n",
            p.text, p.text
        ));
        format!("p{pid}")
    } else {
        p.text.clone()
    };
    out.push_str(&format!(
        "    int64_t t{id} = ae_write_file({path_c}, AE_VIEW({}), {line}, {col});
",
        c.text
    ));
    // Both operands are read, never consumed by the call.
    if p.owned {
        drop_owned_temp(out, &p, ctx);
    }
    if c.owned {
        drop_owned_temp(out, &c, ctx);
    }
    Emitted {
        text: format!("t{id}"),
        ty: Type::Int(IntTy::I64),
        owned: false,
        moves: Vec::new(),
        materialized: true,
    }
}

fn emit_read_file_bytes_expr(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    _moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let Expr::ReadFileBytes(path, offset, limit, ty, line, col) = expr else {
        unreachable!("emit_read_file_bytes_expr is only called for its own expression variant")
    };
    let p = emit_expr(path, out, next, false, ctx);
    let o = emit_expr(offset, out, next, false, ctx);
    let l = emit_expr(limit, out, next, false, ctx);
    let id = *next;
    *next += 1;
    let emitted = match ty {
        Type::Enum(_, eid) => {
            // The try form builds the enum in place: the error string
            // is a static message from the runtime (never released),
            // and the byte vector moves into the Ok variant (on the
            // Err path it is the empty vector the runtime produced).
            let chunk = id;
            let err = id + 1;
            let _ = next;
            *next += 2;
            out.push_str(&format!(
                    "    ae_gvec t{chunk};\n    const char *t{err} = ae_read_file_bytes_into({p}.ptr, {o}, {l}, &t{chunk});\n",
                    chunk = chunk, err = err, p = p.text, o = o.text, l = l.text));
            let result_id = *next;
            *next += 1;
            out.push_str(&format!(
                    "    {}t{result_id} = t{err} ? (ae_e{eid}) {{ AE_BYTES_ERR, {{ .v1 = {{ ae_str_from(t{err}, {line}, {col}) }} }} }} : (ae_e{eid}) {{ AE_BYTES_OK, {{ .v0 = {{ t{chunk} }} }} }};\n",
                    ty.c_temp(ctx), eid = eid, err = err, chunk = chunk, line = line, col = col));
            Emitted {
                text: format!("t{result_id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
        _ => {
            out.push_str(&format!(
                "    ae_gvec t{id} = ae_read_file_bytes({p}.ptr, {o}, {l}, {line}, {col});\n",
                id = id,
                p = p.text,
                o = o.text,
                l = l.text,
                line = line,
                col = col
            ));
            Emitted {
                text: format!("t{id}"),
                ty: *ty,
                owned: true,
                moves: Vec::new(),
                materialized: true,
            }
        }
    };
    if p.owned {
        drop_owned_temp(out, &p, ctx);
    }
    emitted
}
