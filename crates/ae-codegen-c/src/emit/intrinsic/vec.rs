//! Vector and slice intrinsics: allocation, element access, sorting and byte
//! views.

use std::fmt::Write as _;

use ae_mir::Operand;
use ae_ty::{FloatTy, IntTy, TyKind};

use super::IntrinsicCall;
use crate::emit::expr::{
    emit_operand, emit_owned_operand, emit_place, finish_value, map_family,
    slice_operand, slice_view_of_place, string_temp_releases, vector_operand,
};
use crate::CodegenError;
use crate::types::ModuleTypes;

pub(super) fn emit(
    call: IntrinsicCall<'_>,
    types: &ModuleTypes,
    out: &mut String,
) -> Result<(), CodegenError> {
    let IntrinsicCall { body, name, args, arg_exprs, destination, target, def_map, span } = call;
    let (line, column) = span.map(|s| (s.line, s.column)).unwrap_or((0, 0));
    match name {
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
            let (ptr, elem) = vector_operand(
                body,
                args.first().ok_or_else(|| CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "vec_pop needs a vector".to_owned(),
                })?,
                types,
                def_map,
            )?;
            let c_elem = types.c_type(elem);
            let _ = writeln!(out, "    {{");
            let _ = writeln!(
                out,
                "      if (({ptr})->len == 0) ae_fail_at(\"pop from empty vector\", (size_t){line}, (size_t){column});"
            );
            let _ = writeln!(
                out,
                "      {c_elem} _old = *(({c_elem} *)((char *)({ptr})->data + (size_t)(({ptr})->len - 1) * (size_t)({ptr})->elem_size));"
            );
            let _ = writeln!(out, "      ({ptr})->len -= 1;");
            finish_value(out, body, types, destination, target, "_old")?;
            let _ = writeln!(out, "    }}");
            Ok(())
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
        // `remove_at(v, i)`: move the element out, then close the hole. The
        // caller drops the returned value exactly once.
        "vec_remove_at" => {
            if args.len() != 2 {
                return Err(CodegenError::UnsupportedFeature {
                    body_name: body.name.clone(),
                    detail: "vec_remove_at needs a vector and an index".to_owned(),
                });
            }
            let (ptr, elem) = vector_operand(body, &args[0], types, def_map)?;
            let c_elem = types.c_type(elem);
            let index = arg_exprs.get(1).map(String::as_str).unwrap_or("0");
            let _ = writeln!(
                out,
                "    {{ void *_slot = ae_vec_at({ptr}, (int64_t)({index}), (size_t){line}, (size_t){column});"
            );
            let _ = writeln!(out, "      {c_elem} _old = *({c_elem} *)_slot;");
            let _ = writeln!(
                out,
                "      if ((int64_t)({index}) + 1 < ({ptr})->len) memmove((char *)({ptr})->data + (size_t)({index}) * (size_t)({ptr})->elem_size, (char *)({ptr})->data + (size_t)((int64_t)({index}) + 1) * (size_t)({ptr})->elem_size, (size_t)(({ptr})->len - (int64_t)({index}) - 1) * (size_t)({ptr})->elem_size);"
            );
            let _ = writeln!(out, "      ({ptr})->len -= 1;");
            finish_value(out, body, types, destination, target, "_old")?;
            let _ = writeln!(out, "    }}");
            Ok(())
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
                "    {{ void *_slot = ae_vec_at({ptr}, (int64_t)({index}), (size_t){line}, (size_t){column});\n      {c_elem} _old = *({c_elem} *)_slot;\n      {c_elem} _tmp = {value};\n      memcpy(_slot, &_tmp, (size_t)({ptr})->elem_size);"
            );
            finish_value(out, body, types, destination, target, "_old")?;
            let _ = writeln!(out, "    }}");
            Ok(())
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
                (Some(TyKind::MapRef(id)), TyKind::MapOf(_)) => {
                    format!("(({} *){access})", map_family(types, id))
                }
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
                (Some(TyKind::MapRef(id)), TyKind::MapOf(_)) => {
                    format!("(({} *){access})", map_family(types, id))
                }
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
        other => Err(CodegenError::UnsupportedFeature {
            body_name: body.name.clone(),
            detail: format!("intrinsic '{other}' is not supported by the pure C backend yet"),
        }),
    }
}
