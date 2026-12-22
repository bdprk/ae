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
use super::cfg::CfgTerminator;
use super::mir::{AssertCond, BlockEmission, CallCallee, MirBlock, MirFunction, MirStmt, MirValue, PreparedMir};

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
// the structured-tree expression emitter for the same literal or local copy.
fn mir_value_text(value: &MirValue) -> String {
    match value {
        MirValue::Int(n) => format!("INT64_C({n})"),
        MirValue::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        MirValue::Char(c) => format!("UINT32_C({})", *c as u32),
        MirValue::Float(x) => codegen::c_float_literal(*x),
        MirValue::Local(id, _) => format!("v{id}"),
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
        MirValue::Local(_, ty) => *ty,
    }
}

pub(super) fn emit_block_statements(
    block: &MirBlock,
    emission: &BlockEmission,
    out: &mut String,
    next: &mut usize,
    ctx: &codegen::CodegenCtx<'_>,
) {
    let mut start = 0;
    for (end, effect) in &emission.effects {
        emit_statements(&block.statements[start..*end], out, next, ctx);
        match effect {
            MirStmt::PrintInt(n) => out.push_str(&format!("    ae_print_i64(INT64_C({n}));\n")),
            MirStmt::PrintBool(b) => out.push_str(&format!("    ae_print_bool({b});\n")),
            MirStmt::PrintChar(c) => out.push_str(&format!("    ae_print_char(UINT32_C({}));\n", *c as u32)),
            MirStmt::PrintText(text) => codegen::emit_print_text(text, out),
            MirStmt::PrintScalar { ty, value } => {
                let text = mir_value_text(value);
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
                out.push_str(&format!("    {}v{id} = {};\n", ty.c_temp(ctx), mir_value_text(value)));
            }
            MirStmt::Assign { id, value } => {
                out.push_str(&format!("    v{id} = {};\n", mir_value_text(value)));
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
                out.push_str(&format!("    {c_elem} t{tmp} = {};\n", mir_value_text(value)));
                out.push_str(&format!("    ae_gvec_push(&v{id}, &t{tmp}, {line}, {col});\n"));
            }
            MirStmt::PushStr { id, text, text_line, text_col, line, col } => {
                out.push_str(&format!("    if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});\n"));
                let t = *next;
                *next += 1;
                out.push_str(&format!("    ae_string t{t} = ae_str_from(\"{text}\", {text_line}, {text_col});\n"));
                out.push_str(&format!("    ae_strvec_push(&v{id}, t{t}, {line}, {col});\n"));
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
                out.push_str(&format!("    {}t{temp} = {};\n", fty.c_temp(ctx), mir_value_text(value)));
                out.push_str(&format!("    {member} = t{temp};\n"));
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
                let expr = codegen::binary_op_text(op, operand_ty, &mir_value_text(lhs), &mir_value_text(rhs), *line, *col);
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
                let name = match callee {
                    CallCallee::Function(fn_id) => ctx.extern_name(*fn_id).unwrap_or_else(|| format!("ae_fn_{fn_id}")),
                    CallCallee::Closure(slot) => format!("v{slot}"),
                };
                let arguments = args.iter().map(mir_value_text).collect::<Vec<_>>().join(", ");
                let temp = *next;
                *next += 1;
                out.push_str(&format!("    {}t{temp} = {name}({arguments});\n", ty.c_temp(ctx)));
                if *declare {
                    out.push_str(&format!("    {}v{id} = t{temp};\n", ty.c_temp(ctx)));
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
                    mir_value_text(start),
                    mir_value_text(end)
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
