use super::*;

pub(super) fn try_emit(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    ctx: &CodegenCtx<'_>,
) -> Option<Emitted> {
    let emitted = match expr {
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
        Expr::ReadLine(ty, line, col) => {
            let id = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{id} = ae_try_read_line({line}, {col});\n",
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
        Expr::SleepMs(ms) => {
            let value = emit_expr(ms, out, next, false, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!("    int64_t t{id} = ae_sleep_ms({});\n", value.text));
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
        _ => return None,
    };
    Some(emitted)
}
