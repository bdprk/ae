use super::*;

pub(super) fn try_emit(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Option<Emitted> {
    let emitted = match expr {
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
        Expr::ReadFileBytes(..) => super::emit_read_file_bytes_expr(expr, out, next, moving, ctx),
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
        _ => return None,
    };
    Some(emitted)
}
