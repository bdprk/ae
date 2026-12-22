//! The C backend over the MIR block graph (M2.3).
//!
//! The structured statement tree is emitted as `if`/`while` blocks by
//! `codegen`; this module emits the same program as the MIR's basic blocks:
//! each block becomes a C label, statements stay in their original order, and
//! the terminator becomes an explicit `goto`, `if (...) goto ...; else ...`,
//! `return`, or `ae_exit`. Nothing about ownership changes: the
//! statements carry the same releases, moves, and runtime backstops the tree
//! emitter consumes, so the runtime behavior is identical by construction.
//!
//! Token iteration resets its cursor before entering the loop. The head
//! advances the cursor and binds the next view before selecting an edge.

use super::*;
use std::collections::HashMap;
use super::cfg::CfgTerminator;
use super::mir::{AssertCond, BlockEmission, CallArg, CallCallee, FieldValue, MirBlock, MirFunction, MirStmt, MirValue, PreparedMir, StrOperand, TempExpr, VecElem};

// The MIR path is the default; `AE_CODEGEN=tree` forces the structured
// tree emitter for the whole program, which is how the differential tests
// compare the two backends and how a regression can be rolled back without a
// rebuild of the decision logic.
pub(super) fn enabled() -> bool {
    !matches!(std::env::var("AE_CODEGEN").as_deref(), Ok("tree"))
}

// Emit one function body as labelled blocks. The caller owns the signature and
// the trailing backstops; this writes everything between them.
pub(super) fn emit_function_body(prepared: &PreparedMir, out: &mut String, ctx: &codegen::CodegenCtx<'_>) {
    let mir = prepared.body();
    let mut next = 0usize;
    let mut needs_tail = false;
    for (block, emission) in prepared.blocks() {
        out.push_str(&format!("  block_{}: ;\n", block.id));
        emit_block(mir, block, emission, out, &mut next, &mut needs_tail, ctx);
    }
    // `main`'s pending tail is not necessarily the last block created — a
    // loop's exit block is created while the loop lowers, but any arm or join
    // block can come after it in the vector. Fallthrough in C goes to the
    // next label in *emission* order, so the implicit exit must be an
    // explicit jump to a label placed just before the caller's flush-and-
    // return, not a reliance on block order.
    if needs_tail {
        out.push_str("  block_tail: ;\n");
    }
}

// The C spelling of a scalar value extracted into a MIR effect. It matches
// the structured-tree expression emitter for the same literal, local copy or
// previously computed temporary.
fn mir_value_text(value: &MirValue, temps: &HashMap<usize, String>) -> String {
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
fn field_read_member(root: usize, path: &[(String, Type)], base_ty: Type) -> String {
    let path_text = path.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(".");
    if matches!(base_ty, Type::StructRef(_) | Type::StructMut(_)) {
        format!("(*v{root}).{path_text}")
    } else {
        format!("v{root}.{path_text}")
    }
}

// The scalar type a rendered MirValue carries, for operand-type-dependent
// binary spellings (checked helpers, float operators, width suffixes).
fn mir_value_type(value: &MirValue) -> Type {
    match value {
        MirValue::Int(_) => Type::Int(IntTy::I64),
        MirValue::Bool(_) => Type::Bool,
        MirValue::Char(_) => Type::Char,
        MirValue::Float(_) => Type::Float(FloatTy::F64),
        MirValue::Local(_, ty) | MirValue::Temp(_, ty) => *ty,
    }
}

fn mir_call_name(callee: &CallCallee, ctx: &codegen::CodegenCtx<'_>) -> String {
    match callee {
        CallCallee::Function(fn_id) => ctx.extern_name(*fn_id).unwrap_or_else(|| format!("ae_fn_{fn_id}")),
        CallCallee::Closure(slot) => format!("v{slot}"),
    }
}

// The moved-container probe matches the tree emitter's variable read: owned
// strings/vectors/maps check their sentinel, a vector borrow checks through
// the pointer. The call writes `int64_t t{next}` and advances `next`.
fn emit_length(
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
        Type::MapOf(_) => Some((format!("!v{src}.slots"), "use of moved map")),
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
fn aggregate_fields_text(
    fields: &[FieldValue],
    out: &mut String,
    next: &mut usize,
    temps: &HashMap<usize, String>,
) -> (Vec<String>, Vec<usize>) {
    let mut parts = Vec::with_capacity(fields.len());
    let mut forfeits = Vec::new();
    for field in fields {
        match field {
            FieldValue::Unit => parts.push("0".to_owned()),
            FieldValue::Value(value) => parts.push(mir_value_text(value, temps)),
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
fn call_arguments_text(
    args: &[CallArg],
    out: &mut String,
    next: &mut usize,
    temps: &HashMap<usize, String>,
    ctx: &codegen::CodegenCtx<'_>,
) -> (String, Vec<usize>) {
    let mut forfeits = Vec::new();
    let mut parts = Vec::with_capacity(args.len());
    for arg in args {
        let text = match arg {
            CallArg::Value(value) => mir_value_text(value, temps),
            CallArg::Borrow { slot, take_address } => {
                if *take_address { format!("&v{slot}") } else { format!("v{slot}") }
            }
            CallArg::FnPtr(id) => ctx.exposure_name(*id).unwrap_or_else(|| format!("ae_fn_{id}")),
            CallArg::MovedString { id, probe_line, probe_col } => {
                out.push_str(&format!("    if (!v{id}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
                let temp = *next;
                *next += 1;
                out.push_str(&format!("    ae_string t{temp} = v{id};\n"));
                forfeits.push(*id);
                format!("t{temp}")
            }
        };
        parts.push(text);
    }
    (parts.join(", "), forfeits)
}

// Emit one temporary computation and return its C spelling. `Copy` aliases an
// existing value and writes no statement; every other expression writes a C
// temporary and returns its name.
fn emit_temp_expr(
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
        TempExpr::Call { ty, callee, args } => {
            let name = mir_call_name(callee, ctx);
            let (arguments, forfeits) = call_arguments_text(args, out, next, temps, ctx);
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {name}({arguments});\n", ty.c_temp(ctx)));
            for slot in forfeits {
                out.push_str(&format!("    ae_str_forfeit(&v{slot});\n"));
            }
            format!("t{temp}")
        }
        TempExpr::StringView { src, probe_line, probe_col } => {
            out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            format!("AE_VIEW(v{src})")
        }
        TempExpr::Not { value } => {
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    bool t{temp} = !{};\n", mir_value_text(value, temps)));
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
        TempExpr::Bytes { src, elem, probe_line, probe_col, line, col } => {
            out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            let family = c_output::vector_family(ctx, *elem);
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {family} t{temp} = ae_bytes(AE_VIEW(v{src}), {line}, {col});\n"));
            format!("t{temp}")
        }
        TempExpr::StringSlice { src, probe_line, probe_col, start, end, line, col } => {
            out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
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

// Emit one effect. Chain steps register their C temporary under the MIR temp
// id they compute; the statement's final effect reads those names.
fn emit_effect(
    effect: &MirStmt,
    out: &mut String,
    next: &mut usize,
    ctx: &codegen::CodegenCtx<'_>,
    temps: &mut HashMap<usize, String>,
) {
    match effect {
        MirStmt::Seq(items) => {
            for item in items {
                emit_effect(item, out, next, ctx, temps);
            }
        }
        MirStmt::Step { temp, expr, .. } => {
            let text = emit_temp_expr(expr, out, next, ctx, temps);
            temps.insert(*temp, text);
        }
        MirStmt::PrintInt(n) => out.push_str(&format!("    ae_print_i64(INT64_C({n}));\n")),
        MirStmt::PrintBool(b) => out.push_str(&format!("    ae_print_bool({b});\n")),
        MirStmt::PrintChar(c) => out.push_str(&format!("    ae_print_char(UINT32_C({}));\n", *c as u32)),
        MirStmt::PrintText(text) => codegen::emit_print_text(text, out),
        MirStmt::PrintScalar { ty, value } => {
            let text = mir_value_text(value, temps);
            let call = match ty {
                Type::Bool => format!("ae_print_bool({text})"),
                Type::Float(FloatTy::F64) => format!("ae_f64_print({text})"),
                Type::Float(FloatTy::F32) => format!("ae_f64_print((double)({text}))"),
                Type::Char => format!("ae_print_char({text})"),
                Type::Int(IntTy::U64 | IntTy::Usize) => format!("ae_print_u64((uint64_t)({text}))"),
                _ => format!("ae_print_i64({text})"),
            };
            out.push_str(&format!("    {call};\n"));
        }
        MirStmt::Declare { id, ty, value } => {
            out.push_str(&format!("    {}v{id} = {};\n", ty.c_temp(ctx), mir_value_text(value, temps)));
        }
        MirStmt::Assign { id, value } => {
            out.push_str(&format!("    v{id} = {};\n", mir_value_text(value, temps)));
        }
        MirStmt::DeclareStr { id, text, line, col } => {
            let t = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{t} = ae_str_from(\"{text}\", {line}, {col});\n"));
            out.push_str(&format!("    ae_string v{id} = t{t};\n"));
        }
        MirStmt::AssignStr { id, text, line, col, release_old } => {
            let t = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{t} = ae_str_from(\"{text}\", {line}, {col});\n"));
            if *release_old {
                codegen::release_var(out, *id, Type::String, ctx);
            }
            out.push_str(&format!("    v{id} = t{t};\n"));
        }
        MirStmt::Releases(slots) => {
            for &(id, ty) in slots {
                codegen::release_var(out, id, ty, ctx);
            }
        }
        MirStmt::PushScalar { id, elem_ty, value, line, col } => {
            out.push_str(&format!("    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
            let tmp = *next;
            *next += 1;
            let c_elem = c_output::c_type_field(*elem_ty, ctx);
            out.push_str(&format!("    {c_elem} t{tmp} = {};\n", mir_value_text(value, temps)));
            out.push_str(&format!("    ae_gvec_push(&v{id}, &t{tmp}, {line}, {col});\n"));
        }
        MirStmt::PushStr { id, text, text_line, text_col, line, col } => {
            out.push_str(&format!("    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
            let t = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{t} = ae_str_from(\"{text}\", {text_line}, {text_col});\n"));
            out.push_str(&format!("    ae_strvec_push(&v{id}, t{t}, {line}, {col});\n"));
        }
        MirStmt::PushStrMove { id, src, probe_line, probe_col, line, col } => {
            out.push_str(&format!("    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
            out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            let t = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{t} = v{src};\n"));
            out.push_str(&format!("    ae_strvec_push(&v{id}, t{t}, {line}, {col});\n"));
            out.push_str(&format!("    ae_str_forfeit(&v{src});\n"));
        }
        MirStmt::VecPop { id, elem_ty, line, col } => {
            out.push_str(&format!("    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
            let callee = if *elem_ty == Type::String { "ae_strvec_pop" } else { "ae_gvec_pop" };
            out.push_str(&format!("    {callee}(&v{id}, {line}, {col});\n"));
        }
        MirStmt::FieldStoreScalar { id, path, base_ty, fty, value } => {
            let member = codegen::field_member(*id, path, *base_ty);
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {};\n", fty.c_temp(ctx), mir_value_text(value, temps)));
            out.push_str(&format!("    {member} = t{temp};\n"));
        }
        MirStmt::FieldStoreStr { id, path, base_ty, text, line, col } => {
            let member = codegen::field_member(*id, path, *base_ty);
            let literal = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{literal} = ae_str_from(\"{text}\", {line}, {col});\n"));
            let snapshot = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{snapshot} = t{literal};\n"));
            out.push_str(&format!("    ae_str_release(&{member});\n"));
            out.push_str(&format!("    {member} = t{snapshot};\n"));
        }
        MirStmt::FieldStoreExpr { id, path, base_ty, fty, expr } => {
            let member = codegen::field_member(*id, path, *base_ty);
            let value = emit_temp_expr(expr, out, next, ctx, temps);
            let snapshot = *next;
            *next += 1;
            out.push_str(&format!("    {}t{snapshot} = {value};\n", fty.c_temp(ctx)));
            out.push_str(&format!("    {member} = t{snapshot};\n"));
        }
        MirStmt::FieldRead { id, declare, ty, root, base_ty, path } => {
            let member = field_read_member(*root, path, *base_ty);
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {member};\n", ty.c_temp(ctx)));
            if *declare {
                out.push_str(&format!("    {}v{id} = t{temp};\n", ty.c_temp(ctx)));
            } else {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
        }
        MirStmt::Binary { id, declare, ty, lhs, op, rhs, line, col } => {
            let operand_ty = mir_value_type(lhs);
            let expr = codegen::binary_op_text(op, operand_ty, &mir_value_text(lhs, temps), &mir_value_text(rhs, temps), *line, *col);
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {expr};\n", ty.c_temp(ctx)));
            if *declare {
                out.push_str(&format!("    {}v{id} = t{temp};\n", ty.c_temp(ctx)));
            } else {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
        }
        MirStmt::Call { id, declare, ty, callee, args } => {
            let name = mir_call_name(callee, ctx);
            let (arguments, forfeits) = call_arguments_text(args, out, next, temps, ctx);
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {name}({arguments});\n", ty.c_temp(ctx)));
            for slot in forfeits {
                out.push_str(&format!("    ae_str_forfeit(&v{slot});\n"));
            }
            if *declare {
                out.push_str(&format!("    {}v{id} = t{temp};\n", ty.c_temp(ctx)));
            } else {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
        }
        MirStmt::StrConcat { id, declare, release_old, lhs, rhs, line, col } => {
            // The result temporary is allocated before the operands, matching
            // the tree emitter's numbering.
            let result = *next;
            *next += 1;
            let mut owned_moved: Vec<usize> = Vec::new();
            let mut operand_text = |operand: &StrOperand, out: &mut String, next: &mut usize| -> String {
                match operand {
                    StrOperand::Lit(text) => format!("\"{text}\""),
                    StrOperand::View(slot) => {
                        format!("ae_str_copy_view(AE_VIEW(v{slot}), {line}, {col})")
                    }
                    StrOperand::Owned { id: slot, probe_line, probe_col } => {
                        out.push_str(&format!(
                            "    if (!v{slot}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"
                        ));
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
                    let right_text = operand_text(right, out, next);
                    format!("ae_str_cat_lit_left(\"{left}\", {right_text}, {line}, {col})")
                }
                (left, StrOperand::Lit(right)) => {
                    let left_text = operand_text(left, out, next);
                    format!("ae_str_cat_lit_right({left_text}, \"{right}\", {line}, {col})")
                }
                (left, right) => {
                    let left_text = operand_text(left, out, next);
                    let right_text = operand_text(right, out, next);
                    format!("ae_str_cat({left_text}, {right_text}, {line}, {col})")
                }
            };
            out.push_str(&format!("    ae_string t{result} = {cat};\n"));
            for slot in owned_moved {
                out.push_str(&format!("    ae_str_forfeit(&v{slot});\n"));
            }
            if !declare && *release_old {
                codegen::release_var(out, *id, Type::String, ctx);
            }
            if *declare {
                out.push_str(&format!("    ae_string v{id} = t{result};\n"));
            } else {
                out.push_str(&format!("    v{id} = t{result};\n"));
            }
        }
        MirStmt::VecLit { id, declare, release_old, ty, elem_ty, line, col, elements } => {
            if *elem_ty == Type::String {
                let temp = *next;
                *next += 1;
                out.push_str(&format!("    ae_strvec t{temp} = ae_strvec_new({line}, {col});\n"));
                for element in elements {
                    let VecElem::Str(text, text_line, text_col) = element else {
                        unreachable!("a string vector literal holds string literals only");
                    };
                    let e = *next;
                    *next += 1;
                    out.push_str(&format!("    ae_string t{e} = ae_str_from(\"{text}\", {text_line}, {text_col});\n"));
                    out.push_str(&format!("    ae_strvec_push(&t{temp}, t{e}, {line}, {col});\n"));
                }
                if !declare && *release_old {
                    codegen::release_var(out, *id, *ty, ctx);
                }
                if *declare {
                    out.push_str(&format!("    {}v{id} = t{temp};\n", ty.c_temp(ctx)));
                } else {
                    out.push_str(&format!("    v{id} = t{temp};\n"));
                }
            } else {
                let c_elem = c_output::c_type_field(*elem_ty, ctx);
                let temp = *next;
                *next += 1;
                out.push_str(&format!(
                    "    ae_gvec t{temp} = ae_gvec_new((int64_t)sizeof({c_elem}), NULL, {line}, {col});\n"
                ));
                for element in elements {
                    let VecElem::Value(value) = element else {
                        unreachable!("a scalar vector literal holds scalar values only");
                    };
                    let e = *next;
                    *next += 1;
                    out.push_str(&format!("    {c_elem} t{e} = {};\n", mir_value_text(value, temps)));
                    out.push_str(&format!("    ae_gvec_push(&t{temp}, &t{e}, {line}, {col});\n"));
                }
                if !declare && *release_old {
                    codegen::release_var(out, *id, *ty, ctx);
                }
                if *declare {
                    out.push_str(&format!("    {}v{id} = t{temp};\n", ty.c_temp(ctx)));
                } else {
                    out.push_str(&format!("    v{id} = t{temp};\n"));
                }
            }
        }
        MirStmt::StructLit { id, declare, release_old, ty, sid, fields } => {
            let (parts, forfeits) = aggregate_fields_text(fields, out, next, temps);
            let init = if parts.is_empty() { "0".to_owned() } else { parts.join(", ") };
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {{ {init} }};\n", ty.c_temp(ctx)));
            out.push_str(&format!("    AE_T{sid}_ACTIVATE(t{temp});\n"));
            for slot in forfeits {
                out.push_str(&format!("    ae_str_forfeit(&v{slot});\n"));
            }
            if !declare && *release_old {
                codegen::release_var(out, *id, *ty, ctx);
            }
            if *declare {
                out.push_str(&format!("    {}v{id} = t{temp};\n", ty.c_temp(ctx)));
            } else {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
        }
        MirStmt::EnumLit { id, declare, release_old, ty, eid, vidx, fields } => {
            let (parts, forfeits) = aggregate_fields_text(fields, out, next, temps);
            let payload = if parts.is_empty() {
                "{ 0 }".to_owned()
            } else {
                format!("{{ .v{vidx} = {{ {} }} }}", parts.join(", "))
            };
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {}t{temp} = {{ AE_E{eid}_{vidx}, {payload} }};\n", ty.c_temp(ctx)));
            for slot in forfeits {
                out.push_str(&format!("    ae_str_forfeit(&v{slot});\n"));
            }
            if !declare && *release_old {
                codegen::release_var(out, *id, *ty, ctx);
            }
            if *declare {
                out.push_str(&format!("    {}v{id} = t{temp};\n", ty.c_temp(ctx)));
            } else {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
        }
        MirStmt::Negate { id, declare, ty, value, line, col } => {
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
            if *declare {
                out.push_str(&format!("    {}v{id} = t{temp};\n", ty.c_temp(ctx)));
            } else {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
        }
        MirStmt::Bytes { id, declare, release_old, src, elem, probe_line, probe_col, line, col } => {
            let family = c_output::vector_family(ctx, *elem);
            out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    {family} t{temp} = ae_bytes(AE_VIEW(v{src}), {line}, {col});\n"));
            if *release_old {
                out.push_str(&format!("    {family}_release(&v{id});\n"));
            }
            if *declare {
                out.push_str(&format!("    {family} v{id} = t{temp};\n"));
            } else {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
        }
        MirStmt::Length { id, declare, src, base_ty, probe_line, probe_col, line, col } => {
            emit_length(*src, *base_ty, *probe_line, *probe_col, *line, *col, out, next, ctx);
            let temp = *next - 1;
            if *declare {
                out.push_str(&format!("    int64_t v{id} = t{temp};\n"));
            } else {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
        }
        MirStmt::StringSlice { id, declare, release_old, src, probe_line, probe_col, start, end, line, col } => {
            out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            let temp = *next;
            *next += 1;
            out.push_str(&format!(
                "    ae_string t{temp} = ae_str_slice(AE_VIEW(v{src}), {}, {}, {line}, {col});\n",
                mir_value_text(start, temps),
                mir_value_text(end, temps)
            ));
            if *release_old {
                out.push_str(&format!("    ae_str_release(&v{id});\n"));
            }
            if *declare {
                out.push_str(&format!("    ae_string v{id} = t{temp};\n"));
            } else {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
        }
        MirStmt::BindPayload { id, subject, path, ty } => {
            codegen::emit_payload_binding(out, *id, *subject, path, *ty, ctx);
        }
        MirStmt::Assert { value, line, col } => {
            let cond = match value {
                AssertCond::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
                AssertCond::Local(id) => format!("v{id}"),
                AssertCond::Temp(id) => temps
                    .get(id)
                    .cloned()
                    .expect("an assert step must be emitted before the assertion"),
            };
            out.push_str(&format!("    if (!({cond})) ae_fail(\"assertion failed\", {line}, {col});\n"));
        }
        MirStmt::ResetTokens { cursor, iteration } => out.push_str(&format!(
            "    ae_tokens v{iteration} = v{cursor};\n    ae_tokens_reset(&v{iteration});\n"
        )),
        MirStmt::AdvanceTokens { cursor, element, advanced } => out.push_str(&format!(
            "    ae_strview v{element};\n    bool v{advanced} = ae_tokens_next(&v{cursor}, &v{element});\n"
        )),
    }
}

pub(super) fn emit_block_statements(
    block: &MirBlock,
    emission: &BlockEmission,
    out: &mut String,
    next: &mut usize,
    ctx: &codegen::CodegenCtx<'_>,
) {
    let mut temps: HashMap<usize, String> = HashMap::new();
    let mut start = 0;
    for (end, effect) in &emission.effects {
        emit_statements(&block.statements[start..*end], out, next, ctx);
        emit_effect(effect, out, next, ctx, &mut temps);
        start = *end;
    }
    emit_statements(&block.statements[start..], out, next, ctx);
}

fn emit_block(function: &MirFunction, block: &MirBlock, emission: &BlockEmission, out: &mut String, next: &mut usize, needs_tail: &mut bool, ctx: &codegen::CodegenCtx<'_>) {
    emit_block_statements(block, emission, out, next, ctx);
    let frees = &emission.deferred;
    match &block.terminator {
        CfgTerminator::Goto(target) => out.push_str(&format!("    goto block_{target};\n")),
        CfgTerminator::Branch(condition, yes, no) => {
            // The condition keeps its source form: emitting it once, here,
            // preserves short-circuit evaluation and any call it contains.
            let cond = emit_expr(condition, out, next, false, ctx);
            out.push_str(&format!("    if ({}) goto block_{yes}; else goto block_{no};\n", cond.text));
        }
        CfgTerminator::Return(expr) => {
            let result = codegen::emit_value_before_cleanup(expr, frees, out, next, true, ctx);
            if result.is_empty() {
                out.push_str("    return;\n");
            } else {
                out.push_str(&format!("    return {result};\n"));
            }
        }
        CfgTerminator::Exit(code) => {
            let result = codegen::emit_value_before_cleanup(code, frees, out, next, false, ctx);
            out.push_str(&format!("    ae_exit({result});\n"));
        }
        // Enum dispatch: one arm block per variant, in variant order, so each
        // case maps onto the layout's 0-based tag constants. A `match` is
        // exhaustive, so every variant has a target and no default is
        // needed; the arm bodies are other blocks, so the switch contains
        // only gotos and nothing inside it can `break` an enclosing loop.
        CfgTerminator::Switch(subject, path, eid, targets, default) => {
            let mut place = format!("v{subject}");
            for (v, f) in path {
                place.push_str(&format!(".u.v{v}.p{f}"));
            }
            out.push_str(&format!("    switch ({place}.tag) {{\n"));
            for (variant, target) in targets {
                out.push_str(&format!("    case AE_E{eid}_{variant}: goto block_{target};\n"));
            }
            if let Some(default_block) = default {
                out.push_str(&format!("    default: goto block_{default_block};\n"));
            }
            out.push_str("    }\n");
        }
        // `main`'s implicit exit jumps to the tail label; any other function
        // reaching its tail failed to return a value.
        CfgTerminator::Unreachable => {
            if function.is_main {
                out.push_str("    goto block_tail;\n");
                *needs_tail = true;
            } else {
                out.push_str("    ae_fail(\"function exited without return\", 0, 0);\n");
            }
        }
    }
}
