//! One `MirStmt` effect to C statements, reading the temporaries its chain
//! steps registered.
use super::*;
use super::values::*;
use super::super::mir::{AssertCond, MirStmt, MirValue, StrOperand, VecElem};
use super::super::{codegen, c_output, Type, IntTy, FloatTy};
use std::collections::HashMap;

// Emit one effect. Chain steps register their C temporary under the MIR temp
// id they compute; the statement's final effect reads those names.
pub(super) fn emit_effect(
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
        // Reserve the next C temporary number under a temp id, writing no
        // statement; a following effect reads the name back from `temps`.
        MirStmt::ReserveTemp { temp } => {
            let id = *next;
            *next += 1;
            temps.insert(*temp, format!("t{id}"));
        }
        MirStmt::PrintInt(n) => out.push_str(&format!("    ae_print_i64(INT64_C({n}));\n")),
        MirStmt::PrintBool(b) => out.push_str(&format!("    ae_print_bool({b});\n")),
        MirStmt::PrintChar(c) => out.push_str(&format!("    ae_print_char(UINT32_C({}));\n", *c as u32)),
        MirStmt::PrintText(text) => codegen::emit_print_text(text, out),
        MirStmt::PrintStr { operand } => {
            let (text, owned) = render_str_read_operand(operand, out, next, temps);
            let pv = *next;
            *next += 1;
            out.push_str(&format!("    ae_strview t{pv} = AE_VIEW({text});\n"));
            out.push_str(&format!("    ae_print_view(t{pv});\n"));
            if let Some(buffer) = owned {
                out.push_str(&format!("    ae_str_release(&{buffer});\n"));
            }
        }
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
        MirStmt::PushFieldScalar { id, path, base_ty, elem_ty, value, line, col } => {
            let member = codegen::field_member(*id, path, *base_ty);
            out.push_str(&format!("    if (!({member}).data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
            let c_elem = c_output::c_type_field(*elem_ty, ctx);
            let t = *next;
            *next += 1;
            out.push_str(&format!("    {c_elem} t{t} = {};\n", mir_value_text(value, temps)));
            out.push_str(&format!("    ae_gvec_push(&({member}), &t{t}, {line}, {col});\n"));
        }
        MirStmt::PushFieldStr { id, path, base_ty, text, text_line, text_col, line, col } => {
            let member = codegen::field_member(*id, path, *base_ty);
            out.push_str(&format!("    if (!({member}).data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
            let t = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{t} = ae_str_from(\"{text}\", {text_line}, {text_col});\n"));
            out.push_str(&format!("    ae_strvec_push(&({member}), t{t}, {line}, {col});\n"));
        }
        MirStmt::PushFieldStrMove { id, path, base_ty, src, probe_line, probe_col, line, col } => {
            let member = codegen::field_member(*id, path, *base_ty);
            out.push_str(&format!("    if (!({member}).data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
            out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            let t = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{t} = v{src};\n"));
            out.push_str(&format!("    ae_strvec_push(&({member}), t{t}, {line}, {col});\n"));
            out.push_str(&format!("    ae_str_forfeit(&v{src});\n"));
        }
        MirStmt::PushFieldStrView { id, path, base_ty, src, line, col } => {
            let member = codegen::field_member(*id, path, *base_ty);
            out.push_str(&format!("    if (!({member}).data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
            out.push_str(&format!("    ae_strvec_push(&({member}), ae_str_copy_view(AE_VIEW(v{src}), {line}, {col}), {line}, {col});\n"));
        }
        MirStmt::PushGvecGuard { id, line, col } => {
            out.push_str(&format!("    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
        }
        MirStmt::PushGvecOwned { id, elem_ty, value, line, col } => {
            let c_elem = c_output::c_type_field(*elem_ty, ctx);
            match value {
                MirValue::Local(src, _) => {
                    let snapshot = *next;
                    *next += 1;
                    out.push_str(&format!("    {c_elem} t{snapshot} = v{src};\n"));
                    let moved = *next;
                    *next += 1;
                    out.push_str(&format!("    {c_elem} t{moved} = t{snapshot};\n"));
                    out.push_str(&format!("    ae_gvec_push(&v{id}, &t{moved}, {line}, {col});\n"));
                    if crate::frontend::is_owned_type(*elem_ty, ctx.structs, ctx.enums) {
                        codegen::null_moves(out, &[(*src, *elem_ty)], ctx);
                    }
                }
                MirValue::Temp(_, _) => {
                    let text = mir_value_text(value, temps);
                    let snapshot = *next;
                    *next += 1;
                    out.push_str(&format!("    {c_elem} t{snapshot} = {text};\n"));
                    out.push_str(&format!("    ae_gvec_push(&v{id}, &t{snapshot}, {line}, {col});\n"));
                }
                _ => unreachable!("PushGvecOwned only covers struct temporaries and locals"),
            }
        }
        MirStmt::PushStrGuard { id, line, col } => {
            out.push_str(&format!("    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
        }
        MirStmt::PushStrTemp { id, value, line, col } => {
            out.push_str(&format!("    ae_strvec_push(&v{id}, {}, {line}, {col});\n", mir_value_text(value, temps)));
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
        MirStmt::FieldStoreMovedString { id, path, base_ty, src, probe_line, probe_col } => {
            let member = codegen::field_member(*id, path, *base_ty);
            out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            let moved = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{moved} = v{src};\n"));
            let snapshot = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{snapshot} = t{moved};\n"));
            out.push_str(&format!("    ae_str_release(&{member});\n"));
            out.push_str(&format!("    {member} = t{snapshot};\n"));
            out.push_str(&format!("    ae_str_forfeit(&v{src});\n"));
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
        MirStmt::FieldStoreStrTemp { id, path, base_ty, value } => {
            let member = codegen::field_member(*id, path, *base_ty);
            let text = mir_value_text(value, temps);
            let snapshot = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{snapshot} = {text};\n"));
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
        MirStmt::Call { id, declare, ty, callee, args, view_releases } => {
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
            if *declare {
                out.push_str(&format!("    {}v{id} = t{temp};\n", ty.c_temp(ctx)));
            } else {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
        }
        MirStmt::CallUnit { callee, args, view_releases } => {
            let name = mir_call_name(callee, ctx);
            let (arguments, forfeits) = call_arguments_text(args, out, next, temps, ctx);
            out.push_str(&format!("    {name}({arguments});\n"));
            for src in view_releases {
                let buffer = temps.get(src).cloned().expect("an owned view temporary must be emitted before its release");
                let name = buffer.strip_prefix("AE_VIEW(").and_then(|s| s.strip_suffix(')')).unwrap_or(&buffer);
                out.push_str(&format!("    ae_str_release(&{name});\n"));
            }
            codegen::null_moves(out, &forfeits, ctx);
        }
        MirStmt::StrConcat { id, declare, release_old, lhs, rhs, result_id, line, col } => {
            // The result temporary is allocated before the operands, matching
            // the tree emitter's numbering. When an owned operand required a
            // `ReserveTemp` step, its name is already in `temps`.
            let result = match result_id {
                Some(rid) => temps
                    .get(rid)
                    .cloned()
                    .expect("a reserved concatenation result must precede the concatenation"),
                None => {
                    let id = *next;
                    *next += 1;
                    format!("t{id}")
                }
            };
            let mut owned_moved: Vec<usize> = Vec::new();
            let mut operand_text = |operand: &StrOperand,
                                   out: &mut String,
                                   next: &mut usize,
                                   temps: &HashMap<usize, String>|
             -> String {
                match operand {
                    StrOperand::Lit(text) => format!("\"{text}\""),
                    StrOperand::View(slot) => {
                        format!("ae_str_copy_view(AE_VIEW(v{slot}), {line}, {col})")
                    }
                    // A string field is borrowed: copy the owner's bytes into
                    // the concatenation instead of moving them.
                    StrOperand::FieldView { root, base_ty, path } => {
                        let member = field_read_member(*root, path, *base_ty);
                        format!("ae_str_copy_view(AE_VIEW({member}), {line}, {col})")
                    }
                    // An operand read from an earlier chain step that aliased a
                    // borrowed string (a field view): copy the alias inline.
                    StrOperand::TempView(id) => {
                        let alias = temps
                            .get(id)
                            .cloned()
                            .expect("a field-view alias step must be emitted before the concatenation");
                        format!("ae_str_copy_view(AE_VIEW({alias}), {line}, {col})")
                    }
                    // An owned temporary (a call result or a slice) is consumed
                    // by `ae_str_cat` as-is, like the tree emitter.
                    StrOperand::TempOwned(id) => temps
                        .get(id)
                        .cloned()
                        .expect("an owned operand step must be emitted before the concatenation"),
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
                    let right_text = operand_text(right, out, next, temps);
                    format!("ae_str_cat_lit_left(\"{left}\", {right_text}, {line}, {col})")
                }
                (left, StrOperand::Lit(right)) => {
                    let left_text = operand_text(left, out, next, temps);
                    format!("ae_str_cat_lit_right({left_text}, \"{right}\", {line}, {col})")
                }
                (left, right) => {
                    let left_text = operand_text(left, out, next, temps);
                    let right_text = operand_text(right, out, next, temps);
                    format!("ae_str_cat({left_text}, {right_text}, {line}, {col})")
                }
            };
            out.push_str(&format!("    ae_string {result} = {cat};\n"));
            for slot in owned_moved {
                out.push_str(&format!("    ae_str_forfeit(&v{slot});\n"));
            }
            if !declare && *release_old {
                codegen::release_var(out, *id, Type::String, ctx);
            }
            if *declare {
                out.push_str(&format!("    ae_string v{id} = {result};\n"));
            } else {
                out.push_str(&format!("    v{id} = {result};\n"));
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
            let (parts, forfeits) = aggregate_fields_text(fields, out, next, ctx, temps);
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
            let (parts, forfeits) = aggregate_fields_text(fields, out, next, ctx, temps);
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
        MirStmt::Bytes { id, declare, release_old, src, elem, base_view, probe_line, probe_col, line, col } => {
            let family = c_output::vector_family(ctx, *elem);
            if !*base_view {
                out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {probe_line}, {probe_col});\n"));
            }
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
        MirStmt::FieldLength { id, declare, leaf_ty, root, base_ty, path, line, col } => {
            let member = field_read_member(*root, path, *base_ty);
            let call = match leaf_ty {
                Type::Vector(elem) => format!("{}_len({member}, {line}, {col})", c_output::vector_family(ctx, *elem)),
                Type::MapOf(map) => format!("{}_len(&{member}, {line}, {col})", c_output::map_family(ctx, *map)),
                _ => unreachable!("FieldLength only covers vector/map fields"),
            };
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    int64_t t{temp} = {call};\n"));
            if *declare {
                out.push_str(&format!("    int64_t v{id} = t{temp};\n"));
            } else {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
        }
        MirStmt::FieldIndexRead { id, declare, ty, root, base_ty, path, elem_ty, index, index_field, line, col } => {
            let member = field_read_member(*root, path, *base_ty);
            out.push_str(&format!("    if (!({member}).data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
            let idx_text = if let Some((ir, ib, ipath)) = index_field {
                let t = *next;
                *next += 1;
                out.push_str(&format!("    int64_t t{t} = {};\n", field_read_member(*ir, ipath, *ib)));
                format!("t{t}")
            } else {
                mir_value_text(index, temps)
            };
            let text = if *elem_ty == Type::String {
                format!("AE_VIEW((*ae_strvec_get_const(&({member}), {idx_text}, {line}, {col})))")
            } else {
                let c_elem = c_output::c_type_field(*elem_ty, ctx);
                let storage = if c_elem.trim_end().ends_with('*') { format!("{c_elem} const *") } else { format!("const {c_elem} *") };
                format!("(*(({storage})ae_gvec_at(&({member}), {idx_text}, {line}, {col})))")
            };
            if *declare {
                out.push_str(&format!("    {}v{id} = {text};\n", ty.c_temp(ctx)));
            } else {
                out.push_str(&format!("    v{id} = {text};\n"));
            }
        }
        MirStmt::StringSliceLen { id, declare, release_old, src, slice_probe_line, slice_probe_col, len_probe_line, len_probe_col, start, len_line, len_col, slice_line, slice_col } => {
            out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {slice_probe_line}, {slice_probe_col});\n"));
            out.push_str(&format!("    if (!v{src}.ptr) ae_fail(\"use of moved string\", {len_probe_line}, {len_probe_col});\n"));
            let len_temp = *next;
            *next += 1;
            out.push_str(&format!("    int64_t t{len_temp} = ae_str_len(AE_VIEW(v{src}), {len_line}, {len_col});\n"));
            let temp = *next;
            *next += 1;
            out.push_str(&format!("    ae_string t{temp} = ae_str_slice(AE_VIEW(v{src}), {}, t{len_temp}, {slice_line}, {slice_col});\n", mir_value_text(start, temps)));
            if *release_old {
                out.push_str(&format!("    ae_str_release(&v{id});\n"));
            }
            if *declare {
                out.push_str(&format!("    ae_string v{id} = t{temp};\n"));
            } else {
                out.push_str(&format!("    v{id} = t{temp};\n"));
            }
        }
        MirStmt::StringSlice { id, declare, release_old, src, base_view, probe_line, probe_col, start, end, line, col } => {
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
