//! Value, argument and temporary rendering shared by the MIR effect emitters.
use super::*;
use super::super::mir::{CallArg, CallCallee, FieldValue, MirValue, StrBuiltinKind, StrOperand, StrReadOperand, TempExpr};
use super::super::{codegen, c_output, Type, IntTy, FloatTy};
use std::collections::HashMap;

// The C spelling of a scalar value extracted into a MIR effect. It matches
// the structured-tree expression emitter for the same literal, local copy or
// previously computed temporary.
pub(super) fn mir_value_text(value: &MirValue, temps: &HashMap<usize, String>) -> String {
    match value {
        MirValue::Int(n) => format!("INT64_C({n})"),
        MirValue::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        MirValue::Char(c) => format!("UINT32_C({})", *c as u32),
        MirValue::Float(x) => codegen::c_float_literal(*x),
        MirValue::Local(id, _) => format!("v{id}"),
        MirValue::Temp(id, _) => temps
            .get(id)
            .cloned()
            .expect("a chain step must be emitted before its temporary is read"),
    }
}

// The C spelling of a scalar field read: a borrowed struct root dereferences
// through its pointer, an owned root is addressed directly.
pub(super) fn field_read_member(root: usize, path: &[(String, Type)], base_ty: Type) -> String {
    let path_text = path.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(".");
    if matches!(base_ty, Type::StructRef(_) | Type::StructMut(_)) {
        format!("(*v{root}).{path_text}")
    } else {
        format!("v{root}.{path_text}")
    }
}

// The scalar type a rendered MirValue carries, for operand-type-dependent
// binary spellings (checked helpers, float operators, width suffixes).
pub(super) fn mir_value_type(value: &MirValue) -> Type {
    match value {
        MirValue::Int(_) => Type::Int(IntTy::I64),
        MirValue::Bool(_) => Type::Bool,
        MirValue::Char(_) => Type::Char,
        MirValue::Float(_) => Type::Float(FloatTy::F64),
        MirValue::Local(_, ty) | MirValue::Temp(_, ty) => *ty,
    }
}

pub(super) fn mir_call_name(callee: &CallCallee, ctx: &codegen::CodegenCtx<'_>) -> String {
    match callee {
        CallCallee::Function(fn_id) => ctx.extern_name(*fn_id).unwrap_or_else(|| format!("ae_fn_{fn_id}")),
        CallCallee::Closure(slot) => format!("v{slot}"),
    }
}

// The moved-container probe matches the tree emitter's variable read: owned
// strings/vectors/maps check their sentinel, a vector borrow checks through
// the pointer. The call writes `int64_t t{next}` and advances `next`.
pub(super) fn emit_length(
    src: usize,
    base_ty: Type,
    probe_line: usize,
    probe_col: usize,
    line: usize,
    col: usize,
    out: &mut String,
    next: &mut usize,
    ctx: &codegen::CodegenCtx<'_>,
) {
    let probe = match base_ty {
        Type::String => Some((format!("!v{src}.ptr"), "use of moved string")),
        Type::Vector(_) => Some((format!("!v{src}.data"), "use of moved vector")),
        Type::MapOf(map_id) => Some((c_output::map_moved_probe(ctx, map_id, src), "use of moved map")),
        Type::VectorRef(_) => Some((format!("!v{src}->data"), "use of moved vector")),
        _ => None,
    };
    if let Some((probe, message)) = probe {
        out.push_str(&format!("    if ({probe}) ae_fail(\"{message}\", {probe_line}, {probe_col});\n"));
    }
    let text = match base_ty {
        Type::VectorRef(_) => format!("(*v{src})"),
        _ => format!("v{src}"),
    };
    let effective = match base_ty {
        Type::VectorRef(elem) => Type::Vector(elem),
        _ => base_ty,
    };
    let call = match effective {
        Type::String | Type::StrView => format!("ae_str_len(AE_VIEW({text}), {line}, {col})"),
        Type::Vector(elem_id) => format!("{}_len({text}, {line}, {col})", c_output::vector_family(ctx, elem_id)),
        Type::Slice(_) | Type::SliceMut(_) => format!("ae_slice_len({text}, {line}, {col})"),
        Type::MapOf(map_id) => format!("{}_len(&{text}, {line}, {col})", c_output::map_family(ctx, map_id)),
        Type::MapRef(map_id) => format!("{}_len({text}, {line}, {col})", c_output::map_family(ctx, map_id)),
        other => unreachable!("len of unsupported type {other:?}"),
    };
    let temp = *next;
    *next += 1;
    out.push_str(&format!("    int64_t t{temp} = {call};\n"));
}

// Render aggregate initializer fields in source order. A string literal field
// materialises its own `ae_string` temporary, matching the tree emitter;
// a unit slot writes `0`.
pub(super) fn aggregate_fields_text(
    fields: &[FieldValue],
    out: &mut String,
    next: &mut usize,
    ctx: &codegen::CodegenCtx<'_>,
    temps: &HashMap<usize, String>,
) -> (Vec<String>, Vec<usize>) {
    let mut parts = Vec::with_capacity(fields.len());
    let mut forfeits = Vec::new();
    for field in fields {
        match field {
            FieldValue::Unit => parts.push("0".to_owned()),
            FieldValue::Value(value) => parts.push(mir_value_text(value, temps)),
            // A computed field writes its temporary in source order, exactly
            // where the tree emitter evaluates the field expression.
            FieldValue::Temp(expr) => parts.push(emit_temp_expr(expr, out, next, ctx, temps)),
            FieldValue::Str(text, line, col) => {
                let temp = *next;
                *next += 1;
                out.push_str(&format!("    ae_string t{temp} = ae_str_from(\"{text}\", {line}, {col});\n"));
                parts.push(format!("t{temp}"));
            }
            FieldValue::MovedString { id, probe_line, probe_col } => {
                out.push_str(&format!(
                    "    if (!v{id}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"
                ));
                let temp = *next;
                *next += 1;
                out.push_str(&format!("    ae_string t{temp} = v{id};\n"));
                forfeits.push(*id);
                parts.push(format!("t{temp}"));
            }
        }
    }
    (parts, forfeits)
}

// Render the argument list in source order, emitting each moved-string
// probe and snapshot temporary as it is reached. Returns the argument text
// and the string slots to forfeit after the call.
pub(super) fn call_arguments_text(
    args: &[CallArg],
    out: &mut String,
    next: &mut usize,
    temps: &HashMap<usize, String>,
    ctx: &codegen::CodegenCtx<'_>,
) -> (String, Vec<(usize, Type)>) {
    let mut forfeits = Vec::new();
    let mut parts = Vec::with_capacity(args.len());
    for arg in args {
        let text = match arg {
            CallArg::Value(value) => mir_value_text(value, temps),
            CallArg::Borrow { slot, take_address } => {
                if *take_address { format!("&v{slot}") } else { format!("v{slot}") }
            }
            CallArg::FnPtr(id) => ctx.exposure_name(*id).unwrap_or_else(|| format!("ae_fn_{id}")),
            // A borrowed string view handed to a `&string` parameter.
            CallArg::View(slot) => format!("AE_VIEW(v{slot})"),
            CallArg::Str(text, line, col) => {
                let temp = *next;
                *next += 1;
                out.push_str(&format!("    ae_string t{temp} = ae_str_from(\"{text}\", {line}, {col});\n"));
                format!("t{temp}")
            }
            CallArg::MovedString { id, probe_line, probe_col } => {
                out.push_str(&format!("    if (!v{id}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
                let temp = *next;
                *next += 1;
                out.push_str(&format!("    ae_string t{temp} = v{id};\n"));
                forfeits.push((*id, Type::String));
                format!("t{temp}")
            }
            // An owned struct/enum/vector/map local moved into the call: the
            // container shapes probe their moved sentinel at the variable
            // occurrence, then a snapshot temporary becomes the argument.
            CallArg::MovedOwned { id, ty, probe_line, probe_col } => {
                let probe = match ty {
                    Type::Vector(_) => Some((format!("!v{id}.data"), "use of moved vector")),
                    Type::MapOf(map_id) => Some((c_output::map_moved_probe(ctx, *map_id, *id), "use of moved map")),
                    _ => None,
                };
                if let Some((probe, message)) = probe {
                    out.push_str(&format!("    if ({probe}) ae_fail(\"{message}\", {probe_line}, {probe_col});\n"));
                }
                let temp = *next;
                *next += 1;
                out.push_str(&format!("    {}t{temp} = v{id};\n", ty.c_temp(ctx)));
                forfeits.push((*id, *ty));
                format!("t{temp}")
            }
        };
        parts.push(text);
    }
    // A Copy struct owns nothing, so moving it forfeits no slot; only an
    // owned (non-Copy) value hands its storage to the callee.
    forfeits.retain(|(_, ty)| crate::frontend::is_owned_type(*ty, ctx.structs, ctx.enums));
    (parts.join(", "), forfeits)
}

// Render one read-only string operand of a builtin: a literal materialises an
// `ae_string` temporary (returned as the release target), a borrowed view or
// field uses its lvalue, and an owned local is probed first.
pub(super) fn render_str_read_operand(
    operand: &StrReadOperand,
    out: &mut String,
    next: &mut usize,
    temps: &HashMap<usize, String>,
) -> (String, Option<String>) {
    match operand {
        StrReadOperand::Lit(text, l, c) => {
            let t = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{t} = ae_str_from(\"{text}\", {l}, {c});\n"));
            (format!("t{t}"), Some(format!("t{t}")))
        }
        StrReadOperand::View(slot) => (format!("v{slot}"), None),
        StrReadOperand::Owned { id, probe_line, probe_col } => {
            out.push_str(&format!("    if (!v{id}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            (format!("v{id}"), None)
        }
        StrReadOperand::TempView(id) => (
            temps.get(id).cloned().expect("a field-view alias must precede the builtin"),
            None,
        ),
        StrReadOperand::FieldView { root, base_ty, path } => {
            (field_read_member(*root, path, *base_ty), None)
        }
        StrReadOperand::TempOwned(id) => {
            let buffer = temps.get(id).cloned().expect("an owned temporary must precede the consumer");
            (buffer.clone(), Some(buffer))
        }
    }
}

// Render a string concatenation into a temporary and return its C name. When
// `result` is given (a reserved name) it is used; otherwise a fresh temporary is
// allocated *before* the operand snapshots, matching the tree emitter's
// numbering. Owned-local operands are probed, snapshotted, and forfeited.
pub(super) fn render_str_concat(
    lhs: &StrOperand,
    rhs: &StrOperand,
    result: Option<String>,
    out: &mut String,
    next: &mut usize,
    temps: &HashMap<usize, String>,
    line: usize,
    col: usize,
) -> String {
    let result = result.unwrap_or_else(|| {
        let id = *next;
        *next += 1;
        format!("t{id}")
    });
    let mut owned_moved: Vec<usize> = Vec::new();
    let operand_text = |operand: &StrOperand,
                            out: &mut String,
                            next: &mut usize,
                            owned_moved: &mut Vec<usize>|
     -> String {
        match operand {
            StrOperand::Lit(text) => format!("\"{text}\""),
            StrOperand::View(slot) => format!("ae_str_copy_view(AE_VIEW(v{slot}), {line}, {col})"),
            StrOperand::FieldView { root, base_ty, path } => {
                let member = field_read_member(*root, path, *base_ty);
                format!("ae_str_copy_view(AE_VIEW({member}), {line}, {col})")
            }
            StrOperand::TempView(id) => {
                let alias = temps.get(id).cloned().expect("a field-view alias step must be emitted before the concatenation");
                format!("ae_str_copy_view(AE_VIEW({alias}), {line}, {col})")
            }
            StrOperand::TempOwned(id) => temps.get(id).cloned().expect("an owned operand step must be emitted before the concatenation"),
            StrOperand::Owned { id: slot, probe_line, probe_col } => {
                out.push_str(&format!("    if (!v{slot}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
                let temp = *next;
                *next += 1;
                out.push_str(&format!("    ae_string t{temp} = v{slot};\n"));
                owned_moved.push(*slot);
                format!("t{temp}")
            }
        }
    };
    let cat = match (lhs, rhs) {
        (StrOperand::Lit(left), right) => {
            let right_text = operand_text(right, out, next, &mut owned_moved);
            format!("ae_str_cat_lit_left(\"{left}\", {right_text}, {line}, {col})")
        }
        (left, StrOperand::Lit(right)) => {
            let left_text = operand_text(left, out, next, &mut owned_moved);
            format!("ae_str_cat_lit_right({left_text}, \"{right}\", {line}, {col})")
        }
        (left, right) => {
            let left_text = operand_text(left, out, next, &mut owned_moved);
            let right_text = operand_text(right, out, next, &mut owned_moved);
            format!("ae_str_cat({left_text}, {right_text}, {line}, {col})")
        }
    };
    out.push_str(&format!("    ae_string {result} = {cat};\n"));
    for slot in owned_moved {
        out.push_str(&format!("    ae_str_forfeit(&v{slot});\n"));
    }
    result
}

// `"k" + to_string(i)` / `to_string(i) + "k"`: the tree emitter names the
// stack buffer after the concatenation result temporary, then writes that
// same temporary with `ae_str_cat_lit_buf` / `ae_str_cat_buf_lit`.
pub(super) fn render_str_cat_lit_buf(
    lit: &str,
    lit_left: bool,
    value: &MirValue,
    from: Type,
    result: Option<String>,
    out: &mut String,
    next: &mut usize,
    temps: &HashMap<usize, String>,
    line: usize,
    col: usize,
) -> String {
    let result = result.unwrap_or_else(|| {
        let id = *next;
        *next += 1;
        format!("t{id}")
    });
    let id = result.strip_prefix('t').unwrap_or(&result);
    let text = mir_value_text(value, temps);
    if matches!(from, Type::Int(IntTy::U64 | IntTy::Usize)) {
        out.push_str(&format!(
            "    char buf{id}[24];\n    const int64_t dlen{id} = ae_u64_to_buf((uint64_t)({text}), buf{id}, {line}, {col});\n"
        ));
    } else {
        out.push_str(&format!(
            "    char buf{id}[24];\n    const int64_t dlen{id} = ae_int_to_buf({text}, buf{id}, {line}, {col});\n"
        ));
    }
    if lit_left {
        out.push_str(&format!(
            "    ae_string {result} = ae_str_cat_lit_buf(\"{lit}\", buf{id}, dlen{id}, {line}, {col});\n"
        ));
    } else {
        out.push_str(&format!(
            "    ae_string {result} = ae_str_cat_buf_lit(buf{id}, dlen{id}, \"{lit}\", {line}, {col});\n"
        ));
    }
    result
}

// Emit one temporary computation and return its C spelling. `Copy` aliases an
// existing value and writes no statement; every other expression writes a C
// temporary and returns its name.
pub(super) fn emit_temp_expr(
    expr: &TempExpr,
    out: &mut String,
    next: &mut usize,
    ctx: &codegen::CodegenCtx<'_>,
    temps: &HashMap<usize, String>,
) -> String {
    match expr {
        TempExpr::Copy(value) => mir_value_text(value, temps),
        TempExpr::FieldRead { ty, root, base_ty, path } => {
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {};\n", ty.c_temp(ctx), field_read_member(*root, path, *base_ty)));
            format!("t{temp}")
        }
        TempExpr::Binary { ty, lhs, op, rhs, line, col } => {
            let operand_ty = mir_value_type(lhs);
            let expr = codegen::binary_op_text(op, operand_ty, &mir_value_text(lhs, temps), &mir_value_text(rhs, temps), *line, *col);
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {expr};\n", ty.c_temp(ctx)));
            format!("t{temp}")
        }
        TempExpr::Call { ty, callee, args, view_releases } => {
            let name = mir_call_name(callee, ctx);
            let (arguments, forfeits) = call_arguments_text(args, out, next, temps, ctx);
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {name}({arguments});\n", ty.c_temp(ctx)));
            for src in view_releases {
                let buffer = temps.get(src).cloned().expect("an owned view temporary must be emitted before its release");
                let name = buffer.strip_prefix("AE_VIEW(").and_then(|s| s.strip_suffix(')')).unwrap_or(&buffer);
                out.push_str(&format!("    ae_str_release(&{name});\n"));
            }
            codegen::null_moves(out, &forfeits, ctx);
            format!("t{temp}")
        }
        TempExpr::VecIndex { src, recv_ty, index, line, col } => {
            let (by_ref, elem_id) = match recv_ty {
                Type::Vector(id) => (false, *id),
                Type::VectorRef(id) => (true, *id),
                other => unreachable!("vector element read from {other:?}"),
            };
            let probe = if by_ref { format!("!v{src}->data") } else { format!("!v{src}.data") };
            out.push_str(&format!("    if ({probe}) ae_fail(\"use of moved vector\", {line}, {col});\n"));
            let ptr_recv = if by_ref { format!("v{src}") } else { format!("&v{src}") };
            let c_elem = c_output::c_type_field(ctx.vector_elem(elem_id), ctx);
            let storage = if c_elem.trim_end().ends_with('*') {
                format!("{c_elem} const *")
            } else {
                format!("const {c_elem} *")
            };
            // The element read stays an inline expression (the tree emitter
            // does not materialise it either): only the moved-vector probe is
            // a statement, so the destination declaration keeps the same shape
            // and temporary numbering as the structured emitter.
            format!(
                "(*(({storage})ae_gvec_at({ptr_recv}, {}, {line}, {col})))",
                mir_value_text(index, temps)
            )
        }
        TempExpr::StrVecIndex { src, recv_ty, index, line, col } => {
            let by_ref = matches!(recv_ty, Type::VectorRef(_));
            let probe = if by_ref { format!("!v{src}->data") } else { format!("!v{src}.data") };
            out.push_str(&format!("    if ({probe}) ae_fail(\"use of moved vector\", {line}, {col});\n"));
            let access = if by_ref {
                format!("ae_strvec_get_const(v{src}")
            } else {
                format!("ae_strvec_get(&v{src}")
            };
            format!("AE_VIEW((*{access}, {}, {line}, {col})))", mir_value_text(index, temps))
        }
        // A string field read used as a concatenation operand: the alias is
        // the owner's field lvalue and writes no C statement, so the
        // concatenation copies it inline with the tree emitter's shape.
        TempExpr::FieldViewAlias { root, base_ty, path } => {
            return field_read_member(*root, path, *base_ty);
        }
        TempExpr::TempFieldAlias { src, path } => {
            let alias = temps.get(src).cloned().expect("a struct temporary must precede its field alias");
            let path_text = path.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(".");
            return format!("{alias}.{path_text}");
        }
        // A struct literal built as a value (`take(O { n: 1 })`): each string
        // literal field materialises its own temporary, then the aggregate is
        // written and activated, exactly like the tree emitter's inline form.
        TempExpr::Aggregate { ty, sid, fields } => {
            let (parts, _forfeits) = aggregate_fields_text(fields, out, next, ctx, temps);
            let init = if parts.is_empty() { "0".to_owned() } else { parts.join(", ") };
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {{ {init} }};\n", ty.c_temp(ctx)));
            out.push_str(&format!("    AE_T{sid}_ACTIVATE(t{temp});\n"));
            format!("t{temp}")
        }
        // An enum literal built as a value (`take(E::A)`): the tag and payload
        // go straight into a temporary; an enum has no activation preamble.
        TempExpr::Variant { ty, eid, vidx, fields } => {
            let (parts, _forfeits) = aggregate_fields_text(fields, out, next, ctx, temps);
            let payload = if parts.is_empty() {
                "{ 0 }".to_owned()
            } else {
                format!("{{ .v{vidx} = {{ {} }} }}", parts.join(", "))
            };
            let temp = *next;
            *next += 1;
            out.push_str(&format!(
                "    {}t{temp} = {{ AE_E{eid}_{vidx}, {payload} }};\n",
                ty.c_temp(ctx)
            ));
            format!("t{temp}")
        }
        TempExpr::ZeroCall { c_name, ty } => {
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {c_name}();\n", ty.c_temp(ctx)));
            format!("t{temp}")
        }
        TempExpr::StrEq { lhs, rhs, negated } => {
            let (l_text, l_owned) = render_str_read_operand(lhs, out, next, temps);
            let (r_text, r_owned) = render_str_read_operand(rhs, out, next, temps);
            let temp = *next;
            *next += 1;
            let not = if *negated { "!" } else { "" };
            out.push_str(&format!("    bool t{temp} = {not}ae_str_eq(AE_VIEW({l_text}), AE_VIEW({r_text}));\n"));
            if let Some(buffer) = l_owned {
                out.push_str(&format!("    ae_str_release(&{buffer});\n"));
            }
            if let Some(buffer) = r_owned {
                out.push_str(&format!("    ae_str_release(&{buffer});\n"));
            }
            format!("t{temp}")
        }
        TempExpr::ParseInt { operand, ty, line, col } => {
            let (text, owned) = render_str_read_operand(operand, out, next, temps);
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = ae_parse_int(AE_VIEW({text}), {line}, {col});\n", ty.c_temp(ctx)));
            if let Some(owned) = owned {
                out.push_str(&format!("    ae_str_release(&{owned});\n"));
            }
            format!("t{temp}")
        }
        TempExpr::EmptyVec { ty, elem_ty, line, col } => {
            let t = *next;
            *next += 1;
            if *elem_ty == Type::String {
                out.push_str(&format!("    ae_strvec t{t} = ae_strvec_new({line}, {col});\n"));
            } else {
                let Type::Vector(id) = ty else {
                    unreachable!("an empty generic vector literal must carry a vector type");
                };
                let c_elem = c_output::c_type_field(*elem_ty, ctx);
                let drop_fn = c_output::gvec_drop_expr(ctx, *id, ctx.structs, ctx.enums);
                out.push_str(&format!(
                    "    ae_gvec t{t} = ae_gvec_new((int64_t)sizeof({c_elem}), {drop_fn}, {line}, {col});\n"
                ));
            }
            format!("t{t}")
        }
        TempExpr::StringView { src, probe_line, probe_col } => {
            out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            format!("AE_VIEW(v{src})")
        }
        // A view of a string field the source aliased into an earlier step: the
        // member lvalue is borrowed directly.
        TempExpr::StringViewAlias { src } => {
            let alias = temps.get(src).cloned().expect("a field-view alias must precede the view");
            format!("AE_VIEW({alias})")
        }
        // A view of an owned temporary (a call result, a slice): borrow its
        // buffer; the enclosing call releases it (`view_releases`).
        TempExpr::StringViewOwned { src } => {
            let buffer = temps.get(src).cloned().expect("an owned temporary must precede the view");
            format!("AE_VIEW({buffer})")
        }
        // A view of a string literal: materialise its `ae_string` buffer and
        // borrow it; the enclosing call releases it after.
        TempExpr::StringViewLit { text, line, col } => {
            let t = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{t} = ae_str_from(\"{text}\", {line}, {col});\n"));
            format!("AE_VIEW(t{t})")
        }
        // The two-operand string builtins: render the borrow/literal operands
        // in source order, call the tree emitter's helper, then release an
        // owned literal operand. `find` drops the needle before the haystack;
        // the boolean builtins and `split` drop the haystack first.
        TempExpr::StrBuiltin { kind, ty, hay, needle, line, col } => {
            let (hay_text, hay_owned) = render_str_read_operand(hay, out, next, temps);
            let (needle_text, needle_owned) = render_str_read_operand(needle, out, next, temps);
            let temp = *next;
            *next += 1;
            let call = match kind {
                StrBuiltinKind::Find => format!("ae_find(AE_VIEW({hay_text}), AE_VIEW({needle_text}), {line}, {col})"),
                StrBuiltinKind::Split => format!("ae_split(AE_VIEW({hay_text}), AE_VIEW({needle_text}), {line}, {col})"),
                StrBuiltinKind::Contains => format!("ae_contains(AE_VIEW({hay_text}), AE_VIEW({needle_text}), {line}, {col})"),
                StrBuiltinKind::StartsWith => format!("ae_starts_with(AE_VIEW({hay_text}), AE_VIEW({needle_text}))"),
                StrBuiltinKind::EndsWith => format!("ae_ends_with(AE_VIEW({hay_text}), AE_VIEW({needle_text}))"),
            };
            out.push_str(&format!("    {}t{temp} = {call};\n", ty.c_temp(ctx)));
            let drop_order = match kind {
                StrBuiltinKind::Find => [needle_owned.as_ref(), hay_owned.as_ref()],
                _ => [hay_owned.as_ref(), needle_owned.as_ref()],
            };
            for owned in drop_order.into_iter().flatten() {
                out.push_str(&format!("    ae_str_release(&{owned});\n"));
            }
            format!("t{temp}")
        }
        TempExpr::StrConcat { lhs, rhs, line, col } => {
            render_str_concat(lhs, rhs, None, out, next, temps, *line, *col)
        }
        TempExpr::StrCatLitBuf { lit, lit_left, value, from, line, col } => {
            render_str_cat_lit_buf(lit, *lit_left, value, *from, None, out, next, temps, *line, *col)
        }
        TempExpr::Not { value } => {
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    bool t{temp} = !{};\n", mir_value_text(value, temps)));
            format!("t{temp}")
        }
        // A scalar conversion, rendered exactly like the tree emitter's
        // `emit_scalar_cast_expr`: float narrowing/widening is a plain C cast,
        // float to int truncates through the trapping helper, and `u32 as char`
        // validates through `ae_u32_to_char`.
        TempExpr::ScalarCast { from, to, value, line, col } => {
            let text = mir_value_text(value, temps);
            let temp = *next;
            *next += 1;
            let stmt = match (from, to) {
                (Type::Int(_), Type::Float(FloatTy::F64)) => {
                    format!("    double t{temp} = (double)({text});\n")
                }
                (Type::Int(_), Type::Float(FloatTy::F32)) => {
                    format!("    float t{temp} = (float)({text});\n")
                }
                (Type::Float(FloatTy::F64), Type::Float(FloatTy::F32)) => {
                    format!("    float t{temp} = (float)({text});\n")
                }
                (Type::Float(FloatTy::F32), Type::Float(FloatTy::F64)) => {
                    format!("    double t{temp} = (double)({text});\n")
                }
                (Type::Float(FloatTy::F64), Type::Int(width)) => format!(
                    "    {}t{temp} = ae_f64_to_{}_trunc({text}, {line}, {col});\n",
                    to.c_temp(ctx),
                    width.name()
                ),
                (Type::Float(FloatTy::F32), Type::Int(width)) => format!(
                    "    {}t{temp} = ae_f32_to_{}_trunc({text}, {line}, {col});\n",
                    to.c_temp(ctx),
                    width.name()
                ),
                (Type::Int(IntTy::U32), Type::Char) => format!(
                    "    uint32_t t{temp} = ae_u32_to_char({text}, {line}, {col});\n"
                ),
                _ => format!(
                    "    {}t{temp} = ({}) ({text});\n",
                    to.c_temp(ctx),
                    to.c_temp(ctx).trim_end()
                ),
            };
            out.push_str(&stmt);
            format!("t{temp}")
        }
        // `to_string` / bool-to-string / float-to-string: an owned string
        // temporary rendered exactly like the tree emitter's per-type helper.
        TempExpr::ToString { from, value, line, col } => {
            let text = mir_value_text(value, temps);
            let call = match from {
                Type::Bool => format!("ae_to_string_bool((int64_t)({text}), {line}, {col})"),
                Type::Float(FloatTy::F32) => {
                    format!("ae_f64_to_string((double)({text}), {line}, {col})")
                }
                Type::Float(FloatTy::F64) => format!("ae_f64_to_string({text}, {line}, {col})"),
                Type::Int(IntTy::U64 | IntTy::Usize) => {
                    format!("ae_to_string_u64((uint64_t)({text}), {line}, {col})")
                }
                Type::Char => format!("ae_to_string_char({text}, {line}, {col})"),
                _ => format!("ae_to_string({text}, {line}, {col})"),
            };
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{temp} = {call};\n"));
            format!("t{temp}")
        }
        // `trim(s)`: probe the owned string (or skip for a view), then the
        // tree emitter's `ae_trim` helper.
        TempExpr::Trim { src, base_view, probe_line, probe_col, line, col } => {
            if !*base_view {
                out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            }
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{temp} = ae_trim(AE_VIEW(v{src}), {line}, {col});\n"));
            format!("t{temp}")
        }
        TempExpr::Negate { ty, value, line, col } => {
            let text = mir_value_text(value, temps);
            let expr = match ty {
                Type::Float(_) => format!("-({text})"),
                Type::Int(IntTy::I64) => format!("ae_neg({text}, {line}, {col})"),
                Type::Int(width) if width.signed() => format!("ae_neg_{}({text}, {line}, {col})", width.name()),
                other => unreachable!("negation of unsupported type {other:?}"),
            };
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {expr};\n", ty.c_temp(ctx)));
            format!("t{temp}")
        }
        TempExpr::Length { src, base_ty, probe_line, probe_col, line, col } => {
            emit_length(*src, *base_ty, *probe_line, *probe_col, *line, *col, out, next, ctx);
            format!("t{}", *next - 1)
        }
        // `len` over an alias an earlier step produced: the alias text is
        // measured inline, with no moved probe and no extra declaration.
        TempExpr::AliasLength { src, line, col } => {
            let alias = temps
                .get(src)
                .cloned()
                .expect("an alias step must be emitted before its length");
            let temp = *next;
            *next += 1;
            out.push_str(&format!(
                "    int64_t t{temp} = ae_str_len(AE_VIEW({alias}), {line}, {col});\n"
            ));
            format!("t{temp}")
        }
        TempExpr::Bytes { src, elem, base_view, probe_line, probe_col, line, col } => {
            if !*base_view {
                out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            }
            let family = c_output::vector_family(ctx, *elem);
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {family} t{temp} = ae_bytes(AE_VIEW(v{src}), {line}, {col});\n"));
            format!("t{temp}")
        }
        // `bytes` over an alias an earlier step produced: measure inline.
        TempExpr::BytesAlias { src, elem, line, col } => {
            let alias = temps
                .get(src)
                .cloned()
                .expect("an alias step must be emitted before its bytes read");
            let family = c_output::vector_family(ctx, *elem);
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {family} t{temp} = ae_bytes(AE_VIEW({alias}), {line}, {col});\n"));
            format!("t{temp}")
        }
        // `slice(alias, ...)`: slice an alias a step produced, no probe.
        TempExpr::StringSliceAlias { src, start, end, line, col } => {
            let alias = temps
                .get(src)
                .cloned()
                .expect("an alias step must be emitted before its slice");
            let temp = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{temp} = ae_str_slice(AE_VIEW({alias}), {}, {}, {line}, {col});\n",
                mir_value_text(start, temps),
                mir_value_text(end, temps)
            ));
            format!("t{temp}")
        }
        TempExpr::StringSlice { src, base_view, probe_line, probe_col, start, end, line, col } => {
            if !*base_view {
                out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            }
            let temp = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{temp} = ae_str_slice(AE_VIEW(v{src}), {}, {}, {line}, {col});\n",
                mir_value_text(start, temps),
                mir_value_text(end, temps)
            ));
            format!("t{temp}")
        }
    }
    .to_owned()
}
