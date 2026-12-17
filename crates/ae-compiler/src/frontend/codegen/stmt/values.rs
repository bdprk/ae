use super::*;

pub(super) fn emit_value_statement(
    stmt: &Statement,
    out: &mut String,
    next: &mut usize,
    ctx: &CodegenCtx<'_>,
) -> bool {
    match stmt {
        // `swap(v, i, j)`: exchange two element slots. The string family
        // swaps headers (each buffer stays with its owner); the generic
        // family swaps element bytes for any element kind.
        Statement::VecSwap(id, elem_ty, first, second, line, col) => {
            out.push_str(&format!(
                "    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            let a = emit_expr(first, out, next, false, ctx);
            let b = emit_expr(second, out, next, false, ctx);
            let callee = if *elem_ty == Type::String {
                "ae_strvec_swap"
            } else {
                "ae_gvec_swap"
            };
            out.push_str(&format!(
                "    {callee}(&v{id}, {}, {}, {line}, {col});\n",
                a.text, b.text
            ));
        }
        // `insert(v, i, x)`: the value moves in at the open slot (index
        // 0..=len); a string view is copied like push's.
        Statement::VecInsert(id, index, value, elem_ty, line, col) => {
            out.push_str(&format!(
                "    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            let i = emit_expr(index, out, next, false, ctx);
            if *elem_ty == Type::String {
                let borrowed = string_expr_is_view(value);
                let value = emit_expr(value, out, next, !borrowed, ctx);
                let text = if borrowed {
                    format!("ae_str_copy_view(AE_VIEW({}), {line}, {col})", value.text)
                } else {
                    value.text.clone()
                };
                out.push_str(&format!(
                    "    ae_strvec_insert(&v{id}, {}, {text}, {line}, {col});\n",
                    i.text
                ));
                null_moves(out, &value.moves, ctx);
            } else {
                let moving = is_owned_type(*elem_ty, ctx.structs, ctx.enums);
                let value = emit_expr(value, out, next, moving, ctx);
                let tmp = *next;
                *next += 1;
                let c_elem = c_output::c_type_field(*elem_ty, ctx);
                out.push_str(&format!("    {c_elem} t{tmp} = {};\n", value.text));
                out.push_str(&format!(
                    "    ae_gvec_insert(&v{id}, {}, &t{tmp}, {line}, {col});\n",
                    i.text
                ));
                null_moves(out, &value.moves, ctx);
            }
        }
        // `remove_at(v, i)`: the element's release runs once, then the
        // tail shifts down. The removed value is not handed out.
        Statement::VecRemoveAt(id, index, elem_ty, line, col) => {
            out.push_str(&format!(
                "    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            let i = emit_expr(index, out, next, false, ctx);
            let callee = if *elem_ty == Type::String {
                "ae_strvec_remove_at"
            } else {
                "ae_gvec_remove_at"
            };
            out.push_str(&format!(
                "    {callee}(&v{id}, {}, {line}, {col});\n",
                i.text
            ));
        }
        Statement::GVecPush(id, value, elem_ty, line, col) => {
            out.push_str(&format!(
                "    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            // An owned element moves into the vector: the source slot is
            // forfeited after the bytes are copied (ADR-0235 slice 4).
            let moving = is_owned_type(*elem_ty, ctx.structs, ctx.enums);
            let value = emit_expr(value, out, next, moving, ctx);
            let tmp = *next;
            *next += 1;
            let c_elem = c_output::c_type_field(*elem_ty, ctx);
            out.push_str(&format!("    {c_elem} t{tmp} = {};\n", value.text));
            out.push_str(&format!(
                "    ae_gvec_push(&v{id}, &t{tmp}, {line}, {col});\n"
            ));
            null_moves(out, &value.moves, ctx);
        }
        Statement::GVecPop(id, _, line, col) => {
            out.push_str(&format!(
                "    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            out.push_str(&format!("    ae_gvec_pop(&v{id}, {line}, {col});\n"));
        }
        Statement::SliceStore(id, index, value, elem_ty, line, col) => {
            // The index is checked before the right side, like the vector
            // store; `ae_slice_mut_at` hands back the element's address
            // through the exclusive borrow (ADR-0236 rung 4).
            let i = emit_expr(index, out, next, false, ctx);
            let idx_tmp = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{idx_tmp} = ae_vec_index({}, v{id}.len, {line}, {col});\n",
                i.text
            ));
            let value = emit_expr(value, out, next, false, ctx);
            let val_tmp = *next;
            *next += 1;
            let c_elem = c_output::c_type_field(*elem_ty, ctx);
            out.push_str(&format!("    {c_elem} t{val_tmp} = {};\n", value.text));
            out.push_str(&format!("    *(({c_elem} *)ae_slice_mut_at(v{id}, t{idx_tmp}, {line}, {col})) = t{val_tmp};\n"));
            null_moves(out, &value.moves, ctx);
        }
        Statement::GVecStore(id, index, value, elem_ty, line, col) => {
            out.push_str(&format!(
                "    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            // The index is computed and checked before the right side (the
            // store's own check in ae_gvec_set is a backstop only).
            let i = emit_expr(index, out, next, false, ctx);
            let idx_tmp = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{idx_tmp} = ae_vec_index({}, v{id}.len, {line}, {col});\n",
                i.text
            ));
            let moving = is_owned_type(*elem_ty, ctx.structs, ctx.enums);
            let value = emit_expr(value, out, next, moving, ctx);
            let val_tmp = *next;
            *next += 1;
            let c_elem = c_output::c_type_field(*elem_ty, ctx);
            out.push_str(&format!("    {c_elem} t{val_tmp} = {};\n", value.text));
            out.push_str(&format!(
                "    ae_gvec_set(&v{id}, t{idx_tmp}, &t{val_tmp}, {line}, {col});\n"
            ));
            null_moves(out, &value.moves, ctx);
        }
        // P2.4: vector operations on a struct's vector field (`r.cells`).
        // The receiver is the field lvalue; a `&mut` root reads through
        // its pointer. Each arm mirrors its slot form exactly.
        Statement::VecPushField(id, field, base_ty, value, elem_ty, str_view, line, col) => {
            let member = field_member(*id, field, *base_ty);
            out.push_str(&format!(
                "    if (!({member}).data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            match elem_ty {
                Type::String => {
                    let borrowed = *str_view || string_expr_is_view(value);
                    let value = emit_expr(value, out, next, !borrowed, ctx);
                    let text = if borrowed {
                        format!("ae_str_copy_view(AE_VIEW({}), {line}, {col})", value.text)
                    } else {
                        value.text.clone()
                    };
                    out.push_str(&format!(
                        "    ae_strvec_push(&({member}), {text}, {line}, {col});\n"
                    ));
                    null_moves(out, &value.moves, ctx);
                }
                _ => {
                    let moving = is_owned_type(*elem_ty, ctx.structs, ctx.enums);
                    let value = emit_expr(value, out, next, moving, ctx);
                    let tmp = *next;
                    *next += 1;
                    let c_elem = c_output::c_type_field(*elem_ty, ctx);
                    out.push_str(&format!("    {c_elem} t{tmp} = {};\n", value.text));
                    out.push_str(&format!(
                        "    ae_gvec_push(&({member}), &t{tmp}, {line}, {col});\n"
                    ));
                    null_moves(out, &value.moves, ctx);
                }
            }
        }
        Statement::VecPopField(id, field, base_ty, elem_ty, line, col) => {
            let member = field_member(*id, field, *base_ty);
            out.push_str(&format!(
                "    if (!({member}).data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            let pop = if *elem_ty == Type::String {
                "ae_strvec_pop"
            } else {
                "ae_gvec_pop"
            };
            out.push_str(&format!("    {pop}(&({member}), {line}, {col});\n"));
        }
        Statement::VecStoreField(
            id,
            field,
            base_ty,
            index,
            value,
            elem_ty,
            str_view,
            line,
            col,
        ) => {
            let member = field_member(*id, field, *base_ty);
            out.push_str(&format!(
                "    if (!({member}).data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            let i = emit_expr(index, out, next, false, ctx);
            let checked = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{checked} = ae_vec_index({}, ({member}).len, {line}, {col});\n",
                i.text
            ));
            match elem_ty {
                Type::String => {
                    let borrowed = *str_view || string_expr_is_view(value);
                    let value = emit_expr(value, out, next, !borrowed, ctx);
                    let text = if borrowed {
                        format!("ae_str_copy_view(AE_VIEW({}), {line}, {col})", value.text)
                    } else {
                        value.text.clone()
                    };
                    let replacement = *next;
                    *next += 1;
                    out.push_str(&format!(
                        "    {}t{replacement} = {text};\n",
                        Type::String.c_temp(ctx)
                    ));
                    out.push_str(&format!(
                        "    ae_strvec_clear_slot(&({member}), t{checked}, {line}, {col});\n"
                    ));
                    out.push_str(&format!(
                        "    ({member}).data[t{checked}] = t{replacement};\n"
                    ));
                    null_moves(out, &value.moves, ctx);
                }
                _ => {
                    let moving = is_owned_type(*elem_ty, ctx.structs, ctx.enums);
                    let value = emit_expr(value, out, next, moving, ctx);
                    let val_tmp = *next;
                    *next += 1;
                    let c_elem = c_output::c_type_field(*elem_ty, ctx);
                    out.push_str(&format!("    {c_elem} t{val_tmp} = {};\n", value.text));
                    out.push_str(&format!("    ae_gvec_set(&({member}), t{checked}, &t{val_tmp}, {line}, {col});\n"));
                    null_moves(out, &value.moves, ctx);
                }
            }
        }
        Statement::VecSortField(id, field, base_ty, elem_ty, reverse, line, col) => {
            let member = field_member(*id, field, *base_ty);
            out.push_str(&format!(
                "    if (!({member}).data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            let callee = match elem_ty {
                Type::String => {
                    if *reverse {
                        "ae_strvec_reverse"
                    } else {
                        "ae_strvec_sort"
                    }
                }
                Type::Float(_) => {
                    if *reverse {
                        "ae_gvec_reverse_i64"
                    } else {
                        "ae_gvec_sort_f64"
                    }
                }
                _ => {
                    if *reverse {
                        "ae_gvec_reverse_i64"
                    } else {
                        "ae_gvec_sort_i64"
                    }
                }
            };
            out.push_str(&format!("    {callee}(&({member}));\n"));
        }
        Statement::StrVecPush(id, value, line, col, borrowed) => {
            out.push_str(&format!(
                "    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            // A borrowed element (view binding, string field, string
            // vector element) is copied into the vector; only an owned
            // string is moved, because moving a view would empty the slot
            // it was read from.
            let borrowed = *borrowed || string_expr_is_view(value);
            let value = emit_expr(value, out, next, !borrowed, ctx);
            let text = if borrowed {
                format!("ae_str_copy_view(AE_VIEW({}), {line}, {col})", value.text)
            } else {
                value.text.clone()
            };
            out.push_str(&format!(
                "    ae_strvec_push(&v{id}, {text}, {line}, {col});\n"
            ));
            null_moves(out, &value.moves, ctx);
        }
        Statement::StrVecPop(id, line, col) => {
            out.push_str(&format!(
                "    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            out.push_str(&format!("    ae_strvec_pop(&v{id}, {line}, {col});\n"));
        }
        Statement::StrVecStore(id, index, value, line, col, borrowed) => {
            out.push_str(&format!(
                "    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"
            ));
            let i = emit_expr(index, out, next, false, ctx);
            let checked = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{checked} = ae_strvec_index({}, v{id}.len, {line}, {col});\n",
                i.text
            ));
            let borrowed = *borrowed || string_expr_is_view(value);
            let value = emit_expr(value, out, next, !borrowed, ctx);
            let text = if borrowed {
                format!("ae_str_copy_view(AE_VIEW({}), {line}, {col})", value.text)
            } else {
                value.text.clone()
            };
            // The source may borrow the destination element, so copy or
            // evaluate it before releasing that element.
            let replacement = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{replacement} = {text};\n",
                Type::String.c_temp(ctx)
            ));
            out.push_str(&format!(
                "    ae_strvec_clear_slot(&v{id}, t{checked}, {line}, {col});\n"
            ));
            out.push_str(&format!("    v{id}.data[t{checked}] = t{replacement};\n"));
            null_moves(out, &value.moves, ctx);
        }
        Statement::FieldStore(id, path, fty, value, base_ty, field_move) => {
            if *fty == Type::Unit {
                // A unit field has no storage: run the right side for side
                // effects, then write nothing (`t = ;` would be invalid C).
                let value = emit_expr(value, out, next, true, ctx);
                null_moves(out, &value.moves, ctx);
            } else {
                // Overwriting an owned field releases the old value first.
                // A mutable borrow writes through a pointer, so
                // every access reads `v{id}->field` instead of `v{id}.field`
                // (ADR-0185); the release targets what the caller owns.
                let member = field_member(*id, path, *base_ty);
                let release_old = match fty {
                    Type::String => format!("    ae_str_release(&{member});\n"),
                    Type::Vector(elem_id) => format!(
                        "    {}_release(&{member});\n",
                        c_output::vector_family(ctx, *elem_id)
                    ),
                    Type::MapOf(map_id) => format!(
                        "    {}_release(&{member});\n",
                        c_output::map_family(ctx, *map_id)
                    ),
                    Type::Struct(k) if !ctx.structs[*k].is_copy => {
                        format!("    ae_t{k}_release(&{member});\n")
                    }
                    Type::Enum(_, k) if !ctx.enums[*k].is_copy => {
                        format!("    ae_e{k}_release(&{member});\n")
                    }
                    _ => String::new(),
                };
                // The value emits in a moving context: an owned variable
                // on the right side is consumed and zeroed here, so the
                // field owns the bytes and the source does not (no
                // aliasing, no double release at the scope ends).
                let value = emit_expr(value, out, next, true, ctx);
                // Snapshot the result before releasing the old field: even a
                // non-materialized expression can read that same field.
                let temp = *next;
                *next += 1;
                out.push_str(&format!(
                    "    {}t{temp} = {};\n",
                    fty.c_temp(ctx),
                    value.text
                ));
                out.push_str(&release_old);
                out.push_str(&format!("    {member} = t{temp};\n"));
                null_moves(out, &value.moves, ctx);
                if let Some(field_move) = field_move {
                    forfeit_member(
                        out,
                        &field_move_member(field_move),
                        field_move.field_ty(),
                        ctx,
                    );
                }
            }
        }
        Statement::Assign(id, e, release_old) => {
            let t = emit_expr(e, out, next, true, ctx);
            if *release_old {
                release_var(out, *id, t.ty, ctx);
            }
            if t.ty != Type::Unit {
                out.push_str(&format!("    v{id} = {};\n", t.text));
            }
            null_moves(out, &t.moves, ctx);
        }
        Statement::AssignFromField {
            dest: id,
            value: e,
            field_move,
        } => {
            // ADR-0250 assignment rung: snapshot the moved leaf before the
            // old destination is released, install it, then forfeit only the
            // source leaf so the source's scope release frees the remaining
            // fields exactly once.
            let t = emit_expr(e, out, next, true, ctx);
            let temp = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{temp} = {};\n",
                t.ty.c_temp(ctx),
                t.text
            ));
            release_var(out, *id, t.ty, ctx);
            if t.ty != Type::Unit {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
            null_moves(out, &t.moves, ctx);
            forfeit_member(
                out,
                &field_move_member(field_move),
                field_move.field_ty(),
                ctx,
            );
        }
        _ => return false,
    }
    true
}
