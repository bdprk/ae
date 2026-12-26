use super::{
    CodegenCtx, drop_owned_temp, emit_expr, forfeit_member, null_moves, release_member, release_var,
};
use crate::frontend::*;

mod values;

pub(in crate::frontend) fn emit_print(
    printed: &Printed,
    out: &mut String,
    next: &mut usize,
    ctx: &CodegenCtx<'_>,
) {
    match printed {
        Printed::Expr(e) => {
            let t = emit_expr(e, out, next, false, ctx);
            match t.ty {
                Type::String | Type::StrView => {
                    let pv = *next;
                    *next += 1;
                    out.push_str(&format!("    ae_strview t{pv} = AE_VIEW({});\n", t.text));
                    out.push_str(&format!("    ae_print_view(t{pv});\n"));
                    if t.owned {
                        drop_owned_temp(out, &t, ctx);
                    }
                }
                Type::Bool => out.push_str(&format!("    ae_print_bool({});\n", t.text)),
                Type::Float(FloatTy::F64) => {
                    out.push_str(&format!("    ae_f64_print({});\n", t.text))
                }
                Type::Float(FloatTy::F32) => {
                    out.push_str(&format!("    ae_f64_print((double)({}));\n", t.text))
                }
                Type::Char => out.push_str(&format!("    ae_print_char({});\n", t.text)),
                Type::Int(IntTy::U64 | IntTy::Usize) => {
                    out.push_str(&format!("    ae_print_u64((uint64_t)({}));\n", t.text))
                }
                _ => out.push_str(&format!("    ae_print_i64({});\n", t.text)),
            }
        }
        Printed::Text(text) => emit_print_text(text, out),
    }
}

// The lexer has validated the C escapes. Keep the literal out of format strings.
pub(in crate::frontend) fn emit_print_text(text: &str, out: &mut String) {
    out.push_str(&format!("    ae_print_cstr(\"{text}\");\n"));
}

fn emit_propagation_payload(
    out: &mut String,
    subject: &str,
    layout: usize,
    variant: usize,
    fields: &[Type],
    binding: Option<(usize, Type)>,
    ctx: &CodegenCtx<'_>,
) {
    if let Some((id, ty)) = binding {
        out.push_str(&format!(
            "    {}v{id} = {subject}.u.v{variant}.p0;\n",
            ty.c_temp(ctx)
        ));
    } else {
        for (index, field) in fields.iter().enumerate() {
            if is_owned_type(*field, ctx.structs, ctx.enums) {
                release_member(
                    out,
                    &format!("{subject}.u.v{variant}.p{index}"),
                    *field,
                    ctx,
                );
            }
        }
    }
    if !ctx.enums[layout].is_copy {
        out.push_str(&format!("    ae_e{layout}_forfeit(&{subject});\n"));
    }
}

pub(in crate::frontend) fn emit_value_before_cleanup(
    expr: &Expr,
    frees: &[(usize, Type)],
    out: &mut String,
    next: &mut usize,
    moving: bool,
    ctx: &CodegenCtx<'_>,
) -> String {
    let value = emit_expr(expr, out, next, moving, ctx);
    // An inline value can still refer to storage a destructor can modify.
    let result = if value.ty == Type::Unit {
        String::new()
    } else if frees.is_empty() {
        value.text
    } else {
        let id = *next;
        *next += 1;
        out.push_str(&format!(
            "    {}t{id} = {};\n",
            value.ty.c_temp(ctx),
            value.text
        ));
        format!("t{id}")
    };
    for &(id, ty) in frees {
        if !value.moves.iter().any(|&(moved, _)| moved == id) {
            release_var(out, id, ty, ctx);
        }
    }
    null_moves(out, &value.moves, ctx);
    result
}

/// The C lvalue of a field move's source place (`v3.inner.name`).
fn field_move_member(field_move: &FieldMove) -> String {
    let path = field_move
        .path
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(".");
    format!("v{}.{}", field_move.source, path)
}

pub(in crate::frontend) fn emit_statements(
    stmts: &[Statement],
    out: &mut String,
    next: &mut usize,
    ctx: &CodegenCtx<'_>,
) {
    for stmt in stmts {
        if values::emit_value_statement(stmt, out, next, ctx) {
            continue;
        }
        match stmt {
            Statement::Return(expr, frees) => {
                let result = emit_value_before_cleanup(expr, frees, out, next, true, ctx);
                if result.is_empty() {
                    out.push_str("    return;\n");
                } else {
                    out.push_str(&format!("    return {result};\n"));
                }
            }
            Statement::ReturnField {
                value: e,
                field_move,
                frees,
            } => {
                // ADR-0250: copy the moved field into the return temporary,
                // forfeit the source place, then run the scope releases. The
                // source's release skips the zeroed field, so the returned
                // bytes are freed exactly once by the caller.
                let t = emit_expr(e, out, next, true, ctx);
                let id = *next;
                *next += 1;
                out.push_str(&format!("    {}t{id} = {};\n", t.ty.c_temp(ctx), t.text));
                forfeit_member(
                    out,
                    &field_move_member(field_move),
                    field_move.field_ty(),
                    ctx,
                );
                for &(fid, fty) in frees {
                    if !t.moves.iter().any(|&(moved, _)| moved == fid) {
                        release_var(out, fid, fty, ctx);
                    }
                }
                null_moves(out, &t.moves, ctx);
                out.push_str(&format!("    return t{id};\n"));
            }
            Statement::Declare(id, e) => {
                // A closure binding names its generated function and stores
                // nothing, so the declaration emits no C at all (ADR-0188).
                if matches!(e, Expr::ClosureLit(_)) {
                } else {
                    let t = emit_expr(e, out, next, true, ctx);
                    if t.ty != Type::Unit {
                        out.push_str(&format!("    {}v{id} = {};\n", t.ty.c_temp(ctx), t.text));
                    }
                    null_moves(out, &t.moves, ctx);
                }
            }
            Statement::DeclareFromField {
                dest: id,
                value: e,
                field_move,
            } => {
                // ADR-0250: copy the moved field header into the new slot,
                // then forfeit only that leaf of the source struct. Copy
                // fields keep their values, so disjoint reads stay valid;
                // the source's release handles the remaining fields.
                let t = emit_expr(e, out, next, true, ctx);
                if t.ty != Type::Unit {
                    out.push_str(&format!("    {}v{id} = {};\n", t.ty.c_temp(ctx), t.text));
                }
                null_moves(out, &t.moves, ctx);
                forfeit_member(
                    out,
                    &field_move_member(field_move),
                    field_move.field_ty(),
                    ctx,
                );
            }
            Statement::DeclareFromElement {
                dest: id,
                element_move,
                ..
            } => {
                let ElementMove {
                    source,
                    index,
                    elem_ty,
                    line,
                    column,
                    ..
                } = element_move;
                // ADR-0250 vector rung: copy the element into the new binding
                // and zero only that slot. The vector's length and its other
                // elements stay valid; its release skips the zeroed slot, so
                // the moved bytes are freed exactly once by the destination.
                out.push_str(&format!(
                    "    if (!v{source}.data) ae_fail(\"use of moved vector\", {line}, {column});\n"
                ));
                let i = emit_expr(index, out, next, false, ctx);
                match elem_ty {
                    Type::String => out.push_str(&format!(
                        "    ae_string v{id} = ae_strvec_take(&v{source}, {}, {line}, {column});\n",
                        i.text
                    )),
                    _ => {
                        let c_elem = c_output::c_type_field(*elem_ty, ctx);
                        out.push_str(&format!(
                            "    {c_elem} v{id};\n    ae_gvec_take_elem(&v{source}, {}, &v{id}, sizeof(v{id}), {line}, {column});\n",
                            i.text
                        ));
                    }
                }
                null_moves(out, &i.moves, ctx);
            }
            Statement::Array(id, values, elem_ty) => {
                let items: Vec<_> = values
                    .iter()
                    .map(|e| emit_expr(e, out, next, false, ctx).text)
                    .collect();
                out.push_str(&format!(
                    "    {} v{id}[{}] = {{",
                    c_output::c_type_field(*elem_ty, ctx),
                    items.len()
                ));
                for item in items {
                    out.push_str(&format!("{item},"));
                }
                out.push_str("};\n");
            }
            Statement::Store(id, len, index, value, line, col, _) => {
                // The same constant-index proof the read uses (M2.10):
                // in range, the check elides; out of range, it stays and
                // traps at the same site.
                let constant_in_range =
                    matches!(index, Expr::Number(n) if *n >= 0 && (*n as usize) < *len);
                let i = emit_expr(index, out, next, false, ctx);
                let slot = if constant_in_range {
                    match index {
                        Expr::Number(n) => format!("{n}"),
                        _ => unreachable!(),
                    }
                } else {
                    let checked = *next;
                    *next += 1;
                    out.push_str(&format!(
                        "    size_t t{checked} = ae_index({}, {len}, {line}, {col});\n",
                        i.text
                    ));
                    format!("t{checked}")
                };
                let value = emit_expr(value, out, next, false, ctx);
                out.push_str(&format!("    v{id}[{slot}] = {};\n", value.text));
            }
            Statement::Sort(id, elem_ty, line, col) => {
                out.push_str(&format!(
                    "    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"
                ));
                // Strings keep their byte-order sort; i64 and f64 vectors are
                // `ae_gvec` and sort in place through qsort, f64 by the
                // documented total order.
                let callee = match elem_ty {
                    Type::String => "ae_strvec_sort",
                    Type::Float(_) => "ae_gvec_sort_f64",
                    _ => "ae_gvec_sort_i64",
                };
                out.push_str(&format!("    {callee}(&v{id});\n"));
            }
            Statement::Reverse(id, elem_ty, line, col) => {
                out.push_str(&format!(
                    "    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"
                ));
                let callee = match elem_ty {
                    Type::String => "ae_strvec_reverse",
                    _ => "ae_gvec_reverse_i64",
                };
                out.push_str(&format!("    {callee}(&v{id});\n"));
            }
            Statement::Print(printed) => emit_print(printed, out, next, ctx),
            Statement::Exit(code, frees) => {
                let result = emit_value_before_cleanup(code, frees, out, next, false, ctx);
                out.push_str(&format!("    ae_exit({result});\n"));
            }
            Statement::Assert(condition, line, col) => {
                let t = emit_expr(condition, out, next, false, ctx);
                out.push_str(&format!(
                    "    if (!({})) ae_fail(\"assertion failed\", {line}, {col});\n",
                    t.text
                ));
            }
            Statement::If(condition, yes, no) => {
                let cond = emit_expr(condition, out, next, false, ctx);
                out.push_str(&format!("    if ({}) {{\n", cond.text));
                emit_statements(yes, out, next, ctx);
                out.push_str("    } else {\n");
                emit_statements(no, out, next, ctx);
                out.push_str("    }\n");
            }
            Statement::While(condition, body) => {
                out.push_str("    while (1) {\n");
                let cond = emit_expr(condition, out, next, false, ctx);
                out.push_str(&format!("    if (!({})) break;\n", cond.text));
                emit_statements(body, out, next, ctx);
                out.push_str("    }\n");
            }
            // The while(1) form re-evaluates the condition after `continue`.
            Statement::Break => out.push_str("    break;\n"),
            Statement::Continue(label) => match label {
                // In a for loop, continue must still run the increment.
                Some(label) => out.push_str(&format!("    goto ae_next_{label};\n")),
                None => out.push_str("    continue;\n"),
            },
            // `m[key] = value;` copies the key into the table, so the key
            // expression may be a temporary or a view. A string map copies
            // its value too: the table owns the copy, the operand stays.
            Statement::MapPut(place, key, value, line, col) => {
                let k = emit_expr(key, out, next, false, ctx);
                let generic = place.kind() == MapKind::Generic;
                let v = emit_expr(value, out, next, generic, ctx);
                let put_fn = if generic && place.key_is_int(ctx) {
                    "ae_gmap_iput".to_owned()
                } else {
                    format!("{}_put", place.family())
                };
                let put_recv = match place {
                    MapPlace::Pointer(expr, _, _) => {
                        let e = emit_expr(expr, out, next, false, ctx);
                        let recv = match expr.as_ref() {
                            Expr::VecIndex(.., ty) | Expr::VecIndexOf(.., ty)
                                if matches!(ty, Type::MapOf(_)) =>
                            {
                                format!("&({})", e.text)
                            }
                            _ => e.text,
                        };
                        format!("({} *){}", place.family(), recv)
                    }
                    _ => {
                        if place.by_ref() {
                            format!("&{}", place.text())
                        } else {
                            format!("({} *){}", place.family(), place.text())
                        }
                    }
                };
                let value_arg = if generic {
                    format!("&{}", v.text)
                } else if place.str_value() {
                    format!("AE_VIEW({})", v.text)
                } else {
                    v.text.clone()
                };
                let key_arg = if place.key_is_int(ctx) {
                    k.text.clone()
                } else {
                    format!("AE_VIEW({})", k.text)
                };
                out.push_str(&format!(
                    "    {put_fn}({put_recv}, {key_arg}, {value_arg}, {line}, {col});\n"
                ));
                null_moves(out, &k.moves, ctx);
                null_moves(out, &v.moves, ctx);
                if k.owned {
                    drop_owned_temp(out, &k, ctx);
                }
                if v.owned && generic {
                    forfeit_member(out, &v.text, v.ty, ctx);
                } else if v.owned {
                    drop_owned_temp(out, &v, ctx);
                }
            }
            // Propagating a result returns the error value itself after every
            // live owned value is released, so the failure path owns nothing
            // the caller could reach. The Ok payload moves out of the enum and
            // the enum is then forfeited, which is what keeps it from being
            // freed twice.
            Statement::Propagate(value, ty, fields, binding, frees, target) => {
                let t = emit_expr(value, out, next, true, ctx);
                let eid = match ty {
                    Type::Enum(_, k) => *k,
                    _ => unreachable!("propagation is enum-typed"),
                };
                null_moves(out, &t.moves, ctx);
                out.push_str(&format!("    if ({}.tag == AE_E{eid}_1) {{\n", t.text));
                for &(id, vty) in frees {
                    if t.moves.iter().any(|&(m, _)| m == id) {
                        continue;
                    }
                    release_var(out, id, vty, ctx);
                }
                match target {
                    PropagationTarget::Same => {
                        out.push_str(&format!("        return {};\n", t.text));
                    }
                    PropagationTarget::ErrorContextFromString {
                        target_ty,
                        struct_id,
                        context,
                        ..
                    } => {
                        let Type::Enum(_, target_eid) = *target_ty else {
                            unreachable!("the parser admits only enum targets");
                        };
                        let error_id = *next;
                        *next += 1;
                        out.push_str(&format!(
                            "        ae_t{struct_id} t{error_id} = {{ 0, {}.u.v1.p0, ae_str_from(\"{context}\", 0, 0) }};\n",
                            t.text
                        ));
                        out.push_str(&format!("        ae_e{eid}_forfeit(&{});\n", t.text));
                        let converted = *next;
                        *next += 1;
                        out.push_str(&format!(
                            "        ae_e{target_eid} t{converted} = {{ AE_E{target_eid}_1, {{ .v1 = {{ t{error_id} }} }} }};\n"
                        ));
                        out.push_str(&format!("        return t{converted};\n"));
                    }
                    PropagationTarget::FromFn {
                        target_ty,
                        target_error,
                        fn_id,
                        ..
                    } => {
                        let Type::Enum(_, target_eid) = *target_ty else {
                            unreachable!("the parser admits only enum targets");
                        };
                        let err_c_ty = match *target_error {
                            Type::Struct(sid) => format!("ae_t{sid}"),
                            Type::Enum(_, eid) => format!("ae_e{eid}"),
                            _ => unreachable!("the parser admits only struct/enum From targets"),
                        };
                        let error_id = *next;
                        *next += 1;
                        out.push_str(&format!(
                            "        {err_c_ty} t{error_id} = ae_fn_{fn_id}({}.u.v1.p0);\n",
                            t.text
                        ));
                        out.push_str(&format!("        ae_e{eid}_forfeit(&{});\n", t.text));
                        let converted = *next;
                        *next += 1;
                        out.push_str(&format!(
                            "        ae_e{target_eid} t{converted} = {{ AE_E{target_eid}_1, {{ .v1 = {{ t{error_id} }} }} }};\n"
                        ));
                        out.push_str(&format!("        return t{converted};\n"));
                    }
                }
                out.push_str("    }\n");
                emit_propagation_payload(out, &t.text, eid, 0, fields, *binding, ctx);
            }
            // Arms become an if/else chain rather than a C switch: a `break`
            // in an arm body must leave the enclosing loop, which a switch
            // would swallow. Coverage is exhaustive, so no fall-through case
            // is needed.
            Statement::Match(subject, _, arms) => {
                let mut first = true;
                for arm in arms {
                    let mut conds = Vec::new();
                    collect_pattern_conditions(&arm.pattern, &format!("v{subject}"), &mut conds);
                    if conds.is_empty() {
                        if first {
                            out.push_str("    if (1) {\n");
                        } else {
                            out.push_str("    } else {\n");
                        }
                    } else {
                        let test = conds.join(" && ");
                        if first {
                            out.push_str(&format!("    if ({test}) {{\n"));
                        } else {
                            out.push_str(&format!("    }} else if ({test}) {{\n"));
                        }
                    }
                    first = false;
                    for (bid, pty, path) in &arm.bindings {
                        emit_payload_binding(out, *bid, *subject, path, *pty, ctx);
                    }
                    emit_statements(&arm.body, out, next, ctx);
                }
                if !first {
                    out.push_str("    }\n");
                }
            }
            // CFG-only (M2.3): the match lowering puts a variant's payload
            // bindings at the top of the arm's block. The parser never emits
            // one into the tree, so this arm runs only when the MIR backend
            // emits a match's arm blocks.
            Statement::TakePropagationPayload(subject, ty, variant, fields, binding) => {
                let Type::Enum(_, layout) = *ty else {
                    unreachable!("propagation requires an enum")
                };
                emit_propagation_payload(
                    out,
                    &format!("v{subject}"),
                    layout,
                    *variant,
                    fields,
                    *binding,
                    ctx,
                );
            }
            Statement::BindPayload(bid, subject, path, pty) => {
                emit_payload_binding(out, *bid, *subject, path, *pty, ctx);
            }
            Statement::For(var, end_var, body, label, line, col) => {
                out.push_str("    while (1) {\n");
                out.push_str(&format!("    if (!(v{var} < v{end_var})) break;\n"));
                emit_statements(body, out, next, ctx);
                out.push_str(&format!("    ae_next_{label}: ;\n"));
                out.push_str(&format!("    v{var} = ae_add(v{var}, 1, {line}, {col});\n"));
                out.push_str("    }\n");
            }
            Statement::ResetTokens(cursor, iteration) => {
                out.push_str(&format!(
                    "    ae_tokens v{iteration} = v{cursor};\n    ae_tokens_reset(&v{iteration});\n"
                ));
            }
            Statement::AdvanceTokens(_, cursor, elem, advanced) => {
                out.push_str(&format!(
                    "    ae_strview v{elem};\n    bool v{advanced} = ae_tokens_next(&v{cursor}, &v{elem});\n"
                ));
            }
            Statement::ForTokens(cursor, elem, body, label, _line, _col) => {
                // Restart the cursor so a second loop over the same binding
                // behaves like the first; the element is a view into the base,
                // never a copy.
                out.push_str(&format!("    ae_tokens ae_cursor_{elem} = v{cursor};\n    ae_tokens_reset(&ae_cursor_{elem});\n"));
                out.push_str("    while (1) {\n");
                out.push_str(&format!("    ae_strview v{elem};\n"));
                out.push_str(&format!(
                    "    if (!ae_tokens_next(&ae_cursor_{elem}, &v{elem})) break;\n"
                ));
                emit_statements(body, out, next, ctx);
                out.push_str(&format!("    ae_next_{label}: ;\n"));
                out.push_str("    }\n");
            }
            Statement::Frees(ids) => {
                for &(id, ty) in ids {
                    release_var(out, id, ty, ctx);
                }
            }
            // M2.12 slice 1: the block's inner statements emit inline; the
            // braces are a scoping container until unchecked operations land.
            Statement::Unsafe(inner) => {
                out.push_str(
                    "    {
",
                );
                emit_statements(inner, out, next, ctx);
                out.push_str(
                    "    }
",
                );
            }
            // M2.12 slice 3: the write goes through the pointer's address.
            Statement::PtrStore(id, value, _line, _column) => {
                let t = emit_expr(value, out, next, false, ctx);
                out.push_str(&format!(
                    "    AE_PTR_WRITE(v{id}, {});
",
                    t.text
                ));
                null_moves(out, &t.moves, ctx);
            }
            // spec/concurrency.md §8: the store is the seq_cst release that
            // a later load in another thread observes.
            Statement::AtomicStore(handle, value) => {
                let a = emit_expr(handle, out, next, false, ctx);
                let v = emit_expr(value, out, next, false, ctx);
                out.push_str(&format!(
                    "    ae_cell_store({}, {});
",
                    a.text, v.text
                ));
            }
            Statement::SharedSet(handle, value, sid) => {
                let h = emit_expr(handle, out, next, false, ctx);
                let v = emit_expr(value, out, next, false, ctx);
                let elem_c = c_type_field(ctx.shared_types_get(*sid), ctx);
                out.push_str(&format!(
                    "    *({elem_c} *)({}.box) = {};\n",
                    h.text, v.text
                ));
            }
            Statement::ChanClose(handle) => {
                let c = emit_expr(handle, out, next, false, ctx);
                out.push_str(&format!("    ae_chan_close({});\n", c.text));
            }
            Statement::TaskSpawn(ex, slots, _callable, cid, line, column) => {
                let e = emit_expr(ex, out, next, false, ctx);
                let fn_id = ctx.closure_fn_id(*cid);
                let entry = format!("ae_thread_entry_{fn_id}");
                let ctx_ty = format!("ae_thread_ctx_{fn_id}");
                let t = *next;
                *next += 1;
                out.push_str(&format!(
                    "    {ctx_ty} *ctx{t} = ae_alloc(sizeof({ctx_ty}), {line}, {column});\n"
                ));
                let mut moves = Vec::new();
                for (index, slot) in slots.iter().enumerate() {
                    let value = emit_expr(slot, out, next, true, ctx);
                    moves.extend(value.moves);
                    out.push_str(&format!("    ctx{t}->f{index} = {};\n", value.text));
                }
                null_moves(out, &moves, ctx);
                out.push_str(&format!(
                    "    ae_task_spawn({}, {entry}, ctx{t});\n",
                    e.text
                ));
            }
            Statement::TaskYield => {
                out.push_str("    ae_task_yield();\n");
            }
            Statement::ScopeSpawn(sc, slots, _callable, cid, line, column) => {
                let s = emit_expr(sc, out, next, false, ctx);
                let fn_id = ctx.closure_fn_id(*cid);
                let entry = format!("ae_thread_entry_{fn_id}");
                let ctx_ty = format!("ae_thread_ctx_{fn_id}");
                let t = *next;
                *next += 1;
                out.push_str(&format!(
                    "    {ctx_ty} *ctx{t} = ae_alloc(sizeof({ctx_ty}), {line}, {column});\n"
                ));
                let mut moves = Vec::new();
                for (index, slot) in slots.iter().enumerate() {
                    let value = emit_expr(slot, out, next, true, ctx);
                    moves.extend(value.moves);
                    out.push_str(&format!("    ctx{t}->f{index} = {};\n", value.text));
                }
                null_moves(out, &moves, ctx);
                out.push_str(&format!(
                    "    ae_scope_spawn({}, {entry}, ctx{t});\n",
                    s.text
                ));
            }
            Statement::PoolSpawn(p, slots, _callable, cid, line, column) => {
                let s = emit_expr(p, out, next, false, ctx);
                let fn_id = ctx.closure_fn_id(*cid);
                let entry = format!("ae_thread_entry_{fn_id}");
                let ctx_ty = format!("ae_thread_ctx_{fn_id}");
                let t = *next;
                *next += 1;
                out.push_str(&format!(
                    "    {ctx_ty} *ctx{t} = ae_alloc(sizeof({ctx_ty}), {line}, {column});\n"
                ));
                let mut moves = Vec::new();
                for (index, slot) in slots.iter().enumerate() {
                    let value = emit_expr(slot, out, next, true, ctx);
                    moves.extend(value.moves);
                    out.push_str(&format!("    ctx{t}->f{index} = {};\n", value.text));
                }
                null_moves(out, &moves, ctx);
                out.push_str(&format!(
                    "    ae_pool_spawn({}, {entry}, ctx{t});\n",
                    s.text
                ));
            }
            _ => {}
        }
    }
}

fn collect_pattern_conditions(pattern: &CompiledPattern, place: &str, out: &mut Vec<String>) {
    match pattern {
        CompiledPattern::Wildcard | CompiledPattern::Binding => {}
        CompiledPattern::Variant {
            eid,
            variant,
            fields,
        } => {
            out.push(format!("{place}.tag == AE_E{eid}_{variant}"));
            for (fidx, _, subpat) in fields {
                let sub_place = format!("{place}.u.v{variant}.p{fidx}");
                collect_pattern_conditions(subpat, &sub_place, out);
            }
        }
    }
}

// One match arm's payload binding, as both backends emit it (M2.3): a
// view/borrow/copy read of the matched variant's payload slot. String
// payloads bind as read-only views, vector payloads as read-only borrows,
// and scalars as plain copies — nothing is ever moved out of a matched enum.
pub(in crate::frontend) fn emit_payload_binding(
    out: &mut String,
    bid: usize,
    subject: usize,
    path: &[(usize, usize)],
    pty: Type,
    ctx: &CompileContext,
) {
    let mut member = format!("v{subject}");
    for (variant, index) in path {
        member.push_str(&format!(".u.v{variant}.p{index}"));
    }
    match pty {
        Type::String => out.push_str(&format!("    ae_strview v{bid} = AE_VIEW({member});\n")),
        Type::Bool => out.push_str(&format!("    bool v{bid} = {member};\n")),
        Type::Float(width) => out.push_str(&format!("    {} v{bid} = {member};\n", width.c_name())),
        Type::Char => out.push_str(&format!("    uint32_t v{bid} = {member};\n")),
        Type::Vector(elem_id) => out.push_str(&format!(
            "    const {} *v{bid} = &{member};\n",
            c_output::vector_family(ctx, elem_id)
        )),
        Type::Int(width) => out.push_str(&format!("    {} v{bid} = {member};\n", width.c_name())),
        Type::Fn(sig) => out.push_str(&format!("    ae_fn_t{sig} v{bid} = {member};\n")),
        // A struct payload binds as a read-only view, like a string payload:
        // the origin enum keeps ownership and releases at scope end.
        Type::Struct(k) => out.push_str(&format!("    const ae_t{k} *v{bid} = &{member};\n")),
        Type::Enum(_, k) => out.push_str(&format!("    ae_e{k} v{bid} = {member};\n")),
        _ => out.push_str(&format!("    int64_t v{bid} = {member};\n")),
    }
}
