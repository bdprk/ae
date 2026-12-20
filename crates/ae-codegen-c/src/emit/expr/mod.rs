//! Expression, place, operand and rvalue emission.
//!
//! Everything that turns a MIR operand, place or rvalue into a C expression.

mod containers;
mod operands;
mod place;
mod rvalue;

use std::fmt::Write as _;

use ae_mir::{Body, Operand, Place};
use ae_ty::TyKind;

use crate::CodegenError;
use crate::types::ModuleTypes;

pub(super) use containers::{
    cursor_operand, map_family, map_id_of, map_operand, slice_operand, slice_view_of_place,
    vector_operand,
};
pub(super) use operands::{emit_operand, emit_owned_operand};
pub(super) use place::{emit_place, emit_place_at};
pub(super) use rvalue::emit_rvalue;

/// Assign a value-producing intrinsic's result and continue at its target.
pub(super) fn finish_value(
    out: &mut String,
    body: &Body,
    types: &ModuleTypes,
    destination: &Place,
    target: Option<ae_mir::BasicBlockId>,
    value: &str,
) -> Result<(), CodegenError> {
    let dest_ty = types.infer_place_ty(body, destination);
    let dest_expr = emit_place(body, destination, types, dest_ty)?;
    let _ = writeln!(out, "    {dest_expr} = {value};");
    if let Some(next_bb) = target {
        let _ = writeln!(out, "    goto bb{};", next_bb.0);
    } else {
        out.push_str("    ae_trap(\"diverging call returned\");\n");
    }
    Ok(())
}

/// String operands the lowering materialized as private temporaries are the
/// sole owner of their buffer; a read-only intrinsic does not take them, so
/// they are released right after the call. A zeroed (moved) slot is a no-op.
pub(super) fn string_temp_releases(body: &Body, args: &[Operand]) -> Vec<String> {
    let mut releases = Vec::new();
    for op in args {
        if let Operand::Copy(place) = op
            && place.projection.is_empty()
            && let Some(decl) = body.local_decl(place.local)
            && decl.kind == ae_mir::LocalKind::Temp
            && matches!(decl.ty, TyKind::String | TyKind::StrView)
        {
            releases.push(format!("ae_str_release(&(_{}))", place.local.0));
        }
    }
    releases
}

/// Like [`finish_value`], but releases the given temporaries after the
/// result is stored and before the branch.
pub(super) fn finish_value_releasing(
    out: &mut String,
    body: &Body,
    types: &ModuleTypes,
    destination: &Place,
    target: Option<ae_mir::BasicBlockId>,
    value: &str,
    releases: &[String],
) -> Result<(), CodegenError> {
    let dest_ty = types.infer_place_ty(body, destination);
    let dest_expr = emit_place(body, destination, types, dest_ty)?;
    let _ = writeln!(out, "    {dest_expr} = {value};");
    for release in releases {
        let _ = writeln!(out, "    {release};");
    }
    if let Some(next_bb) = target {
        let _ = writeln!(out, "    goto bb{};", next_bb.0);
    } else {
        out.push_str("    ae_trap(\"diverging call returned\");\n");
    }
    Ok(())
}
