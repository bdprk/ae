//! Map intrinsics: construction, lookup, insertion, removal and key/value
//! iteration.

use std::fmt::Write as _;

use ae_ty::{FloatTy, TyKind};

use super::IntrinsicCall;
use crate::emit::expr::{
    emit_operand, emit_place, finish_value, map_family, map_id_of, map_operand,
    string_temp_releases,
};
use crate::CodegenError;
use crate::types::ModuleTypes;

pub(super) fn emit(
    call: IntrinsicCall<'_>,
    types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    let IntrinsicCall { body, name, args, destination, target, def_map, .. } = call;
    match name {
        "map_new" | "f64map_new" | "strmap_new" => {
            let (family, map_id) = match types.infer_place_ty(body, destination) {
                Some(TyKind::MapOf(id)) => (map_family(types, id), Some(id)),
                _ => ("ae_map", None),
            };
            let init = if family == "ae_gmap" {
                let value_ty = map_id
                    .and_then(|id| types.map_types(id).map(|(_, value)| value))
                    .unwrap_or(TyKind::Unit);
                let c_ty = types.c_type(value_ty);
                let drop = match value_ty {
                    TyKind::Struct(id)
                        if types.struct_memcpy_ok(id) && !types.drop_fns.contains_key(&id) =>
                    {
                        "NULL".to_owned()
                    }
                    other => types.elem_drop_expr(other),
                };
                let copy = match (value_ty, map_id) {
                    (TyKind::Vector(elem), _)
                        if types.vector_elem(elem) == Some(TyKind::String) =>
                    {
                        "ae_vec_copy_str".to_owned()
                    }
                    (TyKind::Vector(elem), _)
                        if matches!(types.vector_elem(elem), Some(TyKind::Vector(inner)) if types.vector_elem(inner) == Some(TyKind::String)) =>
                    {
                        "ae_vec_copy_strvecs".to_owned()
                    }
                    (TyKind::Vector(elem), _)
                        if matches!(types.vector_elem(elem), Some(TyKind::Vector(_))) =>
                    {
                        "ae_vec_copy_vecs".to_owned()
                    }
                    (TyKind::Vector(elem), Some(map_id))
                        if matches!(types.vector_elem(elem), Some(TyKind::Struct(sid)) if !types.struct_memcpy_ok(sid)) =>
                    {
                        format!("ae_gmcopy{map_id}")
                    }
                    (TyKind::Vector(elem), Some(map_id))
                        if matches!(types.vector_elem(elem), Some(TyKind::MapOf(_))) =>
                    {
                        format!("ae_gmcopy{map_id}")
                    }
                    (TyKind::Vector(elem), Some(map_id))
                        if matches!(types.vector_elem(elem), Some(TyKind::Enum(_, eid)) if !types.enum_memcpy_ok(eid)) =>
                    {
                        format!("ae_gmcopy{map_id}")
                    }
                    (TyKind::Vector(_), _) => "ae_vec_copy_copy".to_owned(),
                    (TyKind::Struct(id), Some(map_id)) if !types.struct_memcpy_ok(id) => {
                        format!("ae_gmcopy{map_id}")
                    }
                    (TyKind::Enum(_, eid), Some(map_id)) if !types.enum_memcpy_ok(eid) => {
                        format!("ae_gmcopy{map_id}")
                    }
                    (TyKind::MapOf(id), _) => format!("{}_copy_copy", map_family(types, id)),
                    _ => "NULL".to_owned(),
                };
                let new_fn = if map_id
                    .and_then(|id| types.map_types(id).map(|(key, _)| key))
                    .is_some_and(|key| matches!(key, TyKind::Int(_)))
                {
                    "ae_gmap_new_i64"
                } else {
                    "ae_gmap_new"
                };
                format!("{new_fn}((int64_t)sizeof({c_ty}), {drop}, {copy})")
            } else {
                format!("{family}_new()")
            };
            finish_value(out, body, types, destination, target, &init)
        }
        "map_put" => {
            if args.len() != 3 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "map_put needs a map, a key and a value".to_owned(),
                });
            }
            let (map, key_ty, value_ty) = map_operand(body, &args[0], types, def_map)?;
            let family = map_family(types, map_id_of(body, types, &args[0])?);
            let key = emit_operand(body, &args[1], types, def_map)?;
            let value = emit_operand(body, &args[2], types, def_map)?;
            let gput = if matches!(key_ty, TyKind::Int(_)) { "ae_gmap_iput" } else { "ae_gmap_put" };
            if family == "ae_gmap" {
                let c_ty = types.c_type(value_ty);
                let _ = writeln!(
                    out,
                    "    {{ {c_ty} _v = {value}; {gput}({map}, {key}, &_v); }}"
                );
            } else {
                match value_ty {
                    TyKind::Int(_) => {
                        let _ = writeln!(out, "    {family}_put({map}, {key}, (int64_t)({value}));");
                    }
                    TyKind::Float(FloatTy::F64) => {
                        let _ = writeln!(
                            out,
                            "    {{ double _v = {value}; int64_t _bits; memcpy(&_bits, &_v, sizeof _bits); {family}_put({map}, {key}, _bits); }}"
                        );
                    }
                    TyKind::String => {
                        // The table owns fresh copies of both strings; an owned
                        // operand temporary is released once the copy exists.
                        let _ = writeln!(out, "    {family}_put({map}, {key}, {value});");
                    }
                    other => {
                        return Err(CodegenError::UnsupportedFeature {
                            body_name: body.name.clone(),
                            detail: format!("map values of {other:?} are not supported yet"),
                        });
                    }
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
            let (map, key_ty, value_ty) = map_operand(body, &args[0], types, def_map)?;
            let family = map_family(types, map_id_of(body, types, &args[0])?);
            let key = emit_operand(body, &args[1], types, def_map)?;
            let gget = if matches!(key_ty, TyKind::Int(_)) { "ae_gmap_iget_copy" } else { "ae_gmap_get_copy" };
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
            let ok_value = if family == "ae_gmap" {
                "_copy".to_owned()
            } else {
                match value_ty {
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
                }
            };
            let ok = format!(
                "((ae_enum_{eid}){{ .tag = {ok_variant}, .u = {{ .v{ok_variant} = {{ .f0 = {ok_value} }} }} }})"
            );
            let err = format!(
                "((ae_enum_{eid}){{ .tag = {err_variant}, .u = {{ .v{err_variant} = {{ .f0 = ((ae_str){{ .ptr = \"key not found\", .len = (int64_t)(sizeof(\"key not found\") - 1), .owned = false }}) }} }} }})"
            );
            let struct_prefix = format!("{} _copy = {{0}};", types.c_type(value_ty));
            let (prefix, prepare, lookup) = if family == "ae_gmap" {
                (
                    struct_prefix,
                    "",
                    format!("{gget}({map}, {key}, &_copy)"),
                )
            } else {
                match value_ty {
                    TyKind::Float(FloatTy::F64) => (
                        "int64_t _bits = 0; double _value = 0.0;".to_owned(),
                        "memcpy(&_value, &_bits, sizeof _value); ",
                        format!("{family}_lookup({map}, {key}, &_bits)"),
                    ),
                    TyKind::String => (
                        "ae_str _copy = {0};".to_owned(),
                        "",
                        format!("{family}_get_copy({map}, {key}, &_copy)"),
                    ),
                    _ => (
                        "int64_t _bits = 0;".to_owned(),
                        "",
                        format!("{family}_lookup({map}, {key}, &_bits)"),
                    ),
                }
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
            let (map, key_ty, _value_ty) = map_operand(body, &args[0], types, def_map)?;
            let key = emit_operand(body, &args[1], types, def_map)?;
            let family = map_family(types, map_id_of(body, types, &args[0])?);
            let has = if family == "ae_gmap" && matches!(key_ty, TyKind::Int(_)) {
                "ae_gmap_ihas"
            } else {
                return finish_value(out, body, types, destination, target, &format!("{family}_has({map}, {key})"));
            };
            finish_value(out, body, types, destination, target, &format!("{has}({map}, {key})"))
        }
        "map_remove" => {
            let (map, key_ty, _value_ty) = map_operand(body, &args[0], types, def_map)?;
            let key = emit_operand(body, &args[1], types, def_map)?;
            let family = map_family(types, map_id_of(body, types, &args[0])?);
            let remove = if family == "ae_gmap" && matches!(key_ty, TyKind::Int(_)) {
                "ae_gmap_iremove"
            } else {
                return finish_value(out, body, types, destination, target, &format!("{family}_remove({map}, {key})"));
            };
            finish_value(out, body, types, destination, target, &format!("{remove}({map}, {key})"))
        }
        "map_inc" => {
            if args.len() != 3 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "map_inc needs a map, a key and a delta".to_owned(),
                });
            }
            let (map, _key_ty, value_ty) = map_operand(body, &args[0], types, def_map)?;
            let family = map_family(types, map_id_of(body, types, &args[0])?);
            let key = emit_operand(body, &args[1], types, def_map)?;
            let delta = emit_operand(body, &args[2], types, def_map)?;
            let call = match value_ty {
                TyKind::Int(_) => format!("{family}_inc({map}, {key}, (int64_t)({delta}))"),
                TyKind::Float(FloatTy::F64) => {
                    format!("{family}_inc_f64({map}, {key}, (double)({delta}))")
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
            if !matches!(key_ty, TyKind::String | TyKind::Int(_)) {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: format!("map keys of {key_ty:?} are not supported yet"),
                });
            }
            let family = map_family(types, map_id_of(body, types, &args[0])?);
            let keys = if family == "ae_gmap" && matches!(key_ty, TyKind::Int(_)) {
                "ae_gmap_ikeys"
            } else {
                return finish_value(out, body, types, destination, target, &format!("{family}_keys({map})"));
            };
            finish_value(out, body, types, destination, target, &format!("{keys}({map})"))
        }
        // `values(m)`: a fresh vector in key byte order; the value kind picks
        // the accessor (the scalar map stores f64 as bits).
        "map_values" => {
            let (map, _key_ty, value_ty) = map_operand(body, &args[0], types, def_map)?;
            let family = map_family(types, map_id_of(body, types, &args[0])?);
            let call = if family == "ae_gmap" {
                format!("ae_gmap_values({map})")
            } else {
                match value_ty {
                    TyKind::Int(_) => format!("{family}_values({map})"),
                    TyKind::Float(FloatTy::F64) => format!("{family}_values_f64({map})"),
                    TyKind::String => format!("{family}_values({map})"),
                    other => {
                        return Err(CodegenError::UnsupportedFeature {
                            body_name: body.name.clone(),
                            detail: format!("map values of {other:?} are not supported yet"),
                        });
                    }
                }
            };
            finish_value(out, body, types, destination, target, &call)
        }
        other => Err(CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("intrinsic '{other}' is not supported by the pure C backend yet"),
        }),
    }
}
