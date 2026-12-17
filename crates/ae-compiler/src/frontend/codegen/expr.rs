use crate::frontend::*;
use super::expr_ops::{emit_binary_expr, emit_int_method_expr, emit_scalar_cast_expr, emit_spawn_expr, emit_string_concat_expr, emit_variable_expr};
use super::{c_float_literal, expr_builtins, expr_containers, expr_io, null_moves, CodegenCtx, Emitted};

fn forwarded_borrow_argument(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Variable(id, Type::StructRef(_) | Type::StructMut(_) | Type::VectorRef(_), ..) => Some(format!("v{id}")),
        _ => None,
    }
}

fn emit_call_and_cleanup(callee: &str, args: &[Argument], ret: Type, out: &mut String, next: &mut usize, ctx: &CodegenCtx<'_>) -> Emitted {
    let mut moves = Vec::new();
    // A read-only argument only borrows its value, so a temporary
    // (literal or `+` result) stays owned by this expression and is
    // released after the call. Without this, `f("a" + b)` leaks.
    let mut view_temps: Vec<String> = Vec::new();
    // A mutex value argument is copy-semantics: the call receives a copy
    // of the handle, so the copy must take a reference before the call
    // and drop it after — otherwise the callee's scope-exit release (or
    // an over-release) would free a handle the caller still names. Shared
    // boxes keep the documented process-lifetime baseline (registry
    // cleanup at exit); only mutexes are refcounted.
    let mut handle_temps: Vec<String> = Vec::new();
    let arguments = args.iter().filter_map(|arg| match arg {
        Argument::Value(e) => {
            if let Some(text) = forwarded_borrow_argument(e) {
                return Some(text);
            }
            let t = emit_expr(e, out, next, true, ctx);
            moves.extend(t.moves);
            if matches!(t.ty, Type::Mutex) {
                let temp = format!("t{}", *next); *next += 1;
                out.push_str(&format!("    ae_mutex {temp} = ae_mutex_copy({});\n", t.text));
                handle_temps.push(temp.clone());
                Some(temp)
            } else {
                (t.ty != Type::Unit).then_some(t.text)
            }
        }
        Argument::Borrow(id, is_vec) => Some(if *is_vec { format!("&v{id}") } else { format!("v{id}") }),
        Argument::View(e) => {
            let t = emit_expr(e, out, next, false, ctx);
            moves.extend(t.moves);
            if t.owned { view_temps.push(t.text.clone()); }
            Some(format!("AE_VIEW({})", t.text))
        }
        // The function pointer goes into the argument list directly:
        // a temporary of function type would need C's parenthesized
        // declarator form, which the temp template cannot print.
        Argument::FnPtr(id, _) => Some(ctx.exposure_name(*id).unwrap_or_else(|| format!("ae_fn_{id}"))),
    }).collect::<Vec<_>>().join(", ");
    if ret == Type::Unit {
        out.push_str(&format!("    {callee}({arguments});\n"));
        for text in &view_temps { out.push_str(&format!("    ae_str_release(&{text});\n")); }
        for text in &handle_temps { out.push_str(&format!("    ae_mutex_release({text});\n")); }
        null_moves(out, &moves, ctx);
        return Emitted { text: String::new(), ty: Type::Unit, owned: false, moves: Vec::new(), materialized: true };
    }
    let t = *next; *next += 1;
    out.push_str(&format!("    {}t{t} = {callee}({arguments});\n", ret.c_temp(ctx)));
    for text in &view_temps { out.push_str(&format!("    ae_str_release(&{text});\n")); }
    for text in &handle_temps { out.push_str(&format!("    ae_mutex_release({text});\n")); }
    null_moves(out, &moves, ctx);
    Emitted { text: format!("t{t}"), ty: ret, owned: is_owned_type(ret, ctx.structs, ctx.enums), moves: Vec::new(), materialized: true }
}

#[allow(clippy::too_many_arguments)]
fn emit_dyn_call(
    receiver: &Expr,
    tid: usize,
    mid: usize,
    args: &[Argument],
    ret: Type,
    line: usize,
    column: usize,
    out: &mut String,
    next: &mut usize,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let r = emit_expr(receiver, out, next, false, ctx);
    let obj = *next;
    *next += 1;
    out.push_str(&format!("    AeDynObj *o{obj} = {};\n", r.text));
    out.push_str(&format!("    if (!o{obj}) ae_fail(\"use of moved trait object\", {line}, {column});\n"));
    let mut moves = Vec::new();
    let mut view_temps: Vec<String> = Vec::new();
    let mut parts = vec![format!("o{obj}->data")];
    for arg in args {
        let text = match arg {
            Argument::Value(e) => {
                if let Some(text) = forwarded_borrow_argument(e) {
                    parts.push(text);
                    continue;
                }
                let t = emit_expr(e, out, next, true, ctx);
                moves.extend(t.moves);
                if t.ty == Type::Unit { None } else { Some(t.text) }
            }
            Argument::Borrow(id, is_vec) => Some(if *is_vec { format!("&v{id}") } else { format!("v{id}") }),
            Argument::View(e) => {
                let t = emit_expr(e, out, next, false, ctx);
                moves.extend(t.moves);
                if t.owned { view_temps.push(t.text.clone()); }
                Some(format!("AE_VIEW({})", t.text))
            }
            Argument::FnPtr(id, _) => Some(ctx.exposure_name(*id).unwrap_or_else(|| format!("ae_fn_{id}"))),
        };
        if let Some(text) = text { parts.push(text); }
    }
    let callee = format!("((const ae_vt_{tid} *)o{obj}->vt)->m{mid}");
    let call = format!("{callee}({})", parts.join(", "));
    if ret == Type::Unit {
        out.push_str(&format!("    {call};\n"));
        for text in &view_temps { out.push_str(&format!("    ae_str_release(&{text});\n")); }
        null_moves(out, &moves, ctx);
        return Emitted { text: String::new(), ty: Type::Unit, owned: false, moves: Vec::new(), materialized: true };
    }
    let id = *next;
    *next += 1;
    out.push_str(&format!("    {}t{id} = {call};\n", ret.c_temp(ctx)));
    for text in &view_temps { out.push_str(&format!("    ae_str_release(&{text});\n")); }
    null_moves(out, &moves, ctx);
    Emitted {
        text: format!("t{id}"),
        ty: ret,
        owned: is_owned_type(ret, ctx.structs, ctx.enums),
        moves: Vec::new(),
        materialized: true,
    }
}

pub(in crate::frontend) fn emit_expr(expr: &Expr, out: &mut String, next: &mut usize, moving: bool, ctx: &CodegenCtx<'_>) -> Emitted {
    let emitted = if let Some(emitted) = expr_io::try_emit(expr, out, next, moving, ctx) {
        emitted
    } else if let Some(emitted) = expr_containers::try_emit(expr, out, next, moving, ctx) {
        emitted
    } else if let Some(emitted) = expr_builtins::try_emit(expr, out, next, moving, ctx) {
        emitted
    } else {
        match expr {
        Expr::Number(n) => Emitted::value(format!("INT64_C({n})"), Type::Int(IntTy::I64)),
        Expr::FloatLit(x) => Emitted::value(c_float_literal(*x), Type::Float(FloatTy::F64)),
        Expr::CharLit(c) => Emitted::value(format!("UINT32_C({})", *c as u32), Type::Char),
        Expr::Unit => Emitted::value(String::new(), Type::Unit),
        Expr::IntMethod(..) => emit_int_method_expr(expr, out, next, moving, ctx),
        Expr::ScalarCast(..) => emit_scalar_cast_expr(expr, out, next, moving, ctx),
        Expr::ToF64(value, line, column) => {
            let t = emit_expr(value, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    double t{id} = ae_f64_from_i64({}, {line}, {column});\n", t.text));
            Emitted { text: format!("t{id}"), ty: Type::Float(FloatTy::F64), owned: false, moves: t.moves, materialized: true }
        }
        Expr::ToI64(value, ty, line, column) => {
            let t = emit_expr(value, out, next, false, ctx);
            let id = *next; *next += 1;
            out.push_str(&format!("    {}t{id} = ae_f64_to_i64({}, {line}, {column});\n", ty.c_temp(ctx), t.text));
            Emitted { text: format!("t{id}"), ty: *ty, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::MathCall(index, args, _line, _column) => {
            // Direct libm call: <math.h> is already in every generated C (the
            // float formatter needs it), no runtime function or pruning root
            // is involved. f64 arguments own nothing, so no move tracking.
            let c_symbol = MATH_FNS[*index as usize].1;
            let mut parts = Vec::new();
            for arg in args {
                let t = emit_expr(arg, out, next, false, ctx);
                parts.push(t.text);
            }
            let id = *next; *next += 1;
            out.push_str(&format!("    double t{id} = {c_symbol}({});\n", parts.join(", ")));
            Emitted { text: format!("t{id}"), ty: Type::Float(FloatTy::F64), owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::IntMathCall(kind, a, b, line, column) => {
            // Integer math builtins (min/max/abs) on i64, distinct from the
            // f64 MathCall surface: the i64 forms have no libm dependency.
            let a = emit_expr(a, out, next, false, ctx);
            let id = *next; *next += 1;
            let call = match kind {
                IntMathKind::Abs => format!("ae_int_abs({}, {line}, {column})", a.text),
                IntMathKind::Min => {
                    let b = emit_expr(b.as_ref().unwrap(), out, next, false, ctx);
                    format!("ae_int_min({}, {})", a.text, b.text)
                }
                IntMathKind::Max => {
                    let b = emit_expr(b.as_ref().unwrap(), out, next, false, ctx);
                    format!("ae_int_max({}, {})", a.text, b.text)
                }
            };
            out.push_str(&format!("    int64_t t{id} = {call};\n"));
            Emitted { text: format!("t{id}"), ty: Type::Int(IntTy::I64), owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::FloatToString(value, line, column) => {
            let t = emit_expr(value, out, next, false, ctx);
            let id = *next; *next += 1;
            if t.ty == Type::Float(FloatTy::F32) {
                out.push_str(&format!("    ae_string t{id} = ae_f64_to_string((double)({}), {line}, {column});\n", t.text));
            } else {
                out.push_str(&format!("    ae_string t{id} = ae_f64_to_string({}, {line}, {column});\n", t.text));
            }
            Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::BoolLit(b) => Emitted::value(if *b { "true" } else { "false" }.to_owned(), Type::Bool),
        Expr::StrLit(text, line, column) => Emitted {
            text: format!("ae_str_from(\"{text}\", {line}, {column})"),
            ty: Type::String, owned: true, moves: Vec::new(), materialized: false,
        },
        Expr::Variable(..) => emit_variable_expr(expr, out, next, moving, ctx),
        Expr::Call(id, args, ret) | Expr::FnCall(id, args, ret, _) => {
            let callee = if matches!(expr, Expr::FnCall(..)) {
                format!("v{id}")
            } else {
                ctx.extern_name(*id).unwrap_or_else(|| format!("ae_fn_{id}"))
            };
            return emit_call_and_cleanup(&callee, args, *ret, out, next, ctx);
        }
        Expr::FnRef(fn_id, sig_id) => {
            let callee = ctx.exposure_name(*fn_id).unwrap_or_else(|| format!("ae_fn_{fn_id}"));
            Emitted::value(callee, Type::Fn(*sig_id))
        }
        Expr::FnExprCall(callee_expr, args, ret, _) => {
            let c = emit_expr(callee_expr, out, next, false, ctx);
            let callee = if c.materialized {
                c.text
            } else {
                let cid = *next;
                *next += 1;
                out.push_str(&format!("    {}t{cid} = {};\n", c.ty.c_temp(ctx), c.text));
                format!("t{cid}")
            };
            return emit_call_and_cleanup(&callee, args, *ret, out, next, ctx);
        }
        Expr::Neg(a, line, column) => {
            let t = emit_expr(a, out, next, false, ctx);
            match t.ty {
                Type::Float(FloatTy::F64) | Type::Float(FloatTy::F32) => Emitted { text: format!("-({})", t.text), ty: t.ty, owned: false, moves: t.moves, materialized: false },
                Type::Int(IntTy::I64) => Emitted { text: format!("ae_neg({}, {line}, {column})", t.text), ty: Type::Int(IntTy::I64), owned: false, moves: t.moves, materialized: false },
                Type::Int(width) if width.signed() => {
                    Emitted { text: format!("ae_neg_{}({}, {line}, {column})", width.name(), t.text), ty: t.ty, owned: false, moves: t.moves, materialized: false }
                }
                other => unreachable!("unsupported neg type: {other:?}"),
            }
        }
        Expr::Not(a) => {
            let t = emit_expr(a, out, next, false, ctx);
            Emitted { text: format!("!{}", t.text), ty: Type::Bool, owned: false, moves: t.moves, materialized: false }
        }
        Expr::StructLit(sid, values) => {
            let mut parts = Vec::new();
            let mut moves = Vec::new();
            // A unit field's expression emits no text; the C member still
            // needs an initializer (an empty slot would be a syntax error).
            let fields = &ctx.structs[*sid].fields;
            for (index, v) in values.iter().enumerate() {
                let e = emit_expr(v, out, next, true, ctx);
                moves.extend(e.moves);
                if fields.get(index).is_some_and(|(_, ty)| *ty == Type::Unit) {
                    parts.push("0".to_owned());
                } else {
                    parts.push(e.text);
                }
            }
            let id = *next; *next += 1;
            let init = if parts.is_empty() { "0".to_owned() } else { parts.join(", ") };
            out.push_str(&format!(
                "    ae_t{sid} t{id} = {{ {init} }};\n    AE_T{sid}_ACTIVATE(t{id});\n",
            ));
            null_moves(out, &moves, ctx);
            Emitted { text: format!("t{id}"), ty: Type::Struct(*sid), owned: is_owned_type(Type::Struct(*sid), ctx.structs, ctx.enums), moves: Vec::new(), materialized: true }
        }
        Expr::EnumLit(_name, eid, vidx, values) => {
            let mut parts = Vec::new();
            let mut moves = Vec::new();
            // A unit payload has no value to emit; its C field still needs an
            // initializer, and `{  }` is rejected by `-pedantic-errors`.
            let fields = &ctx.enums[*eid].variants[*vidx].1;
            for (index, value) in values.iter().enumerate() {
                let e = emit_expr(value, out, next, true, ctx);
                moves.extend(e.moves);
                if fields.get(index).is_some_and(|ty| *ty == Type::Unit) {
                    parts.push("0".to_owned());
                } else {
                    parts.push(e.text);
                }
            }
            let id = *next; *next += 1;
            let payload = if parts.is_empty() { "{ 0 }".to_owned() } else { format!("{{ .v{vidx} = {{ {} }} }}", parts.join(", ")) };
            out.push_str(&format!("    ae_e{eid} t{id} = {{ AE_E{eid}_{vidx}, {payload} }};\n"));
            null_moves(out, &moves, ctx);
            Emitted { text: format!("t{id}"), ty: Type::Enum(_name, *eid), owned: is_owned_type(Type::Enum(_name, *eid), ctx.structs, ctx.enums), moves: Vec::new(), materialized: true }
        }
        // A closure literal bound to a name emits nothing: the declaration
        // statement skips its store (ADR-0188). Where a function value is
        // expected, the emitted text is the generated function itself, whose
        // address is the C function pointer (ADR-0189).
        Expr::ClosureLit(cid) => {
            let fn_id = ctx.closure_fn_id(*cid);
            Emitted { text: format!("ae_fn_{fn_id}"), ty: Type::Closure(*cid), owned: false, moves: Vec::new(), materialized: false }
        }
        Expr::DynCast(value, vtid, line, column) => {
            let inner = emit_expr(value, out, next, true, ctx);
            let id = *next;
            *next += 1;
            out.push_str(&format!("    AeDynObj *t{id} = ae_dyn_new_{vtid}({});\n", inner.text));
            out.push_str(&format!("    if (!t{id}) ae_fail(\"trait-object allocation failed\", {line}, {column});\n"));
            null_moves(out, &inner.moves, ctx);
            let tid = ctx.dyn_vtables()[*vtid].trait_id;
            Emitted { text: format!("t{id}"), ty: Type::DynTrait(tid), owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::DynCall(receiver, tid, mid, args, ret, line, column) => {
            return emit_dyn_call(receiver, *tid, *mid, args, *ret, *line, *column, out, next, ctx);
        }
        // ADR-0214 / spec/concurrency.md: the captures move into a heap
        // context whose first member is the return slot, so wait reads it
        // without knowing the capture layout. The runtime's spawn/join carry
        // the platform thread through one spelling; a NULL native handle
        // means the spawn machinery ran out of memory, fatal like every
        // other allocation failure.
        Expr::Spawn(..) => emit_spawn_expr(expr, out, next, moving, ctx),
        Expr::Wait(handle, ret, line, column) => {
            // The handle moves into wait: the slot and its context are
            // released here, and the return value — the context's first
            // member — transfers to the temporary. A NULL slot is a moved
            // handle, which safe code cannot reach past the move check.
            let h = emit_expr(handle, out, next, true, ctx);
            let t = *next; *next += 1;
            let ret_spelling = ret.c_temp(ctx).trim_end().to_owned();
            out.push_str(&format!("    ae_thread_slot *s{t} = {};\n", h.text));
            out.push_str(&format!("    if (!s{t}) ae_fail(\"use of a moved thread handle\", {line}, {column});\n"));
            out.push_str(&format!("    ae_thread_join(s{t}->native);\n"));
            out.push_str(&format!("    {ret_spelling} t{t} = *({ret_spelling} *)s{t}->ctx;\n"));
            // The ctx holds copy-semantics mutex captures: its release
            // function drops each mutex reference before the ctx is freed
            // (no leaked kernel handle when a thread handle outlives its
            // last use). Shared boxes keep the process-lifetime baseline.
            out.push_str(&format!("    if (s{t}->release) s{t}->release(s{t}->ctx);\n"));
            out.push_str(&format!("    ae_free(s{t}->ctx);\n"));
            out.push_str(&format!("    ae_free(s{t});\n"));
            null_moves(out, &h.moves, ctx);
            Emitted { text: format!("t{t}"), ty: *ret, owned: is_owned_type(*ret, ctx.structs, ctx.enums), moves: Vec::new(), materialized: true }
        }
        Expr::Field(base, fname, fty) => {
            let b = emit_expr(base, out, next, false, ctx);
            if is_owned_type(*fty, ctx.structs, ctx.enums) {
                // Owned fields are borrows: inline, consumer never releases.
                Emitted { text: format!("{}.{}", b.text, fname), ty: *fty, owned: false, moves: b.moves, materialized: true }
            } else {
                // Scalars copy immediately: a later release of the base must
                // not clobber the value (return paths release before return).
                Emitted { text: format!("{}.{}", b.text, fname), ty: *fty, owned: false, moves: b.moves, materialized: false }
            }
        }
        Expr::Binary(a, op, b, line, column, ty) if *op == Kind::And || *op == Kind::Or => {
            let l = emit_expr(a, out, next, false, ctx);
            let id = *next; *next += 1;
            // `&&` starts false and fills the result only when the left side
            // is true; `||` mirrors it. The right operand's statements land
            // inside the if body, giving real short-circuit semantics.
            let initial = if *op == Kind::And { "false" } else { "true" };
            let guard = if *op == Kind::And { l.text.clone() } else { format!("!{}", l.text) };
            out.push_str(&format!("    bool t{id} = {initial};\n    if ({guard}) {{\n"));
            let r = emit_expr(b, out, next, false, ctx);
            out.push_str(&format!("    t{id} = {};\n    }}\n", r.text));
            Emitted { text: format!("t{id}"), ty: Type::Bool, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::Binary(_, op, _, _, _, ty) if *op == Kind::Plus && *ty == Type::String => emit_string_concat_expr(expr, out, next, moving, ctx),
        Expr::Binary(..) => emit_binary_expr(expr, out, next, moving, ctx),
            _ => unreachable!("unhandled expression variant in emit_expr"),
        }
    };
    if emitted.materialized { return emitted; }
    let id = *next; *next += 1;
    out.push_str(&format!("    {}t{id} = {};\n", emitted.ty.c_temp(ctx), emitted.text));
    // Materializing keeps the expression's ownership: a view of an owned
    // element (`v[i]` of a `vec[vec]`) is a *borrow* even though its storage
    // type is owned, so the temp must never be released (ADR-0235 slice 4).
    // A fresh value already reports `owned: true` and is released here.
    Emitted { text: format!("t{id}"), ..emitted }
}
