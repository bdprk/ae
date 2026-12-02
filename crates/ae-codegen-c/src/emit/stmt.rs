//! Statement and terminator emission, including builtin intrinsic calls.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ae_mir::{AssertMessage, Body, ConstValue, Operand, Place, StatementKind, TerminatorKind};
use ae_ty::{DefId, FloatTy, IntTy, TyKind};

use super::expr::{
    cursor_operand, emit_operand, emit_owned_operand, emit_place, emit_rvalue, finish_value,
    finish_value_releasing, map_family, map_id_of, map_operand, slice_operand,
    slice_view_of_place, string_temp_releases, vector_operand,
};
use crate::CodegenError;
use crate::types::{ModuleTypes, c_type_name};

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
            let place_expr = emit_place(body, place, types, pointee_ty)?;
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
                    matches!(body.locals.get(place.local.0 as usize).map(|local| local.ty), Some(TyKind::Bool))
                }
                _ => false,
            };
            if bool_discr && targets.cases.len() <= 2 {
                let zero = targets.cases.iter().find(|(value, _)| *value == 0).map(|(_, target)| *target);
                let one = targets.cases.iter().find(|(value, _)| *value == 1).map(|(_, target)| *target);
                match (zero, one) {
                    (Some(zero), Some(one)) => {
                        let _ = writeln!(out, "    if ({discr_expr}) goto bb{}; else goto bb{};", one.0, zero.0);
                    }
                    (Some(zero), None) => {
                        let _ = writeln!(out, "    if (!({discr_expr})) goto bb{}; else goto bb{};", zero.0, targets.otherwise.0);
                    }
                    (None, Some(one)) => {
                        let _ = writeln!(out, "    if ({discr_expr}) goto bb{}; else goto bb{};", one.0, targets.otherwise.0);
                    }
                    (None, None) => {
                        let _ = writeln!(out, "    switch ((uint64_t)({discr_expr})) {{");
                        for (val, target) in &targets.cases {
                            let _ = writeln!(out, "        case UINT64_C({val}): goto bb{};", target.0);
                        }
                        let _ = writeln!(out, "        default: goto bb{};", targets.otherwise.0);
                        out.push_str("    }\n");
                    }
                }
                return Ok(());
            }
            let _ = writeln!(out, "    switch ((uint64_t)({discr_expr})) {{");
            for (val, target) in &targets.cases {
                let val_u64 = u64::try_from(*val).map_err(|_| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("SwitchInt case value {val} exceeds 64 bits"),
                })?;
                let _ = writeln!(out, "        case UINT64_C({val_u64}): goto bb{};", target.0);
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
            let _ = writeln!(
                out,
                "    {dest_expr} = {callee}({});",
                arg_exprs.join(", ")
            );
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

/// Emit a builtin intrinsic call (`print`, `exit`) that the pure C backend
/// provides itself. Unknown intrinsics fail closed with a named error, so an
/// unsupported builtin never turns into a link error.
struct IntrinsicCall<'a> {
    body: &'a Body,
    name: &'a str,
    args: &'a [Operand],
    arg_exprs: &'a [String],
    destination: &'a Place,
    target: Option<ae_mir::BasicBlockId>,
    def_map: &'a BTreeMap<DefId, String>,
    span: Option<ae_span::Span>,
}

fn emit_intrinsic(
    call: IntrinsicCall<'_>,
    types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    let IntrinsicCall { body, name, args, arg_exprs, destination, target, def_map, span } = call;
    let (line, column) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
    match name {
        "print" => {
            let arg = args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: "print needs one value".to_owned(),
            })?;
            let expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let (printer, rendered) = match types.infer_operand_ty(body, arg) {
                Some(TyKind::Int(width)) if width.signed() => {
                    ("ae_print_i64", format!("(int64_t)({expr})"))
                }
                Some(TyKind::Int(_)) => ("ae_print_u64", format!("(uint64_t)({expr})")),
                Some(TyKind::Bool) => ("ae_print_bool", expr.to_owned()),
                Some(TyKind::Char) => ("ae_print_char", expr.to_owned()),
                Some(TyKind::Float(FloatTy::F32)) => ("ae_print_f64", format!("(double)({expr})")),
                Some(TyKind::Float(FloatTy::F64)) => ("ae_print_f64", expr.to_owned()),
                Some(TyKind::String | TyKind::StrView) => ("ae_print_str", expr.to_owned()),
                Some(other) => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("print of {other:?} is not supported by the pure C backend yet"),
                    });
                }
                None => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: "print operand has no inferable type".to_owned(),
                    });
                }
            };
            let _ = writeln!(out, "    {printer}({rendered});");
            let dest_ty = types.infer_place_ty(body, destination);
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(out, "    {dest_expr} = (ae_unit_t){{ 0 }};");
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "exit" => {
            let expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let _ = writeln!(out, "    ae_exit((int)({expr}));");
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            }
            Ok(())
        }
        "str_concat" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "str_concat needs two string operands".to_owned(),
                });
            }
            let a = emit_owned_operand(body, &args[0], types, def_map)?;
            let b = emit_owned_operand(body, &args[1], types, def_map)?;
            // The result allocation names the concat's position, so an
            // exhausted AE_ALLOC_LIMIT reports the expression, not ae:0:0.
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_str_concat_at({a}, {b}, (size_t){line}, (size_t){column})"),
            )
        }
        "str_eq" | "str_ne" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs two string operands"),
                });
            }
            let a = emit_operand(body, &args[0], types, def_map)?;
            let b = emit_operand(body, &args[1], types, def_map)?;
            let call = format!("ae_str_eq({a}, {b})");
            let call = if name == "str_ne" { format!("(!{call})") } else { call };
            finish_value(out, body, types, destination, target, &call)
        }
        "string_view" => {
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_str_view({value})"),
            )
        }
        "slice" | "slice_view" => {
            if args.len() != 3 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs a base, a start and an end"),
                });
            }
            let base = emit_operand(body, &args[0], types, def_map)?;
            let start = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let end = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            let helper = if name == "slice" { "ae_str_slice" } else { "ae_str_slice_view" };
            let call = format!("{helper}({base}, (int64_t)({start}), (int64_t)({end}), (size_t){line}, (size_t){column})");
            finish_value(out, body, types, destination, target, &call)
        }
        "to_string" => {
            let arg = args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: "to_string needs one value".to_owned(),
            })?;
            let expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = match types.infer_operand_ty(body, arg) {
                Some(TyKind::Int(IntTy::U64 | IntTy::Usize)) => {
                    format!("ae_str_from_u64((uint64_t)({expr}))")
                }
                Some(TyKind::Int(_)) => format!("ae_str_from_i64((int64_t)({expr}))"),
                Some(TyKind::Char) => format!("ae_str_from_char({expr})"),
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("to_string of {other:?} is not supported"),
                    });
                }
            };
            finish_value(out, body, types, destination, target, &call)
        }
        "float_to_string" => {
            let arg = args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: "float_to_string needs one value".to_owned(),
            })?;
            let expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = match types.infer_operand_ty(body, arg) {
                Some(TyKind::Float(FloatTy::F32)) => {
                    format!("ae_str_from_f64((double)({expr}))")
                }
                Some(TyKind::Float(FloatTy::F64)) => format!("ae_str_from_f64({expr})"),
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("float_to_string of {other:?} is not supported"),
                    });
                }
            };
            finish_value(out, body, types, destination, target, &call)
        }
        "vec_new" | "strvec_new" | "f64vec_new" => {
            // A vector literal (or an empty constructor) builds its header
            // in the destination and pushes every operand in source order.
            let dest_ty = types.infer_place_ty(body, destination);
            let id = match dest_ty {
                Some(TyKind::Vector(id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("cannot build a vector into {other:?}"),
                    });
                }
            };
            let elem = types.vector_elem(id).ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("vector element type for id {id} is not carried on the body"),
            })?;
            if !types.elem_supported(elem) {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("vector elements of {elem:?} are not supported by the pure C backend yet"),
                });
            }
            let c_elem = types.c_type(elem);
            let drop = types.elem_drop_expr(elem);
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(out, "    {dest_expr} = ae_vec_new((int64_t)sizeof({c_elem}), {drop});");
            for op in args {
                let value = emit_owned_operand(body, op, types, def_map)?;
                // A block-scoped temp carries the value: a compound literal
                // `(T){ value }` would initialize the first member instead of
                // copying a whole struct value.
                let _ = writeln!(
                    out,
                    "    {{ {c_elem} _tmp = {value}; ae_vec_push(&{dest_expr}, &_tmp); }}"
                );
            }
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "vec_push" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "vec_push needs a vector and a value".to_owned(),
                });
            }
            let (ptr, elem) = vector_operand(body, &args[0], types, def_map)?;
            let c_elem = types.c_type(elem);
            let value = emit_owned_operand(body, &args[1], types, def_map)?;
            let _ = writeln!(
                out,
                "    {{ {c_elem} _tmp = {value}; ae_vec_push({ptr}, &_tmp); }}"
            );
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "vec_pop" => {
            let (ptr, _elem) = vector_operand(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "vec_pop needs a vector".to_owned(),
                })?,
                types,
                def_map,
            )?;
            let _ = writeln!(out, "    ae_vec_pop({ptr}, (size_t){line}, (size_t){column});");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        // `insert(v, i, x)`: the value moves into the opened slot (a string
        // view is cloned first, so the table owns its bytes).
        "vec_insert" => {
            if args.len() != 3 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "vec_insert needs a vector, an index and a value".to_owned(),
                });
            }
            let (ptr, elem) = vector_operand(body, &args[0], types, def_map)?;
            let c_elem = types.c_type(elem);
            let index = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let value = emit_owned_operand(body, &args[2], types, def_map)?;
            let _ = writeln!(
                out,
                "    {{ {c_elem} _tmp = {value}; ae_vec_insert({ptr}, (int64_t)({index}), &_tmp, (size_t){line}, (size_t){column}); }}"
            );
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        // `remove_at(v, i)`: the element's release runs once and the tail
        // shifts; the value is not returned.
        "vec_remove_at" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "vec_remove_at needs a vector and an index".to_owned(),
                });
            }
            let (ptr, _elem) = vector_operand(body, &args[0], types, def_map)?;
            let index = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let _ = writeln!(
                out,
                "    ae_vec_remove_at({ptr}, (int64_t)({index}), (size_t){line}, (size_t){column});"
            );
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "vec_check" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "vec_check needs a vector and an index".to_owned(),
                });
            }
            let (ptr, _elem) = vector_operand(body, &args[0], types, def_map)?;
            let index = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let call = format!(
                "ae_vec_check({ptr}, (int64_t)({index}), (size_t){line}, (size_t){column})"
            );
            finish_value(out, body, types, destination, target, &call)
        }
        "vec_store" => {
            if args.len() != 3 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "vec_store needs a vector, an index and a value".to_owned(),
                });
            }
            let (ptr, elem) = vector_operand(body, &args[0], types, def_map)?;
            let c_elem = types.c_type(elem);
            let index = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let value = emit_owned_operand(body, &args[2], types, def_map)?;
            // The index is resolved (and bounds-checked) through ae_vec_at
            // before the value is materialized: a write whose index is out of
            // bounds must not first evaluate a trapping value expression.
            let _ = writeln!(
                out,
                "    {{ void *_slot = ae_vec_at({ptr}, (int64_t)({index}), (size_t){line}, (size_t){column});\n      {c_elem} _tmp = {value};\n      if (({ptr})->drop) ({ptr})->drop(_slot);\n      memcpy(_slot, &_tmp, (size_t)({ptr})->elem_size); }}"
            );
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        // ADR-0250 vector rung: move one owned element into the destination
        // local and zero only that slot. A string element that is a view into
        // the vector's arena is copied first (the vector still frees the
        // arena); every other owned element moves as bytes.
        "vec_take_elem" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "vec_take_elem needs a vector and an index".to_owned(),
                });
            }
            let (ptr, elem) = vector_operand(body, &args[0], types, def_map)?;
            let index = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            if dest_ty != Some(elem) {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!(
                        "vec_take_elem destination {dest_ty:?} does not match element {elem:?}"
                    ),
                });
            }
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            if elem == TyKind::String {
                let _ = writeln!(
                    out,
                    "    ae_vec_take_str({ptr}, (int64_t)({index}), &{dest_expr}, (size_t){line}, (size_t){column});"
                );
            } else {
                let _ = writeln!(
                    out,
                    "    ae_vec_take_elem({ptr}, (int64_t)({index}), &{dest_expr}, sizeof({dest_expr}), (size_t){line}, (size_t){column});"
                );
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "vec_index" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "vec_index needs a vector and an index".to_owned(),
                });
            }
            let (ptr, elem) = vector_operand(body, &args[0], types, def_map)?;
            let index = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let access = format!("ae_vec_at({ptr}, (int64_t)({index}), (size_t){line}, (size_t){column})");
            let dest_ty = types.infer_place_ty(body, destination);
            let value = match (dest_ty, elem) {
                // An owned element read is a view: the vector keeps the
                // storage and its release stays the only one.
                (Some(TyKind::String | TyKind::StrView), TyKind::String) => {
                    format!("ae_str_view(*(ae_str *){access})")
                }
                (Some(TyKind::StructRef(_) | TyKind::StructMut(_)), _) => {
                    format!("((void *){access})")
                }
                (Some(TyKind::VectorRef(_)), _) => format!("((ae_vec *){access})"),
                // A by-value read of a nested vector is a header copy used
                // by a read-only consumer (len/slice); the outer vector keeps
                // the storage and its release stays the only one.
                (Some(TyKind::Vector(_)), TyKind::Vector(_)) => {
                    format!("(*((ae_vec *){access}))")
                }
                // A by-value read of an element (a scalar, or a temporary aggregate used
// for a field chain) is a copy; the frontend rejects binding an owned
// aggregate element, so this copy never becomes a second owner. A
// String element is the exception: its bytes stay the vector's, so the
// read is a view (an owned copy would double-release on a temp read).
                (Some(dest), _) if dest == elem => {
                    if elem == TyKind::String {
                        format!("ae_str_view(*(ae_str *){access})")
                    } else {
                        format!("(*(({} *){access}))", types.c_type(dest))
                    }
                }
                (other, _) => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!(
                            "vector element read as {other:?} from {elem:?} elements is not supported yet"
                        ),
                    });
                }
            };
            finish_value(out, body, types, destination, target, &value)
        }
        "vec_index_of" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "vec_index_of needs a vector and an index".to_owned(),
                });
            }
            let (ptr, elem) = vector_operand(body, &args[0], types, def_map)?;
            let index = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let access = format!("ae_vec_at({ptr}, (int64_t)({index}), (size_t){line}, (size_t){column})");
            let dest_ty = types.infer_place_ty(body, destination);
            let value = match dest_ty {
                Some(TyKind::VectorRef(_)) => format!("((ae_vec *){access})"),
                Some(TyKind::StructRef(_) | TyKind::StructMut(_)) => format!("((void *){access})"),
                Some(TyKind::Ptr(_) | TyKind::PtrMut(_)) => format!("((void *){access})"),
                Some(TyKind::StrView) if elem == TyKind::String => {
                    format!("ae_str_view(*(ae_str *){access})")
                }
                // `vec_index_of` also types a field-receiver read
                // (`w.cells[i]`) as the element itself; that temporary is
                // read (or field-projected) and never released.
                Some(TyKind::Vector(_)) => format!("(*((ae_vec *){access}))"),
                Some(dest) if dest == elem => {
                    // A String element read is a view into the vector's
                    // storage: an owned copy would double-release.
                    if elem == TyKind::String {
                        format!("ae_str_view(*(ae_str *){access})")
                    } else {
                        format!("(*(({} *){access}))", types.c_type(dest))
                    }
                }
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("borrowed vector element as {other:?} is not supported yet"),
                    });
                }
            };
            finish_value(out, body, types, destination, target, &value)
        }
        "slice_of" => {
            let arg = args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: "slice_of needs a source".to_owned(),
            })?;
            let place = match arg {
                Operand::Copy(place) | Operand::Move(place) => place,
                Operand::Constant(c) => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("slice_of cannot view a constant {:?}", c.value),
                    });
                }
            };
            let (view, _elem) = slice_view_of_place(body, place, types)?;
            finish_value(out, body, types, destination, target, &view)
        }
        "slice_index" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "slice_index needs a slice and an index".to_owned(),
                });
            }
            let (slice_expr, elem) = slice_operand(body, &args[0], types, def_map)?;
            let index = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let access = format!("ae_slice_at({slice_expr}, (int64_t)({index}), (size_t){line}, (size_t){column})");
            let dest_ty = types.infer_place_ty(body, destination);
            let value = match (dest_ty, elem) {
                (Some(TyKind::String | TyKind::StrView), TyKind::String) => {
                    format!("ae_str_view(*(ae_str *){access})")
                }
                (Some(TyKind::StructRef(_) | TyKind::StructMut(_)), _) => {
                    format!("((void *){access})")
                }
                (Some(TyKind::VectorRef(_)), _) => format!("((ae_vec *){access})"),
                (Some(TyKind::Vector(_)), TyKind::Vector(_)) => {
                    format!("(*((ae_vec *){access}))")
                }
                (Some(dest), _) if dest == elem => {
                    format!("(*(({} *){access}))", types.c_type(dest))
                }
                (other, _) => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!(
                            "slice element read as {other:?} from {elem:?} elements is not supported yet"
                        ),
                    });
                }
            };
            finish_value(out, body, types, destination, target, &value)
        }
        "slice_range" => {
            if args.len() != 3 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "slice_range needs a slice, a start and an end".to_owned(),
                });
            }
            let (slice_expr, _elem) = slice_operand(body, &args[0], types, def_map)?;
            let start = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let end = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            let call = format!("ae_slice_range({slice_expr}, (int64_t)({start}), (int64_t)({end}), (size_t){line}, (size_t){column})");
            finish_value(out, body, types, destination, target, &call)
        }
        "slice_store" => {
            if args.len() != 3 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "slice_store needs a slice, an index and a value".to_owned(),
                });
            }
            let (slice_expr, elem) = slice_operand(body, &args[0], types, def_map)?;
            let c_elem = types.c_type(elem);
            let index = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let value = emit_owned_operand(body, &args[2], types, def_map)?;
            let _ = writeln!(
                out,
                "    {{ {c_elem} _tmp = {value}; *(({c_elem} *)ae_slice_at_mut(&{slice_expr}, (int64_t)({index}), (size_t){line}, (size_t){column})) = _tmp; }}"
            );
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "bytes" => {
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            match types.infer_place_ty(body, destination) {
                Some(TyKind::Vector(id))
                    if types.vector_elem(id) == Some(TyKind::Int(IntTy::I64)) =>
                {
                    finish_value(out, body, types, destination, target, &format!("ae_vec_bytes({value})"))
                }
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("bytes() into {other:?} is not supported yet"),
                }),
            }
        }
        // Native TCP (M4.4 first rung): the pure runtime carries the same
        // socket layer as the legacy one. String operands are read; an owned
        // temporary releases after the call copied what it needed.
        "tcp_listen" => {
            let port = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_listen((int64_t)({port}), (size_t){line}, (size_t){column})"))
        }
        "tcp_accept" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_accept((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "tcp_connect" => {
            let host = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let port = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let call = format!("ae_net_tcp_connect({host}, (int64_t)({port}), (size_t){line}, (size_t){column})");
            // The call copies/parses the host before the temporary is freed:
            // releases run after the assignment, never before the call.
            finish_value_releasing(out, body, types, destination, target, &call, &string_temp_releases(body, args))
        }
        "tcp_send" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let data = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let call = format!("ae_net_tcp_send((int64_t)({handle}), {data}, (size_t){line}, (size_t){column})");
            finish_value_releasing(out, body, types, destination, target, &call, &string_temp_releases(body, args))
        }
        "tcp_recv" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_recv((int64_t)({handle}), (int64_t)({limit}), (size_t){line}, (size_t){column})"))
        }
        "tcp_recv_exact" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_recv_exact((int64_t)({handle}), (int64_t)({limit}), (size_t){line}, (size_t){column})"))
        }
        // `tcp_recv_timeout`: Ok(text) or Err("timed out"), built into the
        // destination ReadResult layout like the other fallible I/O calls.
        "tcp_recv_timeout" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let wait = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("tcp_recv_timeout result is {other:?}, not a ReadResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_read_result _read = ae_net_tcp_recv_timeout((int64_t)({handle}), (int64_t)({limit}), (int64_t)({wait}), (size_t){line}, (size_t){column});
      if (_read.status == 0) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }}); }} }}"
            );
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");
");
            }
            Ok(())
        }
        // `tcp_accept_timeout`: Ok(handle) inside the budget, Err("timed out")
        // when no connection arrived; the runtime waits for readiness first so
        // the accept itself never blocks.
        "tcp_accept_timeout" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let wait = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("tcp_accept_timeout result is {other:?}, not an IntResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ int64_t _handle = 0; if (ae_net_tcp_accept_timeout((int64_t)({handle}), (int64_t)({wait}), &_handle, (size_t){line}, (size_t){column})) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _handle }} }} }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = ((ae_str){{ .ptr = \"timed out\", .len = 9, .owned = false }}) }} }} }}); }} }}"
            );
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");
");
            }
            Ok(())
        }
        "tcp_set_nonblocking" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let on = arg_exprs.get(1).map(String::as_str).unwrap_or("false");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_set_nonblocking((int64_t)({handle}), (bool)({on}), (size_t){line}, (size_t){column})"))
        }
        "tcp_wait_read" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let wait = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_wait_read((int64_t)({handle}), (int64_t)({wait}), (size_t){line}, (size_t){column})"))
        }
        // `tcp_try_recv`: Ok(text) (empty at EOF) or Err("would block").
        "tcp_try_recv" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("tcp_try_recv result is {other:?}, not a ReadResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_read_result _read = ae_net_tcp_try_recv((int64_t)({handle}), (int64_t)({limit}), (size_t){line}, (size_t){column});
      if (_read.status == 0) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }}); }} }}"
            );
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");
");
            }
            Ok(())
        }
        "tcp_shutdown_write" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_shutdown_write((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "udp_bind" => {
            let port = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_udp_bind((int64_t)({port}), (size_t){line}, (size_t){column})"))
        }
        "udp_port" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_udp_port((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "udp_send_to" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let host = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let port = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            let text = arg_exprs.get(3).map(String::as_str).unwrap_or("0");
            let call = format!("ae_net_udp_send_to((int64_t)({handle}), {host}, (int64_t)({port}), {text}, (size_t){line}, (size_t){column})");
            finish_value_releasing(out, body, types, destination, target, &call, &string_temp_releases(body, args))
        }
        "udp_recv_from" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_udp_recv_from((int64_t)({handle}), (int64_t)({limit}), (size_t){line}, (size_t){column})"))
        }
        // `udp_recv_timeout`: Ok(text) or Err("timed out"); an empty datagram
        // is a valid Ok("").
        "udp_recv_timeout" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let wait = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("udp_recv_timeout result is {other:?}, not a ReadResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_read_result _read = ae_net_udp_recv_timeout((int64_t)({handle}), (int64_t)({limit}), (int64_t)({wait}), (size_t){line}, (size_t){column});
      if (_read.status == 0) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }}); }} }}"
            );
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");
");
            }
            Ok(())
        }
        "tcp_close" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_close((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "tcp_port" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_port((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        // Bytes readable in the receive queue (FIONREAD): the
        // language-visible half of the backpressure bound.
        "tcp_recv_queued" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target,
                &format!("ae_net_tcp_recv_queued((int64_t)({handle}), (size_t){line}, (size_t){column})"))
        }
        "sort" | "reverse" | "sort_field" | "reverse_field" | "sort_strings" | "reverse_strings" => {
            let (ptr, elem) = vector_operand(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs a vector"),
                })?,
                types,
                def_map,
            )?;
            let call = if name.starts_with("reverse") {
                format!("ae_vec_reverse({ptr})")
            } else {
                match elem {
                    TyKind::Int(IntTy::I64) => format!("ae_vec_sort_i64({ptr})"),
                    TyKind::Float(FloatTy::F64) => format!("ae_vec_sort_f64({ptr})"),
                    TyKind::String => format!("ae_vec_sort_str({ptr})"),
                    other => {
                        return Err(CodegenError::UnsupportedFeature {
                            body_name: body.name.clone(),
                            detail: format!("sorting {other:?} elements is not supported yet"),
                        });
                    }
                }
            };
            let _ = writeln!(out, "    {call};");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        // `swap(v, i, j)`: the runtime bounds-checks both indices and
        // exchanges the element bytes (one function serves every element
        // kind, strings included).
        "swap" | "swap_strings" => {
            if args.len() != 3 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "swap needs a vector and two indices".to_owned(),
                });
            }
            let (ptr, _elem) = vector_operand(body, &args[0], types, def_map)?;
            let first = emit_operand(body, &args[1], types, def_map)?;
            let second = emit_operand(body, &args[2], types, def_map)?;
            let _ = writeln!(out, "    ae_vec_swap({ptr}, {first}, {second}, (size_t){line}, (size_t){column});");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "join" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "join needs a string vector and a separator".to_owned(),
                });
            }
            let (ptr, elem) = vector_operand(body, &args[0], types, def_map)?;
            if elem != TyKind::String {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("join of {elem:?} elements is not supported yet"),
                });
            }
            let sep = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_vec_join({ptr}, {sep})"))
        }
        "starts_with" | "ends_with" | "contains" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs two strings"),
                });
            }
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let helper = match name {
                "starts_with" => "ae_str_starts_with",
                "ends_with" => "ae_str_ends_with",
                _ => "ae_str_contains",
            };
            finish_value(out, body, types, destination, target, &format!("{helper}({a}, {b})"))
        }
        "find" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "find needs two strings".to_owned(),
                });
            }
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            // `find` returns IntResult: Ok(index) or Err("substring not
            // found"), like the main runtime.
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("find result is {other:?}, not an IntResult enum"),
                    });
                }
            };
            let layouts = body.enum_layouts.get(&eid).ok_or_else(|| {
                CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("enum layout for id {eid} is not carried on the body"),
                }
            })?;
            let ok_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::Int(IntTy::I64)])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("find result enum {eid} has no i64 Ok variant"),
                })?;
            let err_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("find result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = _at }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = ((ae_str){{ .ptr = \"substring not found\", .len = (int64_t)(sizeof(\"substring not found\") - 1), .owned = false }}) }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ int64_t _at = ae_str_find({a}, {b}); if (_at >= 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "to_f64_checked" => {
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = format!(
                "ae_f64_from_i64((int64_t)({value}), (size_t){line}, (size_t){column})"
            );
            finish_value(out, body, types, destination, target, &call)
        }
        "to_i64" => {
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("to_i64 result is {other:?}, not an IntResult enum"),
                    });
                }
            };
            let layouts = body.enum_layouts.get(&eid).ok_or_else(|| {
                CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("enum layout for id {eid} is not carried on the body"),
                }
            })?;
            let ok_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::Int(IntTy::I64)])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("to_i64 result enum {eid} has no i64 Ok variant"),
                })?;
            let err_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("to_i64 result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = _parsed.value }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = ((ae_str){{ .ptr = _message, .len = (int64_t)strlen(_message), .owned = false }}) }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_f64_to_i64_result _parsed = ae_f64_to_i64_checked((double)({value}));\n      if (_parsed.status == 0) {{ {dest_expr} = {ok}; }}\n      else {{ const char *_message = _parsed.status == 1 ? \"f64 value is not finite\" : (_parsed.status == 2 ? \"f64 value is outside the i64 range\" : \"f64 value is not an exact integer\"); {dest_expr} = {err}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "parse_f64" => {
            let expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = format!("ae_parse_f64({expr}, (size_t){line}, (size_t){column})");
            let releases = string_temp_releases(body, args);
            finish_value_releasing(out, body, types, destination, target, &call, &releases)
        }
        "parse_int" => {
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("parse_int result is {other:?}, not a Result enum"),
                    });
                }
            };
            let layouts = body.enum_layouts.get(&eid).ok_or_else(|| {
                CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("enum layout for id {eid} is not carried on the body"),
                }
            })?;
            let ok_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::Int(IntTy::I64)])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("parse_int result enum {eid} has no i64 Ok variant"),
                })?;
            let err_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("parse_int result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = _parsed.value }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = ((ae_str){{ .ptr = _message, .len = (int64_t)strlen(_message), .owned = false }}) }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_parse_i64_result _parsed = ae_parse_i64({text});\n      if (_parsed.status == 0) {{ {dest_expr} = {ok}; }}\n      else {{ const char *_message = _parsed.status == 1 ? \"empty or sign-only integer\" : (_parsed.status == 2 ? \"not a base-10 integer\" : \"integer out of i64 range\"); {dest_expr} = {err}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "wrapping_add" | "wrapping_sub" | "wrapping_mul" | "wrapping_neg"
        | "saturating_add" | "saturating_sub" | "saturating_mul" => {
            let width = match types.infer_operand_ty(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs a receiver"),
                })?,
            ) {
                Some(TyKind::Int(width)) => width,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("{name} receiver is {other:?}, not an integer"),
                    });
                }
            };
            let prefix = match name {
                "wrapping_add" => "ae_wrap_add",
                "wrapping_sub" => "ae_wrap_sub",
                "wrapping_mul" => "ae_wrap_mul",
                "wrapping_neg" => "ae_wrap_neg",
                "saturating_add" => "ae_sat_add",
                "saturating_sub" => "ae_sat_sub",
                _ => "ae_sat_mul",
            };
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = if args.len() == 1 {
                format!("{prefix}_{}({a})", width.name())
            } else {
                let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
                format!("{prefix}_{}({a}, {b})", width.name())
            };
            finish_value(out, body, types, destination, target, &call)
        }
        "checked_add" | "checked_sub" | "checked_mul" | "checked_div" | "checked_rem"
        | "checked_neg" => {
            let width = match types.infer_operand_ty(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs a receiver"),
                })?,
            ) {
                Some(TyKind::Int(width)) => width,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("{name} receiver is {other:?}, not an integer"),
                    });
                }
            };
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("{name} result is {other:?}, not an Option enum"),
                    });
                }
            };
            let prefix = match name {
                "checked_add" => "ae_opt_add",
                "checked_sub" => "ae_opt_sub",
                "checked_mul" => "ae_opt_mul",
                "checked_div" => "ae_opt_div",
                "checked_rem" => "ae_opt_mod",
                _ => "ae_opt_neg",
            };
            let c_w = width.c_name();
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let call = if args.len() == 1 {
                format!("{prefix}_{}({a}, &_opt)", width.name())
            } else {
                let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
                format!("{prefix}_{}({a}, {b}, &_opt)", width.name())
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let some = format!("((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _opt }} }} }})");
            let none = format!("((ae_enum_{eid}){{ .tag = 1 }})");
            let _ = writeln!(
                out,
                "    {{ {c_w} _opt = 0; if ({call}) {{ {dest_expr} = {some}; }} else {{ {dest_expr} = {none}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "count_lines_with" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "count_lines_with needs text and a pattern".to_owned(),
                });
            }
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let pattern = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_count_lines_with({text}, {pattern})"),
            )
        }
        "tokens" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "tokens needs the base text and a separator".to_owned(),
                });
            }
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let sep = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            // The cursor carries its call site: an empty separator reports
            // the tokenize call, not ae:0:0.
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_tokens_new_at({text}, {sep}, (size_t){line}, (size_t){column})"),
            )
        }
        "reset_tokens" => {
            let expr = cursor_operand(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "reset_tokens needs a cursor".to_owned(),
                })?,
                types,
                def_map,
            )?;
            let _ = writeln!(out, "    ae_tokens_reset(&{expr});");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "advance_tokens" => {
            let expr = cursor_operand(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "advance_tokens needs a cursor".to_owned(),
                })?,
                types,
                def_map,
            )?;
            finish_value(out, body, types, destination, target, &format!("ae_tokens_next(&{expr})"))
        }
        "tokens_current" => {
            let expr = cursor_operand(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "tokens_current needs a cursor".to_owned(),
                })?,
                types,
                def_map,
            )?;
            finish_value(out, body, types, destination, target, &format!("ae_tokens_current(&{expr})"))
        }
        "atomic_new" => {
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_cell_new((int64_t)({value}))"))
        }
        "atomic_load" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_cell_load({handle})"))
        }
        "atomic_add" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let value = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_cell_add({handle}, (int64_t)({value}))"),
            )
        }
        "atomic_cas" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let expected = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let replacement = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!(
                    "ae_cell_cas({handle}, (int64_t)({expected}), (int64_t)({replacement}))"
                ),
            )
        }
        "atomic_store" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let value = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let _ = writeln!(out, "    ae_cell_store({handle}, (int64_t)({value}));");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "chan_new" => {
            let cap = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_chan_new((int64_t)({cap}))"))
        }
        "chan_send" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let value = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_chan_send({handle}, (int64_t)({value}))"),
            )
        }
        "chan_try_send" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let value = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_chan_try_send({handle}, (int64_t)({value}))"),
            )
        }
        "chan_recv" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_chan_recv({handle})"))
        }
        "chan_close" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let _ = writeln!(out, "    ae_chan_close({handle});");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "chan_select" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_chan_select({a}, {b})"))
        }
        "now_s" => {
            finish_value(out, body, types, destination, target, "ae_now_s()")
        }
        "now_ms" => {
            finish_value(out, body, types, destination, target, "ae_now_ms()")
        }
        "args" => {
            match types.infer_place_ty(body, destination) {
                Some(TyKind::Vector(id)) if types.vector_elem(id) == Some(TyKind::String) => {
                    finish_value(out, body, types, destination, target, "ae_args_value()")
                }
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("args() into {other:?} is not supported yet"),
                }),
            }
        }
        "read_file" => {
            let path = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            match dest_ty {
                Some(TyKind::String) => finish_value_releasing(
                    out,
                    body,
                    types,
                    destination,
                    target,
                    &format!("ae_read_file_value({path}, (size_t){line}, (size_t){column})"),
                    &string_temp_releases(body, args),
                ),
                Some(TyKind::Enum(_, eid)) => {
                    let dest_expr = emit_place(body, destination, types, dest_ty)?;
                    let ok = format!(
                        "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }})"
                    );
                    let err = format!(
                        "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }})"
                    );
                    let _ = writeln!(
                        out,
                        "    {{ ae_read_result _read = ae_try_read_file_value({path});\n      if (_read.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
                    );
                    for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                        let _ = writeln!(out, "    goto bb{};", next_bb.0);
                    } else {
                        out.push_str("    ae_trap(\"diverging call returned\");\n");
                    }
                    Ok(())
                }
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("read_file into {other:?} is not supported yet"),
                }),
            }
        }
        "read_file_bytes" => {
            if args.len() != 3 {
            return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "read_file_bytes needs a path, an offset and a limit".to_owned(),
                });
            }
            let path = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let offset = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let limit = arg_exprs.get(2).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            match dest_ty {
                // The Ok payload is a byte vector (an i64 `vec`); tag 0 is
                // Ok and tag 1 is Err, matching every preset family.
                Some(TyKind::Enum(_, eid)) => {
                    let dest_expr = emit_place(body, destination, types, dest_ty)?;
                    let ok = format!("((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _chunk }} }} }})");
                    let err = format!("((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = ae_str_from_parts(_failure, (int64_t)strlen(_failure), false) }} }} }})");
                    let _ = writeln!(
                        out,
                         "    {{ ae_vec _chunk; const char *_failure = ae_read_file_bytes_into({path}, (int64_t)({offset}), (int64_t)({limit}), &_chunk);\n      if (_failure == NULL) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
                    );
                    for release in string_temp_releases(body, args) {
                        let _ = writeln!(out, "{release};");
                    }
                    if let Some(next_bb) = target {
                        let _ = writeln!(out, "    goto bb{};", next_bb.0);
                    } else {
                        out.push_str("    ae_trap(\"diverging call returned\");\n");
                    }
                    Ok(())
                }
                Some(TyKind::Vector(elem_id)) if matches!(types.vector_elem(elem_id), Some(TyKind::Int(IntTy::I64))) => {
                    finish_value_releasing(
                        out,
                        body,
                        types,
                        destination,
                        target,
                        &format!("ae_read_file_bytes_value({path}, (int64_t)({offset}), (int64_t)({limit}), (size_t){line}, (size_t){column})"),
                        &string_temp_releases(body, args),
                    )
                }
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("read_file_bytes into {other:?} is not supported yet"),
                }),
            }
        }
        "read_stdin" => {
            let dest_ty = types.infer_place_ty(body, destination);
            match dest_ty {
                Some(TyKind::Enum(_, eid)) => {
                    let dest_expr = emit_place(body, destination, types, dest_ty)?;
                    let ok = format!(
                        "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }})"
                    );
                    let err = format!(
                        "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }})"
                    );
                    let _ = writeln!(
                        out,
                        "    {{ ae_read_result _read = ae_try_read_stdin_value();\n      if (_read.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
                    );
                    for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                        let _ = writeln!(out, "    goto bb{};", next_bb.0);
                    } else {
                        out.push_str("    ae_trap(\"diverging call returned\");\n");
                    }
                    Ok(())
                }
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("read_stdin into {other:?} is not supported yet"),
                }),
            }
        }
        "write_file" => {
            let path = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let content = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            match dest_ty {
                Some(TyKind::Int(_)) => finish_value_releasing(
                    out,
                    body,
                    types,
                    destination,
                    target,
                    &format!("ae_write_file_value({path}, {content}, (size_t){line}, (size_t){column})"),
                    &string_temp_releases(body, args),
                ),
                Some(TyKind::Enum(_, eid)) => {
                    let dest_expr = emit_place(body, destination, types, dest_ty)?;
                    let ok = format!(
                        "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _write.written }} }} }})"
                    );
                    let err = format!(
                        "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _write.error }} }} }})"
                    );
                    let _ = writeln!(
                        out,
                        "    {{ ae_write_result _write = ae_try_write_file_value({path}, {content});\n      if (_write.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
                    );
                    for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                        let _ = writeln!(out, "    goto bb{};", next_bb.0);
                    } else {
                        out.push_str("    ae_trap(\"diverging call returned\");\n");
                    }
                    Ok(())
                }
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("write_file into {other:?} is not supported yet"),
                }),
            }
        }
        "path_join" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value_releasing(out, body, types, destination, target, &format!("ae_path_join_value({a}, {b})"), &string_temp_releases(body, args))
        }
        "path_name" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value_releasing(out, body, types, destination, target, &format!("ae_path_name_value({a})"), &string_temp_releases(body, args))
        }
        "path_parent" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value_releasing(out, body, types, destination, target, &format!("ae_path_parent_value({a})"), &string_temp_releases(body, args))
        }
        "path_exists" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_path_exists_value({a})"))
        }
        "path_is_dir" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_path_is_dir_value({a})"))
        }
        "list_dir" => {
            let path_expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("list_dir result is {other:?}, not a DirResult enum"),
                    });
                }
            };
            let layouts = body.enum_layouts.get(&eid).ok_or_else(|| {
                CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("enum layout for id {eid} is not carried on the body"),
                }
            })?;
            let ok_variant = layouts
                .iter()
                .position(|fields| matches!(fields.as_slice(), [TyKind::Vector(_)]))
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("list_dir result enum {eid} has no vector Ok variant"),
                })?;
            let err_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("list_dir result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = _dir.names }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = _dir.error }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_dir_result _dir = ae_try_list_dir_value({path_expr});\n      if (_dir.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "file_info" => {
            let path_expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("file_info result is {other:?}, not a FileResult enum"),
                    });
                }
            };
            let layouts = body.enum_layouts.get(&eid).ok_or_else(|| {
                CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("enum layout for id {eid} is not carried on the body"),
                }
            })?;
            let ok_variant = layouts
                .iter()
                .position(|fields| matches!(fields.as_slice(), [TyKind::Struct(_)]))
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("file_info result enum {eid} has no struct Ok variant"),
                })?;
            let sid = match layouts.get(ok_variant).and_then(|fields| fields.first()) {
                Some(TyKind::Struct(sid)) => *sid,
                _ => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("file_info Ok payload of enum {eid} is not a struct"),
                    });
                }
            };
            let err_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("file_info result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = ((ae_struct_{sid}){{ .f0 = _info.size, .f1 = _info.mtime, .f2 = _info.is_dir }}) }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = _info.error }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_file_info_result _info = ae_try_file_info_value({path_expr});\n      if (_info.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "run_command" => {
            let program = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let (args_ptr, elem) = vector_operand(
                body,
                args.get(1).ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "run_command needs an argument vector".to_owned(),
                })?,
                types,
                def_map,
            )?;
            if elem != TyKind::String {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("run_command arguments must be strings, found {elem:?}"),
                });
            }
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("run_command result is {other:?}, not a CommandResult enum"),
                    });
                }
            };
            let layouts = body.enum_layouts.get(&eid).ok_or_else(|| {
                CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("enum layout for id {eid} is not carried on the body"),
                }
            })?;
            let ok_variant = layouts
                .iter()
                .position(|fields| matches!(fields.as_slice(), [TyKind::Struct(_)]))
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("run_command result enum {eid} has no struct Ok variant"),
                })?;
            let sid = match layouts.get(ok_variant).and_then(|fields| fields.first()) {
                Some(TyKind::Struct(sid)) => *sid,
                _ => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("run_command Ok payload of enum {eid} is not a struct"),
                    });
                }
            };
            let err_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("run_command result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = ((ae_struct_{sid}){{ .f0 = _cmd.code, .f1 = _cmd.output }}) }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = _cmd.error }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_command_result _cmd = ae_run_command_value({program}, {args_ptr}, (size_t){line}, (size_t){column});\n      if (_cmd.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "json_get" => {
            let doc = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let path = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("json_get result is {other:?}, not a ReadResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _json.u.v0.f0 }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _json.u.v1.f0 }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_json_read_result _json = ae_json_get({doc}, {path}, (size_t){line}, (size_t){column});\n      if (_json.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "json_int" | "json_len" => {
            let doc = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let path = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("{name} result is {other:?}, not an IntResult enum"),
                    });
                }
            };
            let helper = if name == "json_len" { "ae_json_len" } else { "ae_json_int" };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _json.u.v0.f0 }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _json.u.v1.f0 }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_json_int_result _json = {helper}({doc}, {path}, (size_t){line}, (size_t){column});\n      if (_json.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "json_bool" => {
            let doc = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let path = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("json_bool result is {other:?}, not a BoolResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _json.u.v0.f0 }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _json.u.v1.f0 }} }} }})"
            );
            let _ = writeln!(
                out,
                "    {{ ae_json_bool_result _json = ae_json_bool({doc}, {path}, (size_t){line}, (size_t){column});\n      if (_json.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "json_has" => {
            let doc = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let path = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value_releasing(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_json_has({doc}, {path}, (size_t){line}, (size_t){column})"),
                &string_temp_releases(body, args),
            )
        }
        "append_file" => {
            // `try_append_file` reports the byte count, so its WriteResult enum
            // shares the write_file shape rather than the status family.
            let path = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let content = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            match dest_ty {
                Some(TyKind::Int(_)) => finish_value_releasing(
                    out,
                    body,
                    types,
                    destination,
                    target,
                    &format!("ae_append_file_value({path}, {content}, (size_t){line}, (size_t){column})"),
                    &string_temp_releases(body, args),
                ),
                Some(TyKind::Enum(_, eid)) => {
                    let dest_expr = emit_place(body, destination, types, dest_ty)?;
                    let ok = format!(
                        "((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _write.written }} }} }})"
                    );
                    let err = format!(
                        "((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _write.error }} }} }})"
                    );
                    let _ = writeln!(
                        out,
                        "    {{ ae_write_result _write = ae_try_append_file_value({path}, {content});
      if (_write.status == 0) {{ {dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
                    );
                    for release in string_temp_releases(body, args) {
                        let _ = writeln!(out, "    {release};");
                    }
                    if let Some(next_bb) = target {
                        let _ = writeln!(out, "    goto bb{};", next_bb.0);
                    } else {
                        out.push_str("    ae_trap(\"diverging call returned\");
");
                    }
                    Ok(())
                }
                other => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("append_file into {other:?} is not supported yet"),
                }),
            }
        }
        "copy_file" | "rename_path" | "remove_file" | "remove_dir" | "create_dir"
        | "set_cwd" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let call = match name {
                "copy_file" => format!("ae_try_copy_file_value({a}, {b})"),
                "rename_path" => format!("ae_try_rename_path_value({a}, {b})"),
                "remove_file" => format!("ae_try_remove_file_value({a})"),
                "remove_dir" => format!("ae_try_remove_dir_value({a})"),
                "create_dir" => format!("ae_try_create_dir_value({a})"),
                _ => format!("ae_try_set_cwd_value({a})"),
            };
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("{name} result is {other:?}, not a StatusResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_status_result _status = {call};\n      if (_status.status == 0) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0 }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _status.error }} }} }}); }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "env" => {
            let name_expr = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("env result is {other:?}, not a ReadResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_read_result _read = ae_try_env_value({name_expr});\n      if (_read.status == 0) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }}); }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "cwd" => {
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("cwd result is {other:?}, not a ReadResult enum"),
                    });
                }
            };
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_read_result _read = ae_try_cwd_value();\n      if (_read.status == 0) {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 0, .u = {{ .v0 = {{ .f0 = _read.text }} }} }}); }} else {{ {dest_expr} = ((ae_enum_{eid}){{ .tag = 1, .u = {{ .v1 = {{ .f0 = _read.error }} }} }}); }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "map_new" | "f64map_new" | "strmap_new" => {
            let family = match types.infer_place_ty(body, destination) {
                Some(TyKind::MapOf(id)) => map_family(types, id),
                _ => "ae_map",
            };
            finish_value(out, body, types, destination, target, &format!("{family}_new()"))
        }
        "map_put" => {
            if args.len() != 3 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "map_put needs a map, a key and a value".to_owned(),
                });
            }
            let (map, _key_ty, value_ty) = map_operand(body, &args[0], types, def_map)?;
            let key = emit_operand(body, &args[1], types, def_map)?;
            let value = emit_operand(body, &args[2], types, def_map)?;
            match value_ty {
                TyKind::Int(_) => {
                    let _ = writeln!(out, "    ae_map_put({map}, {key}, (int64_t)({value}));");
                }
                TyKind::Float(FloatTy::F64) => {
                    let _ = writeln!(
                        out,
                        "    {{ double _v = {value}; int64_t _bits; memcpy(&_bits, &_v, sizeof _bits); ae_map_put({map}, {key}, _bits); }}"
                    );
                }
                TyKind::String => {
                    // The table owns fresh copies of both strings; an owned
                    // operand temporary is released once the copy exists.
                    let _ = writeln!(out, "    ae_maps_put({map}, {key}, {value});");
                }
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("map values of {other:?} are not supported yet"),
                    });
                }
            }
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "map_get" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "map_get needs a map and a key".to_owned(),
                });
            }
            let (map, _key_ty, value_ty) = map_operand(body, &args[0], types, def_map)?;
            let key = emit_operand(body, &args[1], types, def_map)?;
            let dest_ty = types.infer_place_ty(body, destination);
            let eid = match dest_ty {
                Some(TyKind::Enum(_, id)) => id,
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("map_get result is {other:?}, not a Result enum"),
                    });
                }
            };
            let layouts = body.enum_layouts.get(&eid).ok_or_else(|| {
                CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("enum layout for id {eid} is not carried on the body"),
                }
            })?;
            let ok_variant = layouts
                .iter()
                .position(|fields| fields.as_slice() == [value_ty])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("map_get result enum {eid} has no {value_ty:?} Ok variant"),
                })?;
            // The Err payload is also a string, so the lookup must skip the Ok
            // variant by index (a plain payload-type search would name Ok twice
            // and tag a miss as a hit).
            let err_variant = layouts
                .iter()
                .enumerate()
                .position(|(index, fields)| index != ok_variant && fields.as_slice() == [TyKind::String])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("map_get result enum {eid} has no string Err variant"),
                })?;
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let ok_value = match value_ty {
                TyKind::Int(_) => "_bits".to_owned(),
                TyKind::Float(FloatTy::F64) => "_value".to_owned(),
                // The runtime hands back an owned copy the Ok payload keeps.
                TyKind::String => "_copy".to_owned(),
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("map values of {other:?} are not supported yet"),
                    });
                }
            };
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = {ok_value} }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = ((ae_str){{ .ptr = \"key not found\", .len = (int64_t)(sizeof(\"key not found\") - 1), .owned = false }}) }} }} }})"
            );
            let (prefix, prepare, lookup) = match value_ty {
                TyKind::Float(FloatTy::F64) => (
                    "int64_t _bits = 0; double _value = 0.0;",
                    "memcpy(&_value, &_bits, sizeof _value); ",
                    format!("ae_map_lookup({map}, {key}, &_bits)"),
                ),
                TyKind::String => (
                    "ae_str _copy = {0};",
                    "",
                    format!("ae_maps_get_copy({map}, {key}, &_copy)"),
                ),
                _ => ("int64_t _bits = 0;", "", format!("ae_map_lookup({map}, {key}, &_bits)")),
            };
            let _ = writeln!(
                out,
                "    {{ {prefix} if ({lookup}) {{ {prepare}{dest_expr} = {ok}; }} else {{ {dest_expr} = {err}; }} }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "map_has" => {
            let (map, _key_ty, _value_ty) = map_operand(body, &args[0], types, def_map)?;
            let key = emit_operand(body, &args[1], types, def_map)?;
            let family = map_family(types, map_id_of(body, types, &args[0])?);
            finish_value(out, body, types, destination, target, &format!("{family}_has({map}, {key})"))
        }
        "map_remove" => {
            let (map, _key_ty, _value_ty) = map_operand(body, &args[0], types, def_map)?;
            let key = emit_operand(body, &args[1], types, def_map)?;
            let family = map_family(types, map_id_of(body, types, &args[0])?);
            finish_value(out, body, types, destination, target, &format!("{family}_remove({map}, {key})"))
        }
        "map_inc" => {
            if args.len() != 3 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "map_inc needs a map, a key and a delta".to_owned(),
                });
            }
            let (map, _key_ty, value_ty) = map_operand(body, &args[0], types, def_map)?;
            let key = emit_operand(body, &args[1], types, def_map)?;
            let delta = emit_operand(body, &args[2], types, def_map)?;
            let call = match value_ty {
                TyKind::Int(_) => format!("ae_map_inc({map}, {key}, (int64_t)({delta}))"),
                TyKind::Float(FloatTy::F64) => {
                    format!("ae_map_inc_f64({map}, {key}, (double)({delta}))")
                }
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("map values of {other:?} are not supported yet"),
                    });
                }
            };
            finish_value(out, body, types, destination, target, &call)
        }
        "keys" | "map_keys" => {
            let (map, key_ty, _value_ty) = map_operand(body, &args[0], types, def_map)?;
            if key_ty != TyKind::String {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("map keys of {key_ty:?} are not supported yet"),
                });
            }
            let family = map_family(types, map_id_of(body, types, &args[0])?);
            finish_value(out, body, types, destination, target, &format!("{family}_keys({map})"))
        }
        // `values(m)`: a fresh vector in key byte order; the value kind picks
        // the accessor (the scalar map stores f64 as bits).
        "map_values" => {
            let (map, _key_ty, value_ty) = map_operand(body, &args[0], types, def_map)?;
            let call = match value_ty {
                TyKind::Int(_) => format!("ae_map_values({map})"),
                TyKind::Float(FloatTy::F64) => format!("ae_map_values_f64({map})"),
                TyKind::String => format!("ae_maps_values({map})"),
                other => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("map values of {other:?} are not supported yet"),
                    });
                }
            };
            finish_value(out, body, types, destination, target, &call)
        }
        "shared_new" => {
            let arg = args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: "shared_new needs a value".to_owned(),
            })?;
            let value_ty = types
                .infer_operand_ty(body, arg)
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "shared_new value has no inferable type".to_owned(),
                })?;
            let c_ty = types.c_type(value_ty);
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ {c_ty} _tmp = {value}; {dest_expr} = ae_shared_new(&_tmp, sizeof({c_ty})); }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "shared_get" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let c_ty = types.c_type(dest_ty.unwrap_or(TyKind::Int(IntTy::I64)));
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(out, "    {dest_expr} = (*(({c_ty} *)(({handle}).box)));");
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "shared_set" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "shared_set needs a handle and a value".to_owned(),
                });
            }
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let value_ty = types
                .infer_operand_ty(body, &args[1])
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "shared_set value has no inferable type".to_owned(),
                })?;
            let c_ty = types.c_type(value_ty);
            let value = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let _ = writeln!(
                out,
                "    {{ {c_ty} _tmp = {value}; *(({c_ty} *)(({handle}).box)) = _tmp; }}"
            );
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "mutex_new" => {
            finish_value(out, body, types, destination, target, "ae_mutex_new()")
        }
        "mutex_lock" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_mutex_lock({handle})"))
        }
        "exec_new" => {
            finish_value(out, body, types, destination, target, "ae_exec_new()")
        }
        "exec_run" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_exec_run({handle})"))
        }
        "task_yield" => {
            out.push_str("    ae_task_yield();\n");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "task_spawn" | "scope_spawn" | "pool_spawn" => {
            if args.len() < 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs a handle and a callable"),
                });
            }
            let callable = match &args[1] {
                Operand::Constant(c) => match &c.value {
                    ConstValue::FnDef(id) => *id,
                    other => {
                        return Err(CodegenError::UnsupportedFeature {
                            body_name: body.name.clone(),
                            detail: format!("{name} callable constant {other:?} is not supported"),
                        });
                    }
                },
                _ => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: format!("{name} needs a closure literal"),
                    });
                }
            };
            if !types.task_spawns.contains_key(&callable) {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("no recorded context for task callable DefId({})", callable.0),
                });
            }
            let id = callable.0;
            let ctx = format!("ae_task_ctx_{id}");
            let entry = format!("ae_task_entry_{id}");
            let spawn_fn = match name {
                "task_spawn" => "ae_task_spawn",
                "scope_spawn" => "ae_scope_spawn",
                _ => "ae_pool_spawn",
            };
            let executor = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let mut text = format!(
                "    {{ {ctx} *_ctx = ({ctx} *)malloc(sizeof * _ctx);\n"
            );
            for (index, op) in args[2..].iter().enumerate() {
                let value = emit_operand(body, op, types, def_map)?;
                text.push_str(&format!("      _ctx->f{index} = {value};\n"));
            }
            text.push_str(&format!(
                "      {spawn_fn}({executor}, {entry}, (void *)_ctx); }}"
            ));
            let _ = writeln!(out, "{text}");
            finish_value(out, body, types, destination, target, "((ae_unit_t){ 0 })")
        }
        "scope_new" => {
            finish_value(out, body, types, destination, target, "ae_scope_new()")
        }
        "pool_new" => {
            let workers = arg_exprs.first().map(String::as_str).unwrap_or("1");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_pool_new((int64_t)({workers}))"),
            )
        }
        "pool_join" => {
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_pool_join({handle})"))
        }
        "thread_spawn" => {
            if args.is_empty() {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "thread_spawn needs a callable".to_owned(),
                });
            }
            let callable_ty = args.last().and_then(|op| types.infer_operand_ty(body, op));
            let dest_ty = types.infer_place_ty(body, destination);
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            // A `fn() -> T` value spawns through a signature-wide context:
            // the pointer rides the context and the trampoline calls through
            // it. A closure literal names its own lifted function instead.
            if let Some(TyKind::Fn(sig)) = callable_ty {
                let callable = args.last().map(|op| emit_operand(body, op, types, def_map)).transpose()?;
                let callable = callable.unwrap_or_else(|| "0".to_owned());
                let ctx = format!("ae_thread_fncall_{sig}");
                let entry = format!("ae_thread_entry_f{sig}");
                let mut text = format!("    {{ {ctx} *_ctx = ({ctx} *)malloc(sizeof * _ctx);\n");
                text.push_str(&format!("      _ctx->fn = {callable};\n"));
                text.push_str(&format!(
                    "      {dest_expr} = ae_thread_spawn_ctx({entry}, (void *)_ctx);\n      if (!{dest_expr}) ae_trap(\"out of memory\"); }}"
                ));
                let _ = writeln!(out, "{text}");
                if let Some(next_bb) = target {
                    let _ = writeln!(out, "    goto bb{};", next_bb.0);
                } else {
                    out.push_str("    ae_trap(\"diverging call returned\");\n");
                }
                return Ok(());
            }
            let callable = match args.last() {
                Some(Operand::Constant(c)) => match &c.value {
                    ConstValue::FnDef(id) => *id,
                    other => {
                        return Err(CodegenError::UnsupportedFeature {
                            body_name: body.name.clone(),
                            detail: format!("thread_spawn callable constant {other:?} is not supported"),
                        });
                    }
                },
                _ => {
                    return Err(CodegenError::UnsupportedFeature {
                        body_name: body.name.clone(),
                        detail: "thread_spawn needs a closure literal".to_owned(),
                    });
                }
            };
            if !types.thread_spawns.contains_key(&callable) {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("no recorded context for thread callable DefId({})", callable.0),
                });
            }
            let id = callable.0;
            let ctx = format!("ae_thread_ctx_{id}");
            let entry = format!("ae_thread_entry_{id}");
            let mut text = format!(
                "    {{ {ctx} *_ctx = ({ctx} *)malloc(sizeof * _ctx);\n"
            );
            for (index, op) in args[..args.len() - 1].iter().enumerate() {
                let value = emit_operand(body, op, types, def_map)?;
                text.push_str(&format!("      _ctx->f{index} = {value};\n"));
            }
            text.push_str(&format!(
                "      {dest_expr} = ae_thread_spawn_ctx({entry}, (void *)_ctx);\n      if (!{dest_expr}) ae_trap(\"out of memory\"); }}"
            ));
            let _ = writeln!(out, "{text}");
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "thread_wait" => {
            if args.len() != 1 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "thread_wait needs a handle".to_owned(),
                });
            }
            let handle = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let dest_ty = types.infer_place_ty(body, destination);
            let ret_c = types.c_type(dest_ty.unwrap_or(TyKind::Unit));
            let dest_expr = emit_place(body, destination, types, dest_ty)?;
            let _ = writeln!(
                out,
                "    {{ ae_thread_slot *_slot = {handle};\n      if (!_slot) ae_trap(\"use of a moved thread handle\");\n      if (!ae_thread_join(_slot->native)) ae_trap(\"thread join failed\");\n      {dest_expr} = *(({ret_c} *)_slot->ctx);\n      free(_slot->ctx);\n      free(_slot); }}"
            );
            for release in string_temp_releases(body, args) {
                let _ = writeln!(out, "    {release};");
            }
            if let Some(next_bb) = target {
                let _ = writeln!(out, "    goto bb{};", next_bb.0);
            } else {
                out.push_str("    ae_trap(\"diverging call returned\");\n");
            }
            Ok(())
        }
        "sqrt" | "floor" | "ceil" | "round" | "exp" | "log" | "sin" | "cos" | "abs" => {
            let arg = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let symbol = if name == "abs" { "fabs" } else { name };
            finish_value(out, body, types, destination, target, &format!("{symbol}((double)({arg}))"))
        }
        "pow" | "atan2" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let symbol = name;
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("(double)({symbol}((double)({a}), (double)({b})))"),
            )
        }
        "min" | "max" => {
            let a = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let b = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_f64_{name}((double)({a}), (double)({b}))"),
            )
        }
        "split" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "split needs text and a separator".to_owned(),
                });
            }
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let sep = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_vec_split({text}, {sep}, (size_t){line}, (size_t){column})"),
            )
        }
        "lines" => {
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_vec_lines({text})"))
        }
        "utf8_len" => {
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_utf8_len({text})"))
        }
        "utf8_prefix" => {
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            let count = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            finish_value(
                out,
                body,
                types,
                destination,
                target,
                &format!("ae_utf8_prefix({text}, (int64_t)({count}), (size_t){line}, (size_t){column})"),
            )
        }
        "trim" => {
            let text = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("ae_str_trim({text})"))
        }
        "ptr_offset" | "byte_offset" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("{name} needs a pointer and a count"),
                });
            }
            let base = emit_operand(body, &args[0], types, def_map)?;
            let count = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let call = if name == "byte_offset" {
                format!("((void *)((char *)({base}) + (int64_t)({count})))")
            } else {
                let pointee = match types.infer_operand_ty(body, &args[0]) {
                    Some(TyKind::Ptr(id) | TyKind::PtrMut(id)) => types.pointees.get(&id).copied(),
                    _ => None,
                };
                let pointee = pointee.ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "ptr_offset pointer has no known pointee type".to_owned(),
                })?;
                let c_pointee = types.c_type(pointee);
                format!(
                    "((void *)((char *)({base}) + (int64_t)({count}) * (int64_t)sizeof({c_pointee})))"
                )
            };
            finish_value(out, body, types, destination, target, &call)
        }
        "ptr_cast" | "ptr_cast_mut" => {
            // Both pointer kinds are `void *` in this backend, so a
            // reinterpretation is the same address with no runtime step.
            let value = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("((void *){value})"))
        }
        "ptr_null" => {
            // `ptr::null[T]()`: every pointer is `void *` here, so the null
            // constant is the whole story. `is_null` is the only operation
            // that reads it.
            finish_value(out, body, types, destination, target, "((void *)0)")
        }
        "ptr_is_null" => {
            let pointer = arg_exprs.first().map(String::as_str).unwrap_or("0");
            finish_value(out, body, types, destination, target, &format!("({pointer} == NULL)"))
        }
        "ptr_drop_in_place" => {
            // The pointer is `void *`; the pointee type decides which release
            // helper runs, exactly like a drop of a local of that type. A
            // scalar pointee has nothing to release.
            let pointer = emit_operand(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "ptr_drop_in_place needs a pointer".to_owned(),
                })?,
                types,
                def_map,
            )?;
            let pointee = match types.infer_operand_ty(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "ptr_drop_in_place needs a pointer".to_owned(),
                })?,
            ) {
                Some(TyKind::Ptr(id) | TyKind::PtrMut(id)) => types.pointees.get(&id).copied(),
                _ => None,
            };
            let call = match pointee {
                Some(TyKind::String) => format!("ae_str_release((ae_str *)({pointer}))"),
                Some(TyKind::Vector(_)) => format!("ae_vec_release((ae_vec *)({pointer}))"),
                Some(TyKind::MapOf(id)) => {
                    let family = map_family(types, id);
                    format!("{family}_release(({family} *)({pointer}))")
                }
                Some(TyKind::Struct(id)) if types.structs.contains_key(&id) => {
                    format!("ae_rel_struct_{id}((ae_struct_{id} *)({pointer}))")
                }
                Some(TyKind::Enum(_, id)) if types.enums.contains_key(&id) => {
                    format!("ae_rel_enum_{id}((ae_enum_{id} *)({pointer}))")
                }
                // A scalar (or an unknown pointee) has no owned state.
                _ => format!("((void)({pointer}))"),
            };
            finish_value(out, body, types, destination, target, &format!("({call}, (int64_t)0)"))
        }
        "array_index" => {
            // A fixed array's length is part of its type, so only an index the
            // frontend could not prove in range reaches this call (M2.10).
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "array_index needs an index and a length".to_owned(),
                });
            }
            let index = emit_operand(body, &args[0], types, def_map)?;
            let len = emit_operand(body, &args[1], types, def_map)?;
            let call = format!(
                "((int64_t)ae_array_index((int64_t)({index}), (size_t)({len}), (size_t){line}, (size_t){column}))"
            );
            finish_value(out, body, types, destination, target, &call)
        }
        "ptr_write" => {
            // `ptr_write(pointer, value)` stores through a raw pointer inside
            // `unsafe`. The pointee type selects the C cast, exactly like the
            // pointer-deref assignment the MIR lowering already produces for
            // `*p = v`.
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "ptr_write needs a pointer and a value".to_owned(),
                });
            }
            let pointer = emit_operand(body, &args[0], types, def_map)?;
            let value = emit_operand(body, &args[1], types, def_map)?;
            let pointee = match types.infer_operand_ty(body, &args[0]) {
                Some(TyKind::Ptr(id) | TyKind::PtrMut(id)) => types.pointees.get(&id).copied(),
                _ => None,
            };
            let c_pointee = pointee.map(c_type_name).unwrap_or_else(|| "int64_t".to_owned());
            let _ = writeln!(out, "    *(({c_pointee} *)({pointer})) = {value};");
            finish_value(out, body, types, destination, target, "((int64_t)0)")
        }
        other => Err(CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("intrinsic '{other}' is not supported by the pure C backend yet"),
        }),
    }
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
        "ae_std_alloc" | "ae_std_free" | "ae_std_alloc_aligned" | "ae_std_free_aligned"
            | "ae_extern_probe" | "ae_exposure_trampoline"
            | "ae_borrowed_probe" | "ae_owned_probe" | "ae_callback_probe"
            | "ae_callback_register" | "ae_callback_invoke" | "ae_callback_unregister"
            | "ae_callback_registered" | "ae_f64_bits" | "ae_bits_f64"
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
