//! Expression, place, operand and rvalue emission.
//!
//! Everything that turns a MIR operand, place or rvalue into a C expression.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ae_mir::{
    AggregateKind, BinOp, Body, ConstValue, Operand, Place, ProjectionElem, Rvalue, UnOp,
};
use ae_ty::{DefId, FloatTy, IntTy, TyKind};

use crate::CodegenError;
use crate::types::{ModuleTypes, int_c_bounds};

/// The C family carrying a map with this interned value type: a string value
/// uses the `ae_maps` family, both scalar widths the shared `ae_map` header
/// (the pure runtime stores scalar values as 64-bit bits).
pub(super) fn map_family(types: &ModuleTypes, id: usize) -> &'static str {
    match types.map_types(id).map(|(_, value)| value) {
        Some(TyKind::String) => "ae_maps",
        _ => "ae_map",
    }
}

/// The interned map id behind a map operand (a value place or a borrow-typed
/// local), for the call sites that only need the family.
pub(super) fn map_id_of(body: &Body, types: &ModuleTypes, op: &Operand) -> Result<usize, CodegenError> {
    match types.infer_operand_ty(body, op) {
        Some(TyKind::MapOf(id) | TyKind::MapRef(id)) => Ok(id),
        other => Err(CodegenError::UnsupportedType {
            body_name: body.name.clone(),
            detail: format!("expected a map operand, found {other:?}"),
        }),
    }
}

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

pub(super) fn emit_place(
    body: &Body,
    place: &Place,
    types: &ModuleTypes,
    deref_pointee_ty: Option<TyKind>,
) -> Result<String, CodegenError> {
    let base_decl = body
        .local_decl(place.local)
        .ok_or_else(|| CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("local _{} out of bounds", place.local.0),
        })?;

    let mut expr = format!("_{}", place.local.0);
    let mut cur_ty = Some(base_decl.ty);
    let mut active_variant: Option<usize> = None;

    for (idx, elem) in place.projection.iter().enumerate() {
        let is_last = idx + 1 == place.projection.len();
        match elem {
            ProjectionElem::Downcast(v) => {
                active_variant = Some(*v);
            }
            ProjectionElem::Field(fidx) => match cur_ty {
                Some(TyKind::Struct(id)) => {
                    expr = format!("({expr}.f{fidx})");
                    cur_ty = types
                        .structs
                        .get(&id)
                        .and_then(|fs| fs.get(*fidx))
                        .and_then(|t| *t);
                }
                Some(TyKind::Closure(id)) => {
                    expr = format!("({expr}.f{fidx})");
                    cur_ty = types
                        .closures
                        .get(&id)
                        .and_then(|fs| fs.get(*fidx))
                        .and_then(|t| *t);
                }
                Some(TyKind::Enum(_, id)) => {
                    let v = active_variant.unwrap_or(0);
                    expr = format!("({expr}.u.v{v}.f{fidx})");
                    cur_ty = types
                        .enums
                        .get(&id)
                        .and_then(|vs| vs.get(&v))
                        .and_then(|fs| fs.get(*fidx))
                        .and_then(|t| *t);
                }
                other => {
                    return Err(CodegenError::UnsupportedType {
                        body_name: body.name.clone(),
                        detail: format!("cannot project Field({fidx}) on {other:?}"),
                    });
                }
            },
            ProjectionElem::Index(idx_local) => match cur_ty {
                Some(TyKind::ArrayOf(elem_id, len)) => {
                    expr = format!("({expr}.data[(size_t)_{}])", idx_local.0);
                    cur_ty = types.arrays.get(&(elem_id, len)).and_then(|t| *t);
                }
                Some(TyKind::SliceMut(elem_id)) => {
                    let elem =
                        types
                            .slice_elem(elem_id)
                            .ok_or_else(|| CodegenError::UnsupportedFeature {
                                body_name: body.name.clone(),
                                detail: format!(
                                    "slice element type for id {elem_id} is not carried on the body"
                                ),
                            })?;
                    let c_ty = types.c_type(elem);
                    expr = format!(
                        "(*(({c_ty} *)ae_slice_at_mut(&{expr}, (int64_t)_{}, (size_t)0, (size_t)0)))",
                        idx_local.0
                    );
                    cur_ty = Some(elem);
                }
                other => {
                    return Err(CodegenError::UnsupportedType {
                        body_name: body.name.clone(),
                        detail: format!("cannot index into {other:?}"),
                    });
                }
            },
            ProjectionElem::Deref => {
                // A view-typed result (ADR-0245): the deref of a pointer to a
                // container is the slot's own address seen through the borrow
                // type — the header must not be copied, so no read at all.
                // This decision precedes the pointee lookup, which would
                // otherwise hand back the owned twin.
                let expected = if is_last { deref_pointee_ty } else { None };
                if let Some(TyKind::VectorRef(_)) = expected {
                    expr = format!("((ae_vec *)({expr}))");
                    cur_ty = expected;
                    continue;
                }
                if let Some(TyKind::MapRef(id)) = expected {
                    let family = map_family(types, id);
                    expr = format!("(({family} *)({expr}))");
                    cur_ty = expected;
                    continue;
                }
                // A reference deref knows its pointee from the type; a raw
                // pointer uses the type the caller inferred for the place.
                let reference_pointee = match cur_ty {
                    Some(TyKind::StructRef(sid) | TyKind::StructMut(sid)) => Some(TyKind::Struct(sid)),
                    Some(TyKind::VectorRef(id)) => Some(TyKind::Vector(id)),
                    Some(TyKind::Ptr(id) | TyKind::PtrMut(id)) => types.pointees.get(&id).copied(),
                    _ => None,
                };
                let target_ty = reference_pointee.or(expected);
                let pointee = target_ty.ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "cannot dereference pointer without known pointee type".to_owned(),
                })?;
                let c_ty = types.c_type(pointee);
                expr = format!("(*(({c_ty} *)({expr})))");
                cur_ty = Some(pointee);
            }
        }
    }

    Ok(expr)
}

/// Renders an operand that a consuming operation (concatenation, vector
/// element store) takes ownership of. A moved value transfers ownership; a
/// borrowed read (field, element, view) is copied into a fresh owned buffer
/// for strings so the consumer never touches the owner's bytes; a literal is
/// static and needs neither.
pub(super) fn emit_owned_operand(
    body: &Body,
    op: &Operand,
    types: &ModuleTypes,
    def_map: &BTreeMap<DefId, String>,
) -> Result<String, CodegenError> {
    match op {
        Operand::Move(place) if types.infer_place_ty(body, place) == Some(TyKind::String) => {
            let expr = emit_place(body, place, types, Some(TyKind::String))?;
            Ok(format!("ae_str_take(&{expr})"))
        }
        Operand::Copy(place)
            if matches!(
                types.infer_place_ty(body, place),
                Some(TyKind::String | TyKind::StrView)
            ) =>
        {
            let expr = emit_place(body, place, types, None)?;
            Ok(format!("ae_str_clone({expr})"))
        }
        _ => emit_operand(body, op, types, def_map),
    }
}

/// Resolves the vector behind an operand: the C expression that points at its
/// header (`ae_vec *`) and its element type.
pub(super) fn vector_operand(
    body: &Body,
    op: &Operand,
    types: &ModuleTypes,
    _def_map: &BTreeMap<DefId, String>,
) -> Result<(String, TyKind), CodegenError> {
    let place = match op {
        Operand::Copy(place) | Operand::Move(place) => place,
        Operand::Constant(c) => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("vector operand cannot be a constant {:?}", c.value),
            });
        }
    };
    let vec_ty = types.infer_place_ty(body, place).ok_or_else(|| {
        CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: "vector operand has no inferable type".to_owned(),
        }
    })?;
    let (id, borrowed) = match vec_ty {
        TyKind::Vector(id) => (id, false),
        TyKind::VectorRef(id) => (id, true),
        other => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("expected a vector operand, found {other:?}"),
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
    let expr = emit_place(body, place, types, Some(vec_ty))?;
    let ptr = if borrowed { expr } else { format!("(&{expr})") };
    Ok((ptr, elem))
}

/// Builds an `ae_slice` view over a place that holds a vector, an array, or
/// another slice, with the element type. The storage stays with the source.
pub(super) fn slice_view_of_place(
    body: &Body,
    place: &Place,
    types: &ModuleTypes,
) -> Result<(String, TyKind), CodegenError> {
    let ty = types.infer_place_ty(body, place).ok_or_else(|| {
        CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: "slice source has no inferable type".to_owned(),
        }
    })?;
    let expr = emit_place(body, place, types, Some(ty))?;
    let (view, elem) = match ty {
        TyKind::Vector(id) | TyKind::VectorRef(id) => {
            let elem = types.vector_elem(id).ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("vector element type for id {id} is not carried on the body"),
            })?;
            let c_elem = types.c_type(elem);
            let arrow = if matches!(ty, TyKind::VectorRef(_)) { "->" } else { "." };
            (
                format!(
                    "ae_slice_view({expr}{arrow}data, {expr}{arrow}len, (int64_t)sizeof({c_elem}))"
                ),
                elem,
            )
        }
        TyKind::ArrayOf(elem_id, len) => {
            let elem = types
                .arrays
                .get(&(elem_id, len))
                .and_then(|t| *t)
                .ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("array element type for ({elem_id}, {len}) is not known"),
                })?;
            let c_elem = types.c_type(elem);
            (
                format!("ae_slice_view({expr}.data, (int64_t){len}, (int64_t)sizeof({c_elem}))"),
                elem,
            )
        }
        TyKind::Slice(id) | TyKind::SliceMut(id) => {
            let elem = types.slice_elem(id).ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("slice element type for id {id} is not carried on the body"),
            })?;
            (expr, elem)
        }
        other => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("slice source type {other:?} is not supported yet"),
            });
        }
    };
    Ok((view, elem))
}

/// Resolves the slice behind an operand: the C expression naming the view
/// and its element type.
pub(super) fn slice_operand(
    body: &Body,
    op: &Operand,
    types: &ModuleTypes,
    _def_map: &BTreeMap<DefId, String>,
) -> Result<(String, TyKind), CodegenError> {
    let place = match op {
        Operand::Copy(place) | Operand::Move(place) => place,
        Operand::Constant(c) => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("slice operand cannot be a constant {:?}", c.value),
            });
        }
    };
    slice_view_of_place(body, place, types)
}

/// Resolves the token cursor behind an operand.
pub(super) fn cursor_operand(
    body: &Body,
    op: &Operand,
    types: &ModuleTypes,
    _def_map: &BTreeMap<DefId, String>,
) -> Result<String, CodegenError> {
    let place = match op {
        Operand::Copy(place) | Operand::Move(place) => place,
        Operand::Constant(c) => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("token cursor cannot be a constant {:?}", c.value),
            });
        }
    };
    match types.infer_place_ty(body, place) {
        Some(TyKind::Tokens) => emit_place(body, place, types, Some(TyKind::Tokens)),
        other => Err(CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("expected a token cursor operand, found {other:?}"),
        }),
    }
}

/// Resolves the map behind an operand: the map expression, its key type and
/// its value type.
pub(super) fn map_operand(
    body: &Body,
    op: &Operand,
    types: &ModuleTypes,
    _def_map: &BTreeMap<DefId, String>,
) -> Result<(String, TyKind, TyKind), CodegenError> {
    let place = match op {
        Operand::Copy(place) | Operand::Move(place) => place,
        Operand::Constant(c) => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("map operand cannot be a constant {:?}", c.value),
            });
        }
    };
    let ty = types.infer_place_ty(body, place).ok_or_else(|| {
        CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: "map operand has no inferable type".to_owned(),
        }
    })?;
    let id = match ty {
        TyKind::MapOf(id) => id,
        // A borrow-typed local already is the `const ae_map *` (ADR-0245);
        // the map calls take it directly, no address-of.
        TyKind::MapRef(id) => {
            let expr = emit_place(body, place, types, Some(ty))?;
            let (key, value) = types.map_types(id).ok_or_else(|| CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("map types for id {id} are not carried on the body"),
            })?;
            return Ok((expr, key, value));
        }
        other => {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("expected a map operand, found {other:?}"),
            });
        }
    };
    let (key, value) = types.map_types(id).ok_or_else(|| CodegenError::UnsupportedFeature {
        body_name: body.name.clone(),
        detail: format!("map types for id {id} are not carried on the body"),
    })?;
    // The receiver travels as the final C argument: a value place takes the
    // address here, a borrow-typed place already is the pointer (ADR-0245).
    let expr = emit_place(body, place, types, Some(ty))?;
    Ok((format!("&{expr}"), key, value))
}

pub(super) fn emit_operand(
    body: &Body,
    op: &Operand,
    types: &ModuleTypes,
    def_map: &BTreeMap<DefId, String>,
) -> Result<String, CodegenError> {
    match op {
        Operand::Copy(place) => {
            let ty = types.infer_place_ty(body, place);
            emit_place(body, place, types, ty)
        }
        // A move transfers ownership: leave the source slot empty so its
        // conservative release (or any later one) frees nothing twice.
        Operand::Move(place) => {
            let ty = types.infer_place_ty(body, place);
            let expr = emit_place(body, place, types, ty)?;
            match ty {
                Some(TyKind::String) => Ok(format!("ae_str_take(&{expr})")),
                Some(TyKind::Struct(id)) if types.structs.contains_key(&id) => {
                    Ok(format!("ae_take_struct_{id}(&{expr})"))
                }
                Some(TyKind::Enum(_, id)) if types.enums.contains_key(&id) => {
                    Ok(format!("ae_take_enum_{id}(&{expr})"))
                }
                Some(TyKind::Vector(_)) => Ok(format!("ae_vec_take(&{expr})")),
                Some(TyKind::MapOf(id)) => {
                    let family = map_family(types, id);
                    Ok(format!("{family}_take(&{expr})"))
                }
                Some(TyKind::Thread(_)) => Ok(format!("ae_thread_take(&{expr})")),
                Some(TyKind::Guard) => Ok(format!("ae_guard_take(&{expr})")),
                Some(TyKind::TaskScope) => Ok(format!("ae_task_scope_take(&{expr})")),
                Some(other) if other.owned() => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("moving a {other:?} value is not supported yet"),
                }),
                _ => Ok(expr),
            }
        }
        Operand::Constant(c) => emit_constant(body, &c.value, c.ty, def_map),
    }
}

fn emit_constant(
    body: &Body,
    value: &ConstValue,
    ty: TyKind,
    def_map: &BTreeMap<DefId, String>,
) -> Result<String, CodegenError> {
    match (value, ty) {
        (ConstValue::Unit, TyKind::Unit) => Ok("((ae_unit_t){ 0 })".to_owned()),
        (ConstValue::Bool(b), TyKind::Bool) => Ok(if *b { "true" } else { "false" }.to_owned()),
        (ConstValue::Char(ch), TyKind::Char) => Ok(format!("UINT32_C(0x{:x})", *ch as u32)),
        (ConstValue::Int(v), TyKind::Int(ity)) => emit_int_constant(*v, ity, &body.name),
        (ConstValue::Float(f), TyKind::Float(fty)) => Ok(emit_float_constant(f.to_f64(), fty)),
        (ConstValue::String(s), TyKind::String | TyKind::StrView) => {
            // The literal body already uses C-compatible escapes (the lexer
            // validates the AE set, which is a subset); emitting it raw is
            // what the legacy backend does, so both produce the same bytes.
            // `sizeof` of that literal is the decoded byte length (escapes
            // already applied), and a literal is static: it is never freed.
            Ok(format!(
                "((ae_str){{ .ptr = \"{s}\", .len = (int64_t)(sizeof(\"{s}\") - 1), .owned = false }})"
            ))
        }
        (ConstValue::FnDef(def_id), TyKind::Fn(sig)) => {
            let name = def_map.get(def_id).ok_or_else(|| CodegenError::UnresolvedCall {
                body_name: body.name.clone(),
                def_id: *def_id,
            })?;
            // A function designator converts to the signature's typedef.
            Ok(format!("((ae_fn_t{sig}){name})"))
        }
        (ConstValue::FnDef(def_id), TyKind::Closure(_)) => {
            let name = def_map.get(def_id).ok_or_else(|| CodegenError::UnresolvedCall {
                body_name: body.name.clone(),
                def_id: *def_id,
            })?;
            Ok(format!("((void *){name})"))
        }
        _ => Err(CodegenError::UnsupportedType {
            body_name: body.name.clone(),
            detail: format!("constant {value:?} incompatible with type {ty:?}"),
        }),
    }
}

fn emit_int_constant(v: i128, ity: IntTy, body_name: &str) -> Result<String, CodegenError> {
    if !ity.contains(v) {
        return Err(CodegenError::UnsupportedFeature {
            body_name: body_name.to_owned(),
            detail: format!("integer constant {v} out of range for {ity:?}"),
        });
    }
    let c_ty = ity.c_name();
    if ity.signed() {
        if v == ity.min_value() {
            let (min_expr, _) = int_c_bounds(ity);
            Ok(min_expr.to_owned())
        } else {
            Ok(format!("(({c_ty}){v}LL)"))
        }
    } else {
        Ok(format!("(({c_ty}){v}ULL)"))
    }
}

fn emit_float_constant(val: f64, fty: FloatTy) -> String {
    let suffix = match fty {
        FloatTy::F32 => "f",
        FloatTy::F64 => "",
    };
    if val.is_nan() {
        return "((double)NAN)".to_owned();
    }
    if val.is_infinite() {
        return if val.is_sign_negative() {
            format!("(-({}INFINITY))", if matches!(fty, FloatTy::F32) { "(float)" } else { "(double)" })
        } else {
            format!("({}INFINITY)", if matches!(fty, FloatTy::F32) { "(float)" } else { "(double)" })
        };
    }
    let mut s = format!("{val:?}");
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        s.push_str(".0");
    }
    format!("{s}{suffix}")
}

pub(super) fn emit_rvalue(
    body: &Body,
    rvalue: &Rvalue,
    expected_ty: Option<TyKind>,
    types: &ModuleTypes,
    def_map: &BTreeMap<DefId, String>,
    span: Option<ae_span::Span>,
) -> Result<String, CodegenError> {
    match rvalue {
        Rvalue::Use(op) => emit_operand(body, op, types, def_map),
        Rvalue::Ref { place, .. } | Rvalue::AddressOf(place) => {
            let place_expr = emit_place(body, place, types, None)?;
            Ok(format!("((void *)&({place_expr}))"))
        }
        Rvalue::UnaryOp(op, operand) => {
            let expr = emit_operand(body, operand, types, def_map)?;
            let ty = types.infer_operand_ty(body, operand);
            match (op, ty) {
                (UnOp::Not, Some(TyKind::Bool)) => Ok(format!("(!({expr}))")),
                (UnOp::Not, Some(TyKind::Int(ity))) => {
                    let c_ty = ity.c_name();
                    Ok(format!("(({c_ty})(~({expr})))"))
                }
                (UnOp::Neg, Some(TyKind::Int(ity))) if ity.signed() => {
                    let (line, column) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
                    Ok(format!("ae_neg_{}({expr}, (size_t){line}, (size_t){column})", ity.name()))
                }
                (UnOp::Neg, Some(TyKind::Float(_))) => Ok(format!("(-({expr}))")),
                _ => Err(CodegenError::UnsupportedType {
                    body_name: body.name.clone(),
                    detail: format!("unsupported unary op {op:?} on {ty:?}"),
                }),
            }
        }
        Rvalue::BinaryOp(op, lhs, rhs) => {
            let l_expr = emit_operand(body, lhs, types, def_map)?;
            let r_expr = emit_operand(body, rhs, types, def_map)?;
            let ty = types.infer_operand_ty(body, lhs);
            emit_binary(body, *op, ty, &l_expr, &r_expr, span)
        }
        Rvalue::Cast(kind, operand, target_ty) => {
            let expr = emit_operand(body, operand, types, def_map)?;
            let src_ty = types.infer_operand_ty(body, operand);
            let target_c_ty = types.c_type(*target_ty);
            if matches!(kind, ae_mir::CastKind::Misc) && matches!(src_ty, Some(TyKind::Bool)) {
                return Ok(format!("(({target_c_ty})(({expr}) ? 1 : 0))"));
            }
            // A float-to-integer cast truncates toward zero; non-finite and
            // out-of-range values trap instead of producing garbage (the
            // legacy runtime's per-width trunc contract).
            if matches!(src_ty, Some(TyKind::Float(_)))
                && let TyKind::Int(ity) = target_ty
            {
                let width = ity.name();
                let (line, column) = span
                    .as_ref()
                    .map(|s| (s.line, s.column))
                    .unwrap_or((0, 0));
                return Ok(format!(
                    "ae_f64_to_{width}_trunc((double)({expr}), (size_t){line}, (size_t){column})"
                ));
            }
            // An integer-to-char cast must land on a Unicode scalar value.
            if matches!(src_ty, Some(TyKind::Int(_))) && matches!(target_ty, TyKind::Char) {
                let (line, column) = span.as_ref().map(|s| (s.line, s.column)).unwrap_or((0, 0));
                return Ok(format!(
                    "ae_u32_to_char((uint32_t)({expr}), (size_t){line}, (size_t){column})"
                ));
            }
            Ok(format!("(({target_c_ty})({expr}))"))
        }
        Rvalue::Aggregate(kind, ops) => {
            let mut op_exprs = Vec::with_capacity(ops.len());
            for op in ops {
                op_exprs.push(emit_operand(body, op, types, def_map)?);
            }
            match kind {
                AggregateKind::Struct(id) => {
                    // A struct with a user drop keeps a live flag: a literal
                    // constructs it live, a move takes the flag along, and a
                    // release clears it before calling the user function.
                    let live = types.drop_fns.get(id).map(|(_, _, live)| live.as_str());
                    let mut fields: Vec<String> = op_exprs
                        .iter()
                        .enumerate()
                        .map(|(i, e)| format!(".f{i} = {e}"))
                        .collect();
                    if let Some(live) = live {
                        fields.push(format!(".{live} = true"));
                    }
                    if fields.is_empty() {
                        Ok(format!("((ae_struct_{id}){{ 0 }})"))
                    } else {
                        Ok(format!("((ae_struct_{id}){{ {} }})", fields.join(", ")))
                    }
                }
                AggregateKind::Closure(id) => {
                    if op_exprs.is_empty() {
                        Ok(format!("((ae_closure_{id}){{ 0 }})"))
                    } else {
                        let fields: Vec<String> = op_exprs
                            .iter()
                            .enumerate()
                            .map(|(i, e)| format!(".f{i} = {e}"))
                            .collect();
                        Ok(format!("((ae_closure_{id}){{ {} }})", fields.join(", ")))
                    }
                }
                AggregateKind::Enum(id, variant) => {
                    if op_exprs.is_empty() {
                        Ok(format!("((ae_enum_{id}){{ .tag = {variant} }})"))
                    } else {
                        let fields: Vec<String> = op_exprs
                            .iter()
                            .enumerate()
                            .map(|(i, e)| format!(".f{i} = {e}"))
                            .collect();
                        Ok(format!(
                            "((ae_enum_{id}){{ .tag = {variant}, .u = {{ .v{variant} = {{ {} }} }} }})",
                            fields.join(", ")
                        ))
                    }
                }
                AggregateKind::Array(_, _) => {
                    let arr_ty = expected_ty
                        .or_else(|| types.infer_rvalue_ty(body, rvalue))
                        .ok_or_else(|| CodegenError::UnsupportedType {
                            body_name: body.name.clone(),
                            detail: "cannot determine ArrayOf type for AggregateKind::Array"
                                .to_owned(),
                        })?;
                    let c_ty = types.c_type(arr_ty);
                    if op_exprs.is_empty() {
                        Ok(format!("(({c_ty}){{ 0 }})"))
                    } else {
                        Ok(format!("(({c_ty}){{ .data = {{ {} }} }})", op_exprs.join(", ")))
                    }
                }
                AggregateKind::Tuple => Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "AggregateKind::Tuple is not supported without a tuple TyKind"
                        .to_owned(),
                }),
            }
        }
        Rvalue::Len(place) => {
            let ty = types.infer_place_ty(body, place);
            match ty {
                Some(TyKind::ArrayOf(_, len)) => Ok(format!("((uintptr_t){len}ULL)")),
                Some(TyKind::String | TyKind::StrView) => {
                    let place_expr = emit_place(body, place, types, None)?;
                    Ok(format!("((uintptr_t)ae_str_len({place_expr}))"))
                }
                Some(TyKind::Vector(_)) => {
                    let place_expr = emit_place(body, place, types, None)?;
                    Ok(format!("((uintptr_t)ae_vec_len(&{place_expr}))"))
                }
                Some(TyKind::VectorRef(_)) => {
                    // The view type is the expected type: a deref place emits
                    // the slot's address cast, not a header copy (ADR-0245).
                    let place_expr = emit_place(body, place, types, ty)?;
                    Ok(format!("((uintptr_t)ae_vec_len({place_expr}))"))
                }
                Some(TyKind::MapOf(id)) => {
                    let place_expr = emit_place(body, place, types, None)?;
                    let family = map_family(types, id);
                    Ok(format!("((uintptr_t){family}_len(&{place_expr}))"))
                }
                Some(TyKind::MapRef(id)) => {
                    // A borrowed map operand already is the header pointer.
                    let place_expr = emit_place(body, place, types, ty)?;
                    let family = map_family(types, id);
                    Ok(format!("((uintptr_t){family}_len({place_expr}))"))
                }
                Some(TyKind::Slice(_) | TyKind::SliceMut(_)) => {
                    let place_expr = emit_place(body, place, types, None)?;
                    Ok(format!("((uintptr_t)ae_slice_len({place_expr}))"))
                }
                _ => Err(CodegenError::UnsupportedType {
                    body_name: body.name.clone(),
                    detail: format!("Rvalue::Len requires array or string, found {ty:?}"),
                }),
            }
        }
        Rvalue::Discriminant(place) => {
            let place_expr = emit_place(body, place, types, None)?;
            Ok(format!("((int64_t)({place_expr}.tag))"))
        }
    }
}

fn emit_binary(
    body: &Body,
    op: BinOp,
    ty: Option<TyKind>,
    l: &str,
    r: &str,
    span: Option<ae_span::Span>,
) -> Result<String, CodegenError> {
    let (line, column) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
    if op.is_comparison() {
        let cmp = match op {
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            _ => unreachable!(),
        };
        return Ok(format!("(({l}) {cmp} ({r}))"));
    }

    match ty {
        Some(TyKind::Int(ity)) => {
            let name = ity.name();
            let c_ty = ity.c_name();
            match op {
                BinOp::Add => Ok(format!("ae_add_{name}(({l}), ({r}), (size_t){line}, (size_t){column})")),
                BinOp::Sub => Ok(format!("ae_sub_{name}(({l}), ({r}), (size_t){line}, (size_t){column})")),
                BinOp::Mul => Ok(format!("ae_mul_{name}(({l}), ({r}), (size_t){line}, (size_t){column})")),
                BinOp::Div => Ok(format!("ae_div_{name}(({l}), ({r}), (size_t){line}, (size_t){column})")),
                BinOp::Rem => Ok(format!("ae_rem_{name}(({l}), ({r}), (size_t){line}, (size_t){column})")),
                BinOp::Shl => Ok(format!("ae_shl_{name}(({l}), ({r}), (size_t){line}, (size_t){column})")),
                BinOp::Shr => Ok(format!("ae_shr_{name}(({l}), ({r}), (size_t){line}, (size_t){column})")),
                BinOp::BitAnd => Ok(format!("(({c_ty})(({l}) & ({r})))")),
                BinOp::BitOr => Ok(format!("(({c_ty})(({l}) | ({r})))")),
                BinOp::BitXor => Ok(format!("(({c_ty})(({l}) ^ ({r})))")),
                _ => unreachable!(),
            }
        }
        Some(TyKind::Bool) => match op {
            BinOp::BitAnd => Ok(format!("((bool)(({l}) & ({r})))")),
            BinOp::BitOr => Ok(format!("((bool)(({l}) | ({r})))")),
            BinOp::BitXor => Ok(format!("((bool)(({l}) ^ ({r})))")),
            _ => Err(CodegenError::UnsupportedType {
                body_name: body.name.clone(),
                detail: format!("unsupported binary op {op:?} on Bool"),
            }),
        },
        Some(TyKind::Float(fty)) => match op {
            BinOp::Add => Ok(format!("(({l}) + ({r}))")),
            BinOp::Sub => Ok(format!("(({l}) - ({r}))")),
            BinOp::Mul => Ok(format!("(({l}) * ({r}))")),
            // Zero is a reported failure, never a silent infinity.
            BinOp::Div => {
                let guard = match fty {
                    FloatTy::F32 => "ae_f32_div",
                    FloatTy::F64 => "ae_f64_div",
                };
                Ok(format!("{guard}(({l}), ({r}), (size_t){line}, (size_t){column})"))
            }
            BinOp::Rem => match fty {
                FloatTy::F32 => Ok(format!("fmodf(({l}), ({r}))")),
                FloatTy::F64 => Ok(format!("fmod(({l}), ({r}))")),
            },
            _ => Err(CodegenError::UnsupportedType {
                body_name: body.name.clone(),
                detail: format!("unsupported binary op {op:?} on Float"),
            }),
        },
        other => Err(CodegenError::UnsupportedType {
            body_name: body.name.clone(),
            detail: format!("unsupported binary op {op:?} on {other:?}"),
        }),
    }
}
