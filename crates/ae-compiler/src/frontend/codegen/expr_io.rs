use super::{CodegenCtx, Emitted, drop_owned_temp, emit_expr};
use crate::frontend::*;

mod middle;
mod tail;

pub(super) fn try_emit(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Option<Emitted> {
    if let Some(emitted) = middle::try_emit(expr, out, next, moving, ctx) {
        return Some(emitted);
    }
    if let Some(emitted) = tail::try_emit(expr, out, next, ctx) {
        return Some(emitted);
    }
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
        Expr::WriteStdout(content) | Expr::WriteStderr(content) => {
            emit_write_console_expr(expr, content, out, next, ctx)
        }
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

fn emit_write_console_expr(
    expr: &Expr,
    content: &Expr,
    out: &mut String,
    next: &mut usize,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let helper = if matches!(expr, Expr::WriteStdout(_)) {
        "ae_write_stdout"
    } else {
        "ae_write_stderr"
    };
    let c = emit_expr(content, out, next, false, ctx);
    let id = *next;
    *next += 1;
    out.push_str(&format!(
        "    int64_t t{id} = {helper}(AE_VIEW({}));\n",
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
