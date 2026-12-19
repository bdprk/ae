use crate::frontend::*;
use super::expr_ops::emit_deref_ptr_expr;
use super::{drop_owned_temp, emit_expr, vector_type, CodegenCtx, Emitted};

pub(super) fn try_emit(expr: &Expr, out: &mut String, next: &mut usize, moving: bool, ctx: &CodegenCtx<'_>) -> Option<Emitted> {
    let emitted = match expr {
        // spec/concurrency.md §8: copy-semantics atomics. The handle's C
        // struct copies by value, so every copy reaches the same cell; no
        // arm here moves or releases anything.
        Expr::AtomicNew(value) => {
            let v = emit_expr(value, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    ae_atomic t{t} = ae_cell_new({});\n", v.text));
            Emitted { text: format!("t{t}"), ty: Type::Atomic, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::AtomicLoad(handle) => {
            let a = emit_expr(handle, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    int64_t t{t} = ae_cell_load({});\n", a.text));
            Emitted { text: format!("t{t}"), ty: Type::Int(IntTy::I64), owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::AtomicAdd(handle, value) => {
            let a = emit_expr(handle, out, next, false, ctx);
            let v = emit_expr(value, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    int64_t t{t} = ae_cell_add({}, {});\n", a.text, v.text));
            Emitted { text: format!("t{t}"), ty: Type::Int(IntTy::I64), owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::AtomicCas(handle, expect, new) => {
            let a = emit_expr(handle, out, next, false, ctx);
            let e = emit_expr(expect, out, next, false, ctx);
            let n = emit_expr(new, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    bool t{t} = ae_cell_cas({}, {}, {});\n", a.text, e.text, n.text));
            Emitted { text: format!("t{t}"), ty: Type::Bool, owned: false, moves: Vec::new(), materialized: true }
        }
        // ADR-0216, spec/concurrency.md §9: copy-semantics shared box handles.
        // The box carries a refcount header ahead of the element; shared_new
        // allocates header+element and returns one reference, shared_get
        // reads the element out of the box.
        Expr::SharedNew(value, sid) => {
            let v = emit_expr(value, out, next, false, ctx);
            let elem = ctx.shared_types_get(*sid);
            let elem_c = c_type_field(elem, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    ae_shared t{t} = ae_shared_alloc(sizeof({elem_c}));\n"));
            out.push_str(&format!("    *({elem_c} *)t{t}.box->value = {};\n", v.text));
            Emitted { text: format!("t{t}"), ty: Type::Shared(*sid), owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::SharedGet(handle, sid) => {
            let h = emit_expr(handle, out, next, false, ctx);
            let elem = ctx.shared_types_get(*sid);
            let elem_c = c_type_field(elem, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    {elem_c} t{t} = *({elem_c} *)({}.box->value);\n", h.text));
            Emitted { text: format!("t{t}"), ty: elem, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::MutexNew => {
            let t = *next; *next += 1;
            out.push_str(&format!("    ae_mutex t{t} = ae_mutex_new();\n"));
            Emitted { text: format!("t{t}"), ty: Type::Mutex, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::MutexLock(handle) => {
            let m = emit_expr(handle, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    ae_guard t{t} = ae_mutex_lock({});\n", m.text));
            Emitted { text: format!("t{t}"), ty: Type::Guard, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::ChanNew(cap) => {
            let c = emit_expr(cap, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    ae_chan t{t} = ae_chan_new({});\n", c.text));
            Emitted { text: format!("t{t}"), ty: Type::Chan, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::ChanSend(ch, val) => {
            let c = emit_expr(ch, out, next, false, ctx);
            let v = emit_expr(val, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    bool t{t} = ae_chan_send({}, {});\n", c.text, v.text));
            Emitted { text: format!("t{t}"), ty: Type::Bool, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::ChanTrySend(ch, val) => {
            let c = emit_expr(ch, out, next, false, ctx);
            let v = emit_expr(val, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    bool t{t} = ae_chan_try_send({}, {});\n", c.text, v.text));
            Emitted { text: format!("t{t}"), ty: Type::Bool, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::ChanRecv(ch) => {
            let c = emit_expr(ch, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    int64_t t{t} = ae_chan_recv({});\n", c.text));
            Emitted { text: format!("t{t}"), ty: Type::Int(IntTy::I64), owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::ChanSelect(c1, c2) => {
            let a = emit_expr(c1, out, next, false, ctx);
            let b = emit_expr(c2, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    int64_t t{t} = ae_chan_select({}, {});\n", a.text, b.text));
            Emitted { text: format!("t{t}"), ty: Type::Int(IntTy::I64), owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::ExecNew => {
            let t = *next; *next += 1;
            out.push_str(&format!("    ae_exec t{t} = ae_exec_new();\n"));
            Emitted { text: format!("t{t}"), ty: Type::Exec, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::ExecRun(ex) => {
            let e = emit_expr(ex, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    int64_t t{t} = ae_exec_run({});\n", e.text));
            Emitted { text: format!("t{t}"), ty: Type::Int(IntTy::I64), owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::ScopeNew => {
            let t = *next; *next += 1;
            out.push_str(&format!("    ae_task_scope t{t} = ae_scope_new();\n"));
            Emitted { text: format!("t{t}"), ty: Type::TaskScope, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::PoolNew(n) => {
            let n = emit_expr(n, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    ae_pool t{t} = ae_pool_new({});\n", n.text));
            Emitted { text: format!("t{t}"), ty: Type::Pool, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::PoolJoin(p) => {
            let p = emit_expr(p, out, next, false, ctx);
            let t = *next; *next += 1;
            out.push_str(&format!("    int64_t t{t} = ae_pool_join({});\n", p.text));
            Emitted { text: format!("t{t}"), ty: Type::Int(IntTy::I64), owned: false, moves: Vec::new(), materialized: true }
        }
        // M2.12 slice 2: the address of addressable storage. The operand is a
        // variable or a field of one, so the C is an address-of; the pointer
        // itself is a plain value that neither moves nor releases.
        Expr::BorrowAs(operand, ..) => {
            let t = emit_expr(operand, out, next, false, ctx);
            Emitted::value(format!("&({})", t.text), crate::frontend::mir::expr_type(expr, ctx))
        }
        Expr::PtrCast(operand, mutable, pointee_id, ..) => {
            // ADR-0209 step A: a pointer reinterpretation — the same address
            // through a new pointee's eyes. Nothing happens at runtime; the
            // C cast is the whole story.
            let inner = emit_expr(operand, out, next, false, ctx);
            let pointee = ctx.ptr_pointee(*pointee_id);
            let ptr_c = if *mutable {
                format!("{} *", c_type_field(pointee, ctx))
            } else {
                format!("const {} *", c_type_field(pointee, ctx))
            };
            let target_ty = if *mutable { Type::PtrMut(*pointee_id) } else { Type::Ptr(*pointee_id) };
            let cast_arg = if inner.ty == Type::Int(IntTy::Usize) {
                format!("(uintptr_t)({})", inner.text)
            } else {
                format!("({})", inner.text)
            };
            Emitted::value(format!("({ptr_c}){cast_arg}"), target_ty)
        }
        Expr::PtrNull(pointee_id, ..) => {
            // `ptr::null[T]()`: the pointee only shapes the C cast; the value
            // is a plain null pointer constant.
            let pointee = ctx.ptr_pointee(*pointee_id);
            let ptr_c = format!("{} *", c_type_field(pointee, ctx));
            Emitted::value(format!("({ptr_c})0"), Type::PtrMut(*pointee_id))
        }
        Expr::PtrIsNull(pointer) => {
            let inner = emit_expr(pointer, out, next, false, ctx);
            Emitted::value(format!("(({}) == NULL)", inner.text), Type::Bool)
        }
        Expr::PtrWrite(pointer, value, ..) => {
            let pointer = emit_expr(pointer, out, next, false, ctx);
            let address = *next; *next += 1;
            out.push_str(&format!("    {}t{address} = {};\n", pointer.ty.c_temp(ctx), pointer.text));
            let value = emit_expr(value, out, next, true, ctx);
            out.push_str(&format!("    AE_PTR_WRITE(t{address}, {});\n", value.text));
            null_moves(out, &value.moves, ctx);
            Emitted::value("(int64_t)0".to_owned(), Type::Int(IntTy::I64))
        }
        Expr::PtrDropInPlace(pointer, pointee, ..) => {
            let p = emit_expr(pointer, out, next, false, ctx);
            let call = match pointee {
                Type::String => format!("(ae_str_release({}), (int64_t)0)", p.text),
                Type::Vector(id) => format!("({}_release({}), (int64_t)0)", c_output::vector_family(ctx, *id), p.text),
                Type::MapOf(id) => format!("({}_release({}), (int64_t)0)", c_output::map_family(ctx, *id), p.text),
                // A Copy struct/enum owns nothing: the emitter prunes its
                // release routine (there is nothing to release), so a drop
                // through a pointer must be the same no-op instead of a call
                // to a function that was never written.
                Type::Struct(sid) if !ctx.structs.get(*sid).is_some_and(|defn| defn.is_copy) => {
                    format!("(ae_t{sid}_release((ae_t{sid} *)({})), (int64_t)0)", p.text)
                }
                Type::Enum(_, eid) if !ctx.enums.get(*eid).is_some_and(|defn| defn.is_copy) => {
                    format!("(ae_e{eid}_release((ae_e{eid} *)({})), (int64_t)0)", p.text)
                }
                _ => format!("((void)({}), (int64_t)0)", p.text),
            };
            let result = *next; *next += 1;
            out.push_str(&format!("    int64_t t{result} = {call};\n"));
            Emitted::value(format!("t{result}"), Type::Int(IntTy::I64))
        }
        Expr::PtrOffset(pointer, count, bytewise, ..) => {
            // ADR-0209 step A: pointer arithmetic. The element form rides C's
            // own scaling (base is a T*, so base + n advances n elements);
            // the byte form goes through char* and back. Both keep the
            // base's pointer type.
            let base = emit_expr(pointer, out, next, false, ctx);
            let cnt = emit_expr(count, out, next, false, ctx);
            let base_ty = crate::frontend::mir::expr_type(pointer, ctx);
            let ptr_c = match base_ty {
                Type::Ptr(id) | Type::PtrMut(id) => format!("{} *", c_type_field(ctx.ptr_pointee(id), ctx)),
                _ => "int64_t *".to_owned(),
            };
            let text = if *bytewise {
                format!("({ptr_c})(((char *)({})) + (int64_t)({}))", base.text, cnt.text)
            } else {
                format!("({ptr_c})(({}) + (int64_t)({}))", base.text, cnt.text)
            };
            Emitted::value(text, base_ty)
        }
        Expr::DerefPtr(..) => emit_deref_ptr_expr(expr, out, next, moving, ctx),
        Expr::Bytes(e, line, col) => {
            let t = emit_expr(e, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    ae_gvec t{id} = ae_bytes(AE_VIEW({}), {line}, {col});
", t.text));
            if t.owned { drop_owned_temp(out, &t, ctx); }
            Emitted { text: format!("t{id}"), ty: vector_type(ctx, Type::Int(IntTy::I64)), owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::Slice(e, start, end, line, col) => {
            let t = emit_expr(e, out, next, false, ctx);
            let st = emit_expr(start, out, next, false, ctx);
            let en = emit_expr(end, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    ae_string t{id} = ae_str_slice(AE_VIEW({}), {}, {}, {line}, {col});
", t.text, st.text, en.text));
            if t.owned { drop_owned_temp(out, &t, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::Contains(haystack, needle, line, col) => {
            let h = emit_expr(haystack, out, next, false, ctx);
            let n = emit_expr(needle, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    bool t{id} = ae_contains(AE_VIEW({}), AE_VIEW({}), {line}, {col});
", h.text, n.text));
            if h.owned { drop_owned_temp(out, &h, ctx); }
            if n.owned { drop_owned_temp(out, &n, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::Bool, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::Find(haystack, needle, ty, line, col) => {
            let h = emit_expr(haystack, out, next, false, ctx);
            let n = emit_expr(needle, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    {}t{id} = ae_find(AE_VIEW({}), AE_VIEW({}), {line}, {col});\n", ty.c_temp(ctx), h.text, n.text));
            if n.owned { drop_owned_temp(out, &n, ctx); }
            if h.owned { drop_owned_temp(out, &h, ctx); }
            Emitted { text: format!("t{id}"), ty: *ty, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::StartsWith(s, prefix) => {
            let h = emit_expr(s, out, next, false, ctx);
            let p = emit_expr(prefix, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    bool t{id} = ae_starts_with(AE_VIEW({}), AE_VIEW({}));\n", h.text, p.text));
            if h.owned { drop_owned_temp(out, &h, ctx); }
            if p.owned { drop_owned_temp(out, &p, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::Bool, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::EndsWith(s, suffix) => {
            let h = emit_expr(s, out, next, false, ctx);
            let p = emit_expr(suffix, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    bool t{id} = ae_ends_with(AE_VIEW({}), AE_VIEW({}));\n", h.text, p.text));
            if h.owned { drop_owned_temp(out, &h, ctx); }
            if p.owned { drop_owned_temp(out, &p, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::Bool, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::Trim(s, line, col) => {
            let t = emit_expr(s, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    ae_string t{id} = ae_trim(AE_VIEW({}), {line}, {col});\n", t.text));
            if t.owned { drop_owned_temp(out, &t, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::Split(s, sep, line, col) => {
            let h = emit_expr(s, out, next, false, ctx);
            let n = emit_expr(sep, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    ae_strvec t{id} = ae_split(AE_VIEW({}), AE_VIEW({}), {line}, {col});\n", h.text, n.text));
            if h.owned { drop_owned_temp(out, &h, ctx); }
            if n.owned { drop_owned_temp(out, &n, ctx); }
            Emitted { text: format!("t{id}"), ty: vector_type(ctx, Type::String), owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::StrReplace(s, from, to, line, col) => {
            let h = emit_expr(s, out, next, false, ctx);
            let f = emit_expr(from, out, next, false, ctx);
            let t = emit_expr(to, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    ae_string t{id} = ae_replace(AE_VIEW({}), AE_VIEW({}), AE_VIEW({}), {line}, {col});\n", h.text, f.text, t.text));
            if h.owned { drop_owned_temp(out, &h, ctx); }
            if f.owned { drop_owned_temp(out, &f, ctx); }
            if t.owned { drop_owned_temp(out, &t, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::StrRepeat(s, n, line, col) => {
            let h = emit_expr(s, out, next, false, ctx);
            let c = emit_expr(n, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    ae_string t{id} = ae_repeat(AE_VIEW({}), {}, {line}, {col});\n", h.text, c.text));
            if h.owned { drop_owned_temp(out, &h, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::Args(line, col) => {
            let id = *next; *next += 1;
            out.push_str(&format!("    ae_strvec t{id} = ae_args({line}, {col});\n"));
            Emitted { text: format!("t{id}"), ty: vector_type(ctx, Type::String), owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::StrVecIndex(id, index, line, col, by_ref) => {
            let (check, access) = if *by_ref {
                (format!("if (!v{id}->data) ae_fail(\"use of moved vector\", {line}, {col});"), format!("ae_strvec_get_const(v{id}"))
            } else {
                (format!("if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});"), format!("ae_strvec_get(&v{id}"))
            };
            out.push_str(&format!("    {check}\n"));
            let i = emit_expr(index, out, next, false, ctx);
            // Elements are borrow-only: the pointer view never owns. The
            // bound value types as `StrView` (not `String`): an owned
            // spelling would copy the header's owned flag and give the
            // allocation a second releasing owner. The view construction
            // strips the owned flag in C.
            Emitted { text: format!("AE_VIEW((*{access}, {}, {line}, {col})))", i.text), ty: Type::StrView, owned: false, moves: i.moves, materialized: true }
        }
        Expr::SliceView(vid, field, start, end, line, col) => {
            // The base is a borrowed string (a variable, or a string field of a
            // struct variable); it cannot move, be reassigned, or have that
            // field written while the view exists (borrow tracker).
            let access = match field { Some(name) => format!("v{vid}.{name}"), None => format!("v{vid}") };
            let st = emit_expr(start, out, next, false, ctx);
            let en = emit_expr(end, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    if (!{access}.ptr) ae_fail(\"use of moved string\", {line}, {col});\n"));
            out.push_str(&format!("    ae_strview t{id} = ae_slice_view(AE_VIEW({access}), {}, {}, {line}, {col});\n", st.text, en.text));
            Emitted { text: format!("t{id}"), ty: Type::StrView, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::Tokens(vid, field, sep, line, col) => {
            // The cursor only remembers a view of the base and the separator;
            // it allocates nothing, so it needs no release (ADR-53).
            let access = match field { Some(name) => format!("v{vid}.{name}"), None => format!("v{vid}") };
            let sp = emit_expr(sep, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    if (!{access}.ptr) ae_fail(\"use of moved string\", {line}, {col});\n"));
            out.push_str(&format!("    ae_tokens t{id} = ae_tokens_new(AE_VIEW({access}), AE_VIEW({}), {line}, {col});\n", sp.text));
            // The cursor copies the separator bytes, so the temporary can be
            // released here without leaving a dangling pointer (ADR-53).
            if sp.owned { drop_owned_temp(out, &sp, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::Tokens, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::Join(vid, sep, by_ref, line, col) => {
            // An owned vector takes the address; a `&vec[string]` parameter
            // already is the header pointer.
            let (guard, recv) = if *by_ref {
                (format!("v{vid}->"), format!("v{vid}"))
            } else {
                (format!("v{vid}."), format!("&v{vid}"))
            };
            out.push_str(&format!("    if (!{guard}data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
            let n = emit_expr(sep, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    ae_string t{id} = ae_join({recv}, AE_VIEW({}), {line}, {col});\n", n.text));
            if n.owned { drop_owned_temp(out, &n, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::Lines(s, line, col) => {
            let t = emit_expr(s, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    ae_strvec t{id} = ae_lines(AE_VIEW({}), {line}, {col});
", t.text));
            if t.owned { drop_owned_temp(out, &t, ctx); }
            Emitted { text: format!("t{id}"), ty: vector_type(ctx, Type::String), owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::CountLinesWith(s, pat, line, col) => {
            let t = emit_expr(s, out, next, false, ctx);
            let pt = emit_expr(pat, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    int64_t t{id} = ae_count_lines_with(AE_VIEW({}), AE_VIEW({}), {line}, {col});\n", t.text, pt.text));
            if t.owned { drop_owned_temp(out, &t, ctx); }
            if pt.owned { drop_owned_temp(out, &pt, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::Int(IntTy::I64), owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::Utf8Prefix(e, count, line, col) => {
            let t = emit_expr(e, out, next, false, ctx);
            let n = emit_expr(count, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    ae_string t{id} = ae_utf8_prefix(AE_VIEW({}), {}, {line}, {col});\n", t.text, n.text));
            if t.owned { drop_owned_temp(out, &t, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::ToString(value, line, col) => {
            let t = emit_expr(value, out, next, false, ctx);
            let id = *next; *next += 1;
            if matches!(t.ty, Type::Int(IntTy::U64 | IntTy::Usize)) {
                out.push_str(&format!("    ae_string t{id} = ae_to_string_u64((uint64_t)({}), {line}, {col});\n", t.text));
            } else if t.ty == Type::Char {
                out.push_str(&format!("    ae_string t{id} = ae_to_string_char({}, {line}, {col});\n", t.text));
            } else {
                out.push_str(&format!("    ae_string t{id} = ae_to_string({}, {line}, {col});\n", t.text));
            }
            if t.owned { drop_owned_temp(out, &t, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::BoolToString(value, line, col) => {
            let t = emit_expr(value, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    ae_string t{id} = ae_to_string_bool((int64_t)({}), {line}, {col});\n", t.text));
            if t.owned { drop_owned_temp(out, &t, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::StrEq(a, b, negated) => {
            let l = emit_expr(a, out, next, false, ctx);
            let r = emit_expr(b, out, next, false, ctx);
            let id = *next; *next += 1;
            let cmp = format!("ae_str_eq(AE_VIEW({}), AE_VIEW({}))", l.text, r.text);
            let text = if *negated { format!("!{cmp}") } else { cmp };
            out.push_str(&format!("    bool t{id} = {text};
"));
            if l.owned { drop_owned_temp(out, &l, ctx); }
            if r.owned { drop_owned_temp(out, &r, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::Bool, owned: false, moves: Vec::new(), materialized: true }
        }
        _ => return None,
    };
    Some(emitted)
}
