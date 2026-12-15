//! Trait-object construction and dynamic calls.

use std::fmt::Write as _;

use ae_mir::{ConstValue, Operand};

use super::IntrinsicCall;
use crate::CodegenError;
use crate::types::ModuleTypes;

pub(super) fn emit(
    call: IntrinsicCall<'_>,
    types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    match call.name {
        "dyn_cast" => emit_cast(&call, types, out),
        "dyn_call" => emit_call(&call, types, out),
        other => Err(CodegenError::UnsupportedFeature {
            body_name: call.body.name.clone(),
            detail: format!("intrinsic '{other}' is not a trait-object operation"),
        }),
    }
}

fn emit_cast(
    call: &IntrinsicCall<'_>,
    types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    let vtid = const_index(call, 1)?;
    if !types.dyn_vtables.contains_key(&vtid) {
        return Err(CodegenError::UnsupportedFeature {
            body_name: call.body.name.clone(),
            detail: format!("vtable {vtid} is not carried on the module"),
        });
    }
    let value = operand_expr(call, 0)?;
    let dest_ty = types.infer_place_ty(call.body, call.destination);
    let dest = super::super::expr::emit_place(call.body, call.destination, types, dest_ty)?;
    let _ = writeln!(out, "    {dest} = ae_dyn_new_{vtid}({value});");
    finish(call, out);
    Ok(())
}

fn emit_call(
    call: &IntrinsicCall<'_>,
    types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    let tid = const_index(call, 1)?;
    let mid = const_index(call, 2)?;
    let receiver = operand_expr(call, 0)?;
    let dest_ty = types.infer_place_ty(call.body, call.destination);
    let dest = super::super::expr::emit_place(call.body, call.destination, types, dest_ty)?;
    let (line, column) = call
        .span
        .as_ref()
        .map(|span| (span.line, span.column))
        .unwrap_or((0, 0));
    let mut args = vec!["ae_receiver->data".to_owned()];
    args.extend(call.arg_exprs.iter().skip(3).cloned());
    out.push_str("    {\n");
    let _ = writeln!(
        out,
        "        AeDynObj *ae_receiver = (AeDynObj *)({receiver});"
    );
    let _ = writeln!(
        out,
        "        if (!ae_receiver) ae_fail_at(\"use of moved trait object\", {line}, {column});"
    );
    let _ = writeln!(
        out,
        "        {dest} = ((const ae_vt_{tid} *)ae_receiver->vt)->m{mid}({});",
        args.join(", ")
    );
    out.push_str("    }\n");
    finish(call, out);
    Ok(())
}

fn operand_expr(call: &IntrinsicCall<'_>, index: usize) -> Result<String, CodegenError> {
    call.arg_exprs
        .get(index)
        .cloned()
        .ok_or_else(|| CodegenError::UnsupportedFeature {
            body_name: call.body.name.clone(),
            detail: format!("intrinsic '{}' is missing operand {index}", call.name),
        })
}

fn const_index(call: &IntrinsicCall<'_>, index: usize) -> Result<usize, CodegenError> {
    let operand = call
        .args
        .get(index)
        .ok_or_else(|| CodegenError::UnsupportedFeature {
            body_name: call.body.name.clone(),
            detail: format!("intrinsic '{}' is missing operand {index}", call.name),
        })?;
    let Operand::Constant(constant) = operand else {
        return Err(CodegenError::UnsupportedFeature {
            body_name: call.body.name.clone(),
            detail: format!("intrinsic '{}' operand {index} is not a constant", call.name),
        });
    };
    let ConstValue::Int(value) = &constant.value else {
        return Err(CodegenError::UnsupportedFeature {
            body_name: call.body.name.clone(),
            detail: format!(
                "intrinsic '{}' operand {index} is not an integer constant",
                call.name
            ),
        });
    };
    usize::try_from(*value).map_err(|_| CodegenError::UnsupportedFeature {
        body_name: call.body.name.clone(),
        detail: format!("intrinsic '{}' operand {index} is negative", call.name),
    })
}

fn finish(call: &IntrinsicCall<'_>, out: &mut String) {
    if let Some(target) = call.target {
        let _ = writeln!(out, "    goto bb{};", target.0);
    } else {
        out.push_str("    ae_trap(\"diverging call returned\");\n");
    }
}
