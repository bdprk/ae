use crate::frontend::*;
use super::{emit_expr, null_moves, CodegenCtx, Emitted};

pub(super) fn emit_variable_expr(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let Expr::Variable(id, ty, line, column) = expr else {
        unreachable!("emit_variable_expr is only called for its own expression variant")
    };
        if let Type::VectorRef(elem_id) = *ty {
            out.push_str(&format!("    if (!v{id}->data) ae_fail(\"use of moved vector\", {line}, {column});\n"));
            Emitted { text: format!("(*v{id})"), ty: Type::Vector(elem_id), owned: false, moves: Vec::new(), materialized: true }
        } else if let Type::StructRef(sid) | Type::StructMut(sid) = *ty {
            // A struct borrow reads through the pointer (ADR-0184); the
            // mutable form reads the same way (ADR-0185) and writes go
            // through the field-store statement instead. The
            // dereferenced shape is the owned struct, so every consumer
            // downstream — field access, views of string fields — works
            // unchanged. There is no sentinel to check: the pointer is
            // never null, because only an address can create the borrow.
            Emitted { text: format!("(*v{id})"), ty: Type::Struct(sid), owned: false, moves: Vec::new(), materialized: true }
        } else if is_owned_type(*ty, ctx.structs, ctx.enums) {
            // Runtime backstop: a moved value's slot is empty.
            match ty {
                // Structs and enums have no runtime sentinel: the compile-time
                // move set is their only guard (documented limitation).
                Type::Struct(_) | Type::Enum(_, _) => {}
                // A thread handle or mutex guard is a plain handle: no runtime
                // string/vec sentinel backstop here.
                Type::Thread(_) | Type::Guard | Type::TaskScope | Type::DynTrait(_) => {}
                _ => {
                    let probe = match ty { Type::Vector(_) => format!("!v{id}.data"), Type::MapOf(map_id) => c_output::map_moved_probe(ctx, *map_id, *id), _ => format!("!v{id}.ptr") };
                    let message = match ty { Type::Vector(_) => "use of moved vector", Type::MapOf(_) => "use of moved map", _ => "use of moved string" };
                    out.push_str(&format!("    if ({probe}) ae_fail(\"{message}\", {line}, {column});\n"));
                }
            }
            if moving {
                let t = *next; *next += 1;
                out.push_str(&format!("    {}t{t} = v{id};\n", ty.c_temp(ctx)));
                Emitted::moved(*id, *ty, format!("t{t}"))
            } else {
                Emitted { text: format!("v{id}"), ty: *ty, owned: false, moves: Vec::new(), materialized: true }
            }
        } else {
            Emitted::value(format!("v{id}"), *ty)
        }
}

pub(super) fn emit_scalar_cast_expr(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    _moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let Expr::ScalarCast(value, from, to, line, column) = expr else {
        unreachable!("emit_scalar_cast_expr is only called for its own expression variant")
    };
        let v = emit_expr(value, out, next, false, ctx);
        let id = *next; *next += 1;
        match (from, to) {
            // Int -> float rounds to nearest (IEEE); no trap.
            (Type::Int(_), Type::Float(FloatTy::F64)) => {
                out.push_str(&format!("    double t{id} = (double)({});\n", v.text));
            }
            (Type::Int(_), Type::Float(FloatTy::F32)) => {
                out.push_str(&format!("    float t{id} = (float)({});\n", v.text));
            }
            (Type::Float(FloatTy::F64), Type::Float(FloatTy::F32)) => {
                out.push_str(&format!("    float t{id} = (float)({});\n", v.text));
            }
            (Type::Float(FloatTy::F32), Type::Float(FloatTy::F64)) => {
                out.push_str(&format!("    double t{id} = (double)({});\n", v.text));
            }
            // Float -> int truncates and traps outside the target range or
            // on non-finite values, identically to the interpreter.
            (Type::Float(FloatTy::F64), Type::Int(width)) => {
                let helper = format!("ae_f64_to_{}_trunc", width.name());
                out.push_str(&format!("    {}t{id} = {helper}({}, {line}, {column});\n", to.c_temp(ctx), v.text));
            }
            (Type::Float(FloatTy::F32), Type::Int(width)) => {
                let helper = format!("ae_f32_to_{}_trunc", width.name());
                out.push_str(&format!("    {}t{id} = {helper}({}, {line}, {column});\n", to.c_temp(ctx), v.text));
            }
            (Type::Int(IntTy::U32), Type::Char) => {
                out.push_str(&format!("    uint32_t t{id} = ae_u32_to_char({}, {line}, {column});\n", v.text));
            }
            _ => out.push_str(&format!("    {}t{id} = ({}) ({});\n", to.c_temp(ctx), to.c_temp(ctx).trim_end(), v.text)),
        }
        Emitted { text: format!("t{id}"), ty: *to, owned: false, moves: v.moves, materialized: true }
}

pub(super) fn emit_deref_ptr_expr(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    _moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let Expr::DerefPtr(pointer, line, column) = expr else {
        unreachable!("emit_deref_ptr_expr is only called for its own expression variant")
    };
        let t = emit_expr(pointer, out, next, false, ctx);
        let ty = crate::frontend::mir::expr_type(expr, ctx);
        // A view-typed deref (ADR-0245): the pointee is owned, so the
        // read must not copy the owning header. A string view copies the
        // ptr/len pair (AE_VIEW); a vector view materializes the slot's
        // address as a borrow pointer — `const family *tN` — which every
        // downstream consumer (element reads, the moved-vector guard)
        // takes directly; the len call dereferences per its family's
        // signature at the call site.
        if ty == Type::StrView {
            Emitted::value(format!("AE_VIEW(AE_PTR_READ({}))", t.text), ty)
        } else if let Type::VectorRef(elem_id) = ty {
            let family = c_output::vector_family(ctx, elem_id);
            let id = *next; *next += 1;
            out.push_str(&format!("    const {family} *t{id} = ((const {family} *)({}));\n", t.text));
            out.push_str(&format!("    if (!t{id}->data) ae_fail(\"use of moved vector\", {line}, {column});\n"));
            Emitted { text: format!("t{id}"), ty: Type::VectorRef(elem_id), owned: false, moves: Vec::new(), materialized: true }
        } else if let Type::MapRef(map_id) = ty {
            // A heap slot's map reads as the borrow pointer (ADR-0245):
            // materialize it like the vector view, with the slots
            // sentinel as the moved guard.
            let family = c_output::map_family(ctx, map_id);
            let id = *next; *next += 1;
            out.push_str(&format!("    const {family} *t{id} = ((const {family} *)({}));\n", t.text));
            out.push_str(&format!("    if (!t{id}->slots) ae_fail(\"use of moved map\", {line}, {column});\n"));
            Emitted { text: format!("t{id}"), ty: Type::MapRef(map_id), owned: false, moves: Vec::new(), materialized: true }
        } else {
            Emitted::value(format!("AE_PTR_READ({})", t.text), ty)
        }
}

pub(super) fn emit_binary_expr(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    _moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let Expr::Binary(a, op, b, line, column, _) = expr else {
        unreachable!("emit_binary_expr is only called for its own expression variant")
    };
    let l = emit_expr(a, out, next, false, ctx);
    let r = emit_expr(b, out, next, false, ctx);
    let text = binary_op_text(op, l.ty, &l.text, &r.text, *line, *column);
    let ty = if is_comparison(op) { Type::Bool } else { l.ty };
    Emitted { text, ty, owned: false, moves: Vec::new(), materialized: false }
}

fn is_comparison(op: &Kind) -> bool {
    matches!(
        op,
        Kind::EqEq | Kind::NotEq | Kind::Less | Kind::LessEq | Kind::Greater | Kind::GreaterEq
    )
}

// The C spelling of a scalar binary operation over already-rendered operand
// text. Shared by the structured tree emitter and the MIR effect emitter so
// checked-arithmetic helpers and trap positions stay identical.
pub(in crate::frontend) fn binary_op_text(
    op: &Kind,
    l_ty: Type,
    l_text: &str,
    r_text: &str,
    line: usize,
    column: usize,
) -> String {
    // f64 arithmetic maps to the C operators: no overflow trapping, no
    // fast-math, and division goes through a checked helper so `x / 0.0`
    // is a reported failure instead of a silent infinity (ADR-37).
    let floating_f64 = l_ty == Type::Float(FloatTy::F64);
    let floating_f32 = l_ty == Type::Float(FloatTy::F32);
    let floating = floating_f64 || floating_f32;
    let suffix = match l_ty {
        Type::Int(IntTy::I64) => String::new(),
        Type::Int(width) => format!("_{}", width.name()),
        _ => String::new(),
    };
    match op {
        Kind::EqEq => format!("{l_text} == {r_text}"),
        Kind::NotEq => format!("{l_text} != {r_text}"),
        Kind::Less => format!("{l_text} < {r_text}"),
        Kind::LessEq => format!("{l_text} <= {r_text}"),
        Kind::Greater => format!("{l_text} > {r_text}"),
        Kind::GreaterEq => format!("{l_text} >= {r_text}"),
        Kind::Plus if floating => format!("{l_text} + {r_text}"),
        Kind::Minus if floating => format!("{l_text} - {r_text}"),
        Kind::Star if floating => format!("{l_text} * {r_text}"),
        Kind::Slash if floating_f32 => format!("ae_f32_div({l_text}, {r_text}, {line}, {column})"),
        Kind::Slash if floating_f64 => format!("ae_f64_div({l_text}, {r_text}, {line}, {column})"),
        Kind::Plus => format!("ae_add{suffix}({l_text}, {r_text}, {line}, {column})"),
        Kind::Minus => format!("ae_sub{suffix}({l_text}, {r_text}, {line}, {column})"),
        Kind::Star => format!("ae_mul{suffix}({l_text}, {r_text}, {line}, {column})"),
        Kind::Slash => format!("ae_div{suffix}({l_text}, {r_text}, {line}, {column})"),
        Kind::Percent => format!("ae_mod{suffix}({l_text}, {r_text}, {line}, {column})"),
        Kind::Pipe => match l_ty {
            Type::Int(width) if width != IntTy::I64 => format!("({})({l_text} | {r_text})", width.c_name()),
            _ => format!("({l_text} | {r_text})"),
        },
        Kind::Caret => match l_ty {
            Type::Int(width) if width != IntTy::I64 => format!("({})({l_text} ^ {r_text})", width.c_name()),
            _ => format!("({l_text} ^ {r_text})"),
        },
        Kind::Amp => match l_ty {
            Type::Int(width) if width != IntTy::I64 => format!("({})({l_text} & {r_text})", width.c_name()),
            _ => format!("({l_text} & {r_text})"),
        },
        Kind::Shl => match l_ty {
            // A shift count at or past the width traps (spec/types.md);
            // the masked inline form was x86-only wrapping semantics.
            Type::Int(IntTy::I64) => format!("ae_shl({l_text}, {r_text}, {line}, {column})"),
            Type::Int(_) => format!("ae_shl{suffix}({l_text}, {r_text}, {line}, {column})"),
            _ => unreachable!(),
        },
        Kind::Shr => match l_ty {
            Type::Int(IntTy::I64) => format!("ae_shr({l_text}, {r_text}, {line}, {column})"),
            Type::Int(_) => format!("ae_shr{suffix}({l_text}, {r_text}, {line}, {column})"),
            _ => unreachable!(),
        },
        _ => unreachable!(),
    }
}

pub(super) fn emit_string_concat_expr(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    _moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let Expr::Binary(a, _, b, line, column, _) = expr else {
        unreachable!("emit_string_concat_expr is only called for its own expression variant")
    };
        // A literal operand is program text, not an owned value: emitting
        // it as ae_str_from would allocate and free a fresh buffer on
        // every evaluation only so ae_str_cat could free it again.
        // The fused helpers copy the literal straight into the result and
        // consume just the non-literal side. A literal is a pure
        // expression, so skipping its evaluation changes nothing.
        let owned_part = |part: &Emitted| if part.owned {
            part.text.clone()
        } else {
            format!("ae_str_copy_view(AE_VIEW({}), {line}, {column})", part.text)
        };
        let id = *next; *next += 1;
        // A `to_string(i64)` on the other side also skips the allocator:
        // the digits are formatted into a stack buffer that dies with the
        // expression, so `"k" + to_string(n)` performs one allocation in
        // total. Same formatter, same value, no owned temporary.
        let digits_of = |part: &Expr, out: &mut String, next: &mut usize| -> Option<(String, Type)> {
            if let Expr::ToString(inner, _, _) = part
                && matches!(crate::frontend::mir::expr_type(inner, ctx), Type::Int(_))
            {
                let v = emit_expr(inner, out, next, false, ctx);
                return Some((v.text, v.ty));
            }
            None
        };
        if let Expr::StrLit(text, _, _) = a.as_ref() {
            if let Some((value, vty)) = digits_of(b, out, next) {
                if matches!(vty, Type::Int(IntTy::U64 | IntTy::Usize)) {
                    out.push_str(&format!("    char buf{id}[24];\n    const int64_t dlen{id} = ae_u64_to_buf((uint64_t)({value}), buf{id}, {line}, {column});\n"));
                } else {
                    out.push_str(&format!("    char buf{id}[24];\n    const int64_t dlen{id} = ae_int_to_buf({value}, buf{id}, {line}, {column});\n"));
                }
                out.push_str(&format!("    ae_string t{id} = ae_str_cat_lit_buf(\"{text}\", buf{id}, dlen{id}, {line}, {column});\n"));
                return Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true };
            }
            let r = emit_expr(b, out, next, true, ctx);
            let right = owned_part(&r);
            out.push_str(&format!("    ae_string t{id} = ae_str_cat_lit_left(\"{text}\", {right}, {line}, {column});\n"));
            null_moves(out, &r.moves, ctx);
            return Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true };
        }
        if let Expr::StrLit(text, _, _) = b.as_ref() {
            if let Some((value, vty)) = digits_of(a, out, next) {
                if matches!(vty, Type::Int(IntTy::U64 | IntTy::Usize)) {
                    out.push_str(&format!("    char buf{id}[24];\n    const int64_t dlen{id} = ae_u64_to_buf((uint64_t)({value}), buf{id}, {line}, {column});\n"));
                } else {
                    out.push_str(&format!("    char buf{id}[24];\n    const int64_t dlen{id} = ae_int_to_buf({value}, buf{id}, {line}, {column});\n"));
                }
                out.push_str(&format!("    ae_string t{id} = ae_str_cat_buf_lit(buf{id}, dlen{id}, \"{text}\", {line}, {column});\n"));
                return Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true };
            }
            let l = emit_expr(a, out, next, true, ctx);
            let left = owned_part(&l);
            out.push_str(&format!("    ae_string t{id} = ae_str_cat_lit_right({left}, \"{text}\", {line}, {column});\n"));
            null_moves(out, &l.moves, ctx);
            return Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true };
        }
        let l = emit_expr(a, out, next, true, ctx);
        let r = emit_expr(b, out, next, true, ctx);
        // ae_str_cat frees both operands, so only a value this
        // expression actually owns may be handed over. Views, vec elements
        // and struct fields are borrows: they are copied instead, and the
        // borrow stays valid and untouched.
        let (left, right) = (owned_part(&l), owned_part(&r));
        out.push_str(&format!("    ae_string t{id} = ae_str_cat({left}, {right}, {line}, {column});\n"));
        let mut moves = l.moves; moves.extend(r.moves);
        null_moves(out, &moves, ctx);
        Emitted { text: format!("t{id}"), ty: Type::String, owned: true, moves: Vec::new(), materialized: true }
}

pub(super) fn emit_spawn_expr(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    _moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let Expr::Spawn(slots, callable, tid, line, column) = expr else {
        unreachable!("emit_spawn_expr is only called for its own expression variant")
    };
        let (entry, ctx_ty, fn_member, borrow_captures) = match &**callable {
            Expr::ClosureLit(cid) | Expr::Variable(_, Type::Closure(cid), ..) => {
                let fn_id = ctx.closure_fn_id(*cid);
                let borrows = ctx.closure_borrow_captures(*cid);
                (format!("ae_thread_entry_{fn_id}"), format!("ae_thread_ctx_{fn_id}"), None, borrows)
            }
            // The function value rides the context: the trampoline calls
            // through the packaged pointer.
            Expr::Variable(_, Type::Fn(sig), ..) =>
                (format!("ae_thread_entry_f{sig}"), format!("ae_thread_fncall_{sig}"), Some(callable.clone()), Vec::new()),
            other => unreachable!("spawn callable shape: {other:?}"),
        };
        let fn_id = match &**callable {
            Expr::ClosureLit(cid) | Expr::Variable(_, Type::Closure(cid), ..) => ctx.closure_fn_id(*cid),
            _ => 0,
        };
        let t = *next; *next += 1;
        out.push_str(&format!("    {ctx_ty} *ctx{t} = ae_alloc(sizeof({ctx_ty}), {line}, {column});\n"));
        let mut moves = Vec::new();
        // A mutex capture is copy-semantics: the ctx store copies the
        // handle, so the copy must take a reference (release paired with
        // the ctx's release function at wait). Other capture types move or
        // borrow as before.
        let mut ctx_release = String::from("NULL");
        for (index, slot) in slots.iter().enumerate() {
            let value = emit_expr(slot, out, next, true, ctx);
            moves.extend(value.moves);
            if matches!(value.ty, Type::Mutex) {
                *next += 1;
                out.push_str(&format!("    ctx{t}->f{index} = ae_mutex_copy({});\n", value.text));
                ctx_release = format!("ae_thread_ctx_release_{fn_id}");
            } else {
                out.push_str(&format!("    ctx{t}->f{index} = {};\n", value.text));
            }
        }
        // The borrow captures read the caller's storage through the
        // read-only forms the closure's own parameters carry; the join
        // proof (ADR-0215) guarantees the storage outlives the reads.
        let value_base = slots.len();
        for (index, (outer_id, hidden)) in borrow_captures.iter().enumerate() {
            let field = value_base + index;
            let form = match hidden {
                Type::StrView => format!("AE_VIEW(v{outer_id})"),
                Type::VectorRef(_) | Type::StructRef(_) => format!("&v{outer_id}"),
                other => unreachable!("borrow capture form: {other:?}"),
            };
            out.push_str(&format!("    ctx{t}->f{field} = {};
", form));
        }
        if let Some(fn_value) = fn_member {
            let value = emit_expr(&fn_value, out, next, false, ctx);
            moves.extend(value.moves);
            out.push_str(&format!("    ctx{t}->fn = {};\n", value.text));
        }
        out.push_str(&format!("    void *native{t} = ae_thread_spawn({entry}, ctx{t});\n"));
        out.push_str(&format!("    if (!native{t}) ae_fail(\"out of memory\", {line}, {column});\n"));
        null_moves(out, &moves, ctx);
        out.push_str(&format!("    ae_thread_slot *t{t} = ae_alloc(sizeof(ae_thread_slot), {line}, {column});\n"));
        out.push_str(&format!("    t{t}->native = native{t};\n"));
        out.push_str(&format!("    t{t}->ctx = (void *)ctx{t};\n"));
        out.push_str(&format!("    t{t}->release = {ctx_release};\n"));
        Emitted { text: format!("t{t}"), ty: Type::Thread(*tid), owned: true, moves: Vec::new(), materialized: true }
}


pub(super) fn emit_int_method_expr(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    _moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let Expr::IntMethod(kind, receiver, arg, result_ty, _, _) = expr else {
        unreachable!("emit_int_method_expr is only called for its own expression variant")
    };
        let recv = emit_expr(receiver, out, next, false, ctx);
        let Type::Int(width) = recv.ty else { unreachable!("IntMethod receiver must be integer") };
        let w = width.name();
        let rhs = arg.as_ref().map(|a| emit_expr(a, out, next, false, ctx));
        let id = *next;
        *next += 1;
        match kind {
            IntMethodKind::WrappingAdd
            | IntMethodKind::WrappingSub
            | IntMethodKind::WrappingMul
            | IntMethodKind::WrappingNeg
            | IntMethodKind::SaturatingAdd
            | IntMethodKind::SaturatingSub
            | IntMethodKind::SaturatingMul => {
                let prefix = match kind {
                    IntMethodKind::WrappingAdd => "ae_wrap_add",
                    IntMethodKind::WrappingSub => "ae_wrap_sub",
                    IntMethodKind::WrappingMul => "ae_wrap_mul",
                    IntMethodKind::WrappingNeg => "ae_wrap_neg",
                    IntMethodKind::SaturatingAdd => "ae_sat_add",
                    IntMethodKind::SaturatingSub => "ae_sat_sub",
                    IntMethodKind::SaturatingMul => "ae_sat_mul",
                    _ => unreachable!(),
                };
                if let Some(r) = rhs {
                    out.push_str(&format!("    {}t{id} = {prefix}_{w}({}, {});\n", result_ty.c_temp(ctx), recv.text, r.text));
                } else {
                    out.push_str(&format!("    {}t{id} = {prefix}_{w}({});\n", result_ty.c_temp(ctx), recv.text));
                }
            }
            IntMethodKind::CheckedAdd
            | IntMethodKind::CheckedSub
            | IntMethodKind::CheckedMul
            | IntMethodKind::CheckedDiv
            | IntMethodKind::CheckedRem
            | IntMethodKind::CheckedNeg => {
                let Type::Enum(_, eid) = *result_ty else { unreachable!("checked_* must return Option[T]") };
                let prefix = match kind {
                    IntMethodKind::CheckedAdd => "ae_opt_add",
                    IntMethodKind::CheckedSub => "ae_opt_sub",
                    IntMethodKind::CheckedMul => "ae_opt_mul",
                    IntMethodKind::CheckedDiv => "ae_opt_div",
                    IntMethodKind::CheckedRem => "ae_opt_mod",
                    IntMethodKind::CheckedNeg => "ae_opt_neg",
                    _ => unreachable!(),
                };
                let val_id = *next;
                *next += 1;
                out.push_str(&format!("    {} r{val_id} = 0;\n", width.c_name()));
                out.push_str(&format!("    ae_e{eid} t{id};\n"));
                let call = if let Some(r) = rhs {
                    format!("{prefix}_{w}({}, {}, &r{val_id})", recv.text, r.text)
                } else {
                    format!("{prefix}_{w}({}, &r{val_id})", recv.text)
                };
                out.push_str(&format!("    if ({call}) {{\n"));
                out.push_str(&format!("        t{id} = (ae_e{eid}){{ AE_E{eid}_0, {{ .v0 = {{ r{val_id} }} }} }};\n"));
                out.push_str("    } else {\n");
                out.push_str(&format!("        t{id} = (ae_e{eid}){{ AE_E{eid}_1 }};\n"));
                out.push_str("    }\n");
            }
        }
        Emitted { text: format!("t{id}"), ty: *result_ty, owned: false, moves: Vec::new(), materialized: true }
}
