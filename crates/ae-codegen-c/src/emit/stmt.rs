//! Statement and terminator emission, including builtin intrinsic calls.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ae_mir::{AssertMessage, Body, ConstValue, Operand, Place, StatementKind, TerminatorKind};
use ae_ty::{DefId, TyKind};

use super::expr::{emit_operand, emit_place, emit_place_at, emit_rvalue, map_family};
use super::intrinsic::{IntrinsicCall, emit_intrinsic};
use crate::CodegenError;
use crate::types::ModuleTypes;

pub(super) fn emit_statement(
    out: &mut String,
    body: &Body,
    stmt: &ae_mir::Statement,
    types: &ModuleTypes,
    def_map: &BTreeMap<DefId, String>,
) -> Result<(), CodegenError> {
    match &stmt.kind {
        StatementKind::Assign(place, rvalue) => {
            let rhs_ty = types.infer_rvalue_ty(body, rvalue);
            let lhs_ty = types.infer_place_ty(body, place);
            let mut pointee_ty = rhs_ty.or(lhs_ty);
            // A view binding reading through a pointer (ADR-0245): the deref's
            // expected type is the view — the owned twin would emit a header
            // copy and give the allocation a second owner.
            if matches!(lhs_ty, Some(TyKind::VectorRef(_)))
                && matches!(pointee_ty, Some(TyKind::Vector(_)))
            {
                pointee_ty = lhs_ty;
            }
            if matches!(lhs_ty, Some(TyKind::MapRef(_)))
                && matches!(pointee_ty, Some(TyKind::MapOf(_)))
            {
                pointee_ty = lhs_ty;
            }
            let place_expr = emit_place_at(body, place, types, pointee_ty, stmt.span.as_ref())?;
            let rhs_expr = emit_rvalue(body, rvalue, lhs_ty, types, def_map, stmt.span.clone())?;
            let _ = writeln!(out, "    {place_expr} = {rhs_expr};");
        }
        StatementKind::StorageLive(local) => {
            let _ = writeln!(out, "    /* storage live _{} */", local.0);
        }
        StatementKind::StorageDead(local) => {
            let _ = writeln!(out, "    /* storage dead _{} */", local.0);
        }
        StatementKind::SetDiscriminant {
            place,
            variant_index,
        } => {
            let place_expr = emit_place(body, place, types, None)?;
            let _ = writeln!(out, "    {place_expr}.tag = {variant_index};");
        }
        StatementKind::Drop(place) => {
            emit_drop(out, body, place, types)?;
        }
        StatementKind::Nop => {
            out.push_str("    /* nop */\n");
        }
    }
    Ok(())
}

pub(super) fn emit_terminator(
    out: &mut String,
    body: &Body,
    term: &ae_mir::Terminator,
    types: &ModuleTypes,
    def_map: &BTreeMap<DefId, String>,
) -> Result<(), CodegenError> {
    match &term.kind {
        TerminatorKind::Goto { target } => {
            let _ = writeln!(out, "    goto bb{};", target.0);
        }
        TerminatorKind::SwitchInt { discr, targets } => {
            let discr_expr = emit_operand(body, discr, types, def_map)?;
            // A two-way switch on a bool is a branch, not a table lookup: gcc
            // turns `switch (x) { case 0: ...; default: ...; }` into an
            // indirect jump, which cost the recursion benchmark 18% (fib(40):
            // 0.265 s as a switch, 0.218 s as an `if`). Only a bool
            // discriminant with the 0/1 cases is rewritten; every other
            // switch keeps the table.
            let bool_discr = match discr {
                Operand::Copy(place) | Operand::Move(place) if place.projection.is_empty() => {
                    matches!(
                        body.locals
                            .get(place.local.0 as usize)
                            .map(|local| local.ty),
                        Some(TyKind::Bool)
                    )
                }
                _ => false,
            };
            if bool_discr && targets.cases.len() <= 2 {
                let zero = targets
                    .cases
                    .iter()
                    .find(|(value, _)| *value == 0)
                    .map(|(_, target)| *target);
                let one = targets
                    .cases
                    .iter()
                    .find(|(value, _)| *value == 1)
                    .map(|(_, target)| *target);
                match (zero, one) {
                    (Some(zero), Some(one)) => {
                        let _ = writeln!(
                            out,
                            "    if ({discr_expr}) goto bb{}; else goto bb{};",
                            one.0, zero.0
                        );
                    }
                    (Some(zero), None) => {
                        let _ = writeln!(
                            out,
                            "    if (!({discr_expr})) goto bb{}; else goto bb{};",
                            zero.0, targets.otherwise.0
                        );
                    }
                    (None, Some(one)) => {
                        let _ = writeln!(
                            out,
                            "    if ({discr_expr}) goto bb{}; else goto bb{};",
                            one.0, targets.otherwise.0
                        );
                    }
                    (None, None) => {
                        let _ = writeln!(out, "    switch ((uint64_t)({discr_expr})) {{");
                        for (val, target) in &targets.cases {
                            let _ =
                                writeln!(out, "        case UINT64_C({val}): goto bb{};", target.0);
                        }
                        let _ = writeln!(out, "        default: goto bb{};", targets.otherwise.0);
                        out.push_str("    }\n");
                    }
                }
                return Ok(());
            }
            let _ = writeln!(out, "    switch ((uint64_t)({discr_expr})) {{");
            for (val, target) in &targets.cases {
                let val_u64 =
                    u64::try_from(*val).map_err(|_| CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("SwitchInt case value {val} exceeds 64 bits"),
                    })?;
                let _ = writeln!(
                    out,
                    "        case UINT64_C({val_u64}): goto bb{};",
                    target.0
                );
            }
            let _ = writeln!(out, "        default: goto bb{};", targets.otherwise.0);
            out.push_str("    }\n");
        }
        TerminatorKind::Call {
            func,
            args,
            destination,
            target,
        } => {
            let intrinsic = match func {
                Operand::Constant(c) => match &c.value {
                    ConstValue::FnDef(def_id) => body.intrinsics.get(def_id).cloned(),
                    _ => None,
                },
                _ => None,
            };
            if let Some(name) = intrinsic {
                // A builtin intrinsic: the backend emits it itself.
                let mut arg_exprs = Vec::with_capacity(args.len());
                for arg in args {
                    arg_exprs.push(emit_operand(body, arg, types, def_map)?);
                }
                emit_intrinsic(
                    IntrinsicCall {
                        body,
                        name: &name,
                        args,
                        arg_exprs: &arg_exprs,
                        destination,
                        target: *target,
                        def_map,
                        span: term.span.clone(),
                    },
                    types,
                    out,
                )?;
                return Ok(());
            }
            let callee = match func {
                Operand::Constant(c) => match &c.value {
                    ConstValue::FnDef(def_id) => {
                        if let Some(symbol) = body.externs.get(def_id) {
                            // A symbol this unit defines itself (a `#[no_mangle]`
                            // exposure) is a local call: the foreign declaration
                            // resolves to the definition later in the file, exactly
                            // like a real C translation unit.
                            if !def_map.values().any(|name| name == symbol)
                                && !runtime_extern(symbol)
                            {
                                return Err(CodegenError::UnsupportedFeature {
                                    body_name: body.name.clone(),
                                    detail: format!(
                                        "extern '{symbol}' is not linked by the pure C backend yet"
                                    ),
                                });
                            }
                            symbol.clone()
                        } else {
                            def_map.get(def_id).cloned().ok_or_else(|| {
                                CodegenError::UnresolvedCall {
                                    body_name: body.name.clone(),
                                    def_id: *def_id,
                                }
                            })?
                        }
                    }
                    other => {
                        return Err(CodegenError::UnsupportedFeature {
                            body_name: body.name.clone(),
                            detail: format!("cannot call non-function constant {other:?}"),
                        });
                    }
                },
                // A function-typed binding holds the pointer: call the value
                // through a parenthesized expression (its C type is the
                // signature typedef, so no cast is needed).
                operand => format!("({})", emit_operand(body, operand, types, def_map)?),
            };

            let mut arg_exprs = Vec::with_capacity(args.len());
            for arg in args {
                arg_exprs.push(emit_operand(body, arg, types, def_map)?);
            }
            let dest_ty = types.infer_place_ty(body, destination);
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(out, "    {dest_expr} = {callee}({});", arg_exprs.join(", "));
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
        }
        TerminatorKind::Drop { place, target, .. } => {
            emit_drop(out, body, place, types)?;
            let _ = writeln!(out, "    goto bb{};", target.0);
        }
        TerminatorKind::Assert {
            cond,
            expected,
            msg,
            target,
        } => {
            let cond_expr = emit_operand(body, cond, types, def_map)?;
            let expected_str = if *expected { "true" } else { "false" };
            let msg_str = escape_c_string(&format_assert_message(msg));
            // A span on the terminator names the trap site (ADR-0240); without
            // one the trap reports the historical `ae:0:0`.
            match &term.span {
                Some(span) => {
                    let _ = writeln!(
                        out,
                        "    if (({cond_expr}) != {expected_str}) {{ ae_fail_at(\"{msg_str}\", (size_t){}, (size_t){}); }}",
                        span.line, span.column
                    );
                }
                None => {
                    let _ = writeln!(
                        out,
                        "    if (({cond_expr}) != {expected_str}) {{ ae_trap(\"{msg_str}\"); }}"
                    );
                }
            }
            let _ = writeln!(out, "    goto bb{};", target.0);
        }
        TerminatorKind::Return => {
            out.push_str("    return _0;\n");
        }
        TerminatorKind::Unreachable => {
            out.push_str("    ae_trap(\"reached unreachable\");\n");
        }
    }
    Ok(())
}

/// Emit the release for a `Drop` statement or terminator. Types whose
/// ownership helpers have not landed yet stay comments (the pre-existing
/// behaviour); a dropped string is released exactly once.
fn emit_drop(
    out: &mut String,
    body: &Body,
    place: &Place,
    types: &ModuleTypes,
) -> Result<(), CodegenError> {
    let place_expr = emit_place(body, place, types, None)?;
    match types.infer_place_ty(body, place) {
        Some(TyKind::String) => {
            let _ = writeln!(out, "    ae_str_release(&{place_expr});");
        }
        Some(TyKind::Struct(id)) if types.structs.contains_key(&id) => {
            let _ = writeln!(out, "    ae_rel_struct_{id}(&{place_expr});");
        }
        Some(TyKind::Enum(_, id)) if types.enums.contains_key(&id) => {
            let _ = writeln!(out, "    ae_rel_enum_{id}(&{place_expr});");
        }
        Some(TyKind::Vector(_)) => {
            let _ = writeln!(out, "    ae_vec_release(&{place_expr});");
        }
        Some(TyKind::MapOf(id)) => {
            let family = map_family(types, id);
            let _ = writeln!(out, "    {family}_release(&{place_expr});");
        }
        Some(TyKind::Thread(_)) => {
            let _ = writeln!(out, "    ae_thread_release(&{place_expr});");
        }
        Some(TyKind::Guard) => {
            let _ = writeln!(out, "    ae_mutex_unlock(&{place_expr});");
        }
        Some(TyKind::TaskScope) => {
            let _ = writeln!(out, "    ae_scope_release(&{place_expr});");
        }
        Some(TyKind::DynTrait(_)) => {
            let _ = writeln!(out, "    ae_dyn_release(&{place_expr});");
        }
        Some(other) if other.owned() => {
            // Fail closed: a drop we cannot emit would silently leak.
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("drop of {other:?} is not supported by the pure C backend yet"),
            });
        }
        _ => {
            let _ = writeln!(out, "    /* drop {place_expr} */");
        }
    }
    Ok(())
}

/// Symbols the pure C backend supplies in its own runtime preamble. A
/// declaration naming anything else still fails closed.
fn runtime_extern(symbol: &str) -> bool {
    // `ae_exposure_trampoline` is the U7 rehearsal: a C caller reaching a
    // `#[no_mangle]` exposure through a foreign declaration. The runtime
    // defines it `static inline`, so a program that never calls it never
    // instantiates it — and a program that calls it without defining the
    // `test_add` exposure fails at link time, exactly like the legacy
    // backend's pruned trampoline.
    // The ownership probes (M7.1.03) live in the same preamble: the borrowed
    // one only reads, the owned one releases an `ae_std_alloc` buffer.
    matches!(
        symbol,
        "ae_std_alloc"
            | "ae_std_free"
            | "ae_std_alloc_aligned"
            | "ae_std_free_aligned"
            | "ae_extern_probe"
            | "ae_exposure_trampoline"
            | "ae_borrowed_probe"
            | "ae_owned_probe"
            | "ae_callback_probe"
            | "ae_callback_register"
            | "ae_callback_invoke"
            | "ae_callback_unregister"
            | "ae_callback_registered"
            | "ae_f64_bits"
            | "ae_bits_f64"
            | "ae_proc_wait_read_ffi"
            | "ae_tls_wait_read_ffi"
            | "ae_mono_ms"
            | "ae_term_resize_pending_ffi"
    )
}

fn format_assert_message(msg: &AssertMessage) -> String {
    match msg {
        AssertMessage::BoundsCheck { .. } => "index out of bounds".to_owned(),
        AssertMessage::DivisionByZero(_) => "attempt to divide by zero".to_owned(),
        AssertMessage::RemainderByZero(_) => "attempt to calculate remainder with zero".to_owned(),
        AssertMessage::Overflow(op, _, _) => format!("attempt to compute {op:?} with overflow"),
        AssertMessage::Custom(s) => s.clone(),
    }
}

fn escape_c_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.bytes() {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            0x20..=0x7e => out.push(byte as char),
            other => {
                let _ = write!(out, "\\x{other:02x}");
            }
        }
    }
    out
}
