use crate::frontend::*;
use super::{drop_owned_temp, emit_expr, null_moves, slice_type, vector_type, CodegenCtx, Emitted};

/// A const pointer to storage of `c_elem`. For pointer elements the
/// qualifier belongs on the pointer slot, not the pointee, so a trait-object
/// element (`AeDynObj *`) keeps its pointee mutable.
fn gmap_op(place: &MapPlace, ctx: &CodegenCtx<'_>, op: &str) -> String {
    if matches!(place.kind(), MapKind::Generic) && place.key_is_int(ctx) {
        format!("ae_gmap_i{op}")
    } else {
        format!("{}_{op}", place.family())
    }
}

/// C text of a map pointer expression. A vector-index read is an lvalue of
/// the stored header, so the map calls take its address; a `MapRef` deref
/// already is the pointer.
fn map_pointer_recv(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    ctx: &CodegenCtx<'_>,
) -> String {
    let emitted = emit_expr(expr, out, next, false, ctx);
    match expr {
        Expr::VecIndex(.., ty) | Expr::VecIndexOf(.., ty) if matches!(ty, Type::MapOf(_)) => {
            format!("&({})", emitted.text)
        }
        _ => emitted.text,
    }
}

fn const_storage(c_elem: &str) -> String {
    if c_elem.trim_end().ends_with('*') {
        format!("{c_elem} const *")
    } else {
        format!("const {c_elem} *")
    }
}

pub(super) fn try_emit(expr: &Expr, out: &mut String, next: &mut usize, moving: bool, ctx: &CodegenCtx<'_>) -> Option<Emitted> {
    let emitted = match expr {
        Expr::VecLit(..) => emit_vec_lit_expr(expr, out, next, moving, ctx),
        Expr::VecIndex(id, index, line, col, by_ref, elem_ty) => {
            let check = if *by_ref {
                format!("if (!v{id}->data) ae_fail(\"use of moved vector\", {line}, {col});")
            } else {
                format!("if (!v{id}.data) ae_fail(\"use of moved vector\", {line}, {col});")
            };
            out.push_str(&format!("    {check}\n"));
            let i = emit_expr(index, out, next, false, ctx);
            let c_elem = c_output::c_type_field(*elem_ty, ctx);
            let ptr_recv = if *by_ref { format!("v{id}") } else { format!("&v{id}") };
            let storage = const_storage(&c_elem);
            let get = format!("(*(({storage})ae_gvec_at({ptr_recv}, {}, {line}, {col})))", i.text);
            Emitted { text: get, ty: *elem_ty, owned: false, moves: i.moves, materialized: true }
        }
        Expr::VecIndexOf(..) => emit_vec_index_of_expr(expr, out, next, moving, ctx),
        Expr::SliceOf(slot, source, elem, line, col) => {
            // ADR-0236: the fat pointer is built at the call site. A vector
            // hands its storage; an array is already a pointer plus its
            // compile-time length; a slice forwards its value.
            let c_elem = c_output::c_type_field(*elem, ctx);
            let text = match *source {
                Type::Vector(_) => {
                    out.push_str(&format!("    if (!v{slot}.data) ae_fail(\"use of moved vector\", {line}, {col});
"));
                    format!("(ae_slice){{ v{slot}.data, v{slot}.len, (int64_t)sizeof({c_elem}) }}")
                }
                Type::VectorRef(_) => {
                    out.push_str(&format!("    if (!v{slot}->data) ae_fail(\"use of moved vector\", {line}, {col});
"));
                    format!("(ae_slice){{ v{slot}->data, v{slot}->len, (int64_t)sizeof({c_elem}) }}")
                }
                Type::ArrayOf(_, len) => format!("(ae_slice){{ (const void *)v{slot}, {len}, (int64_t)sizeof({c_elem}) }}"),
                Type::Slice(_) => format!("v{slot}"),
                _ => unreachable!("slice source kind"),
            };
            Emitted { text, ty: slice_type(ctx, *elem), owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::SliceIndex(slot, index, line, col, elem) => {
            let i = emit_expr(index, out, next, false, ctx);
            let c_elem = c_output::c_type_field(*elem, ctx);
            let storage = const_storage(&c_elem);
            let get = format!("(*(({storage})ae_slice_at(v{slot}, {}, {line}, {col})))", i.text);
            // A String element is a view into the slice's storage.
            let (text, ty) = if *elem == Type::String {
                (format!("AE_VIEW({get})"), Type::StrView)
            } else {
                (get, *elem)
            };
            Emitted { text, ty, owned: false, moves: i.moves, materialized: true }
        }
        Expr::SliceRange(slot, source, elem, start, end, line, col) => {
            // ADR-0236 rung 3: the bounds evaluate first, then the whole
            // slice is built in place and clipped by the runtime helper
            // (which owns the bounds check and names the call site).
            let st = emit_expr(start, out, next, false, ctx);
            let en = emit_expr(end, out, next, false, ctx);
            let c_elem = c_output::c_type_field(*elem, ctx);
            let whole = match *source {
                Type::Vector(_) => {
                    out.push_str(&format!("    if (!v{slot}.data) ae_fail(\"use of moved vector\", {line}, {col});"));
                    out.push('\n');
                    format!("(ae_slice){{ v{slot}.data, v{slot}.len, (int64_t)sizeof({c_elem}) }}")
                }
                Type::VectorRef(_) => {
                    out.push_str(&format!("    if (!v{slot}->data) ae_fail(\"use of moved vector\", {line}, {col});"));
                    out.push('\n');
                    format!("(ae_slice){{ v{slot}->data, v{slot}->len, (int64_t)sizeof({c_elem}) }}")
                }
                Type::ArrayOf(_, len) => format!("(ae_slice){{ (const void *)v{slot}, {len}, (int64_t)sizeof({c_elem}) }}"),
                Type::Slice(_) => format!("v{slot}"),
                _ => unreachable!("slice source kind"),
            };
            let text = format!("ae_slice_sub({whole}, {}, {}, {line}, {col})", st.text, en.text);
            let mut moves = st.moves;
            moves.extend(en.moves);
            Emitted { text, ty: slice_type(ctx, *elem), owned: false, moves, materialized: true }
        }
        Expr::Index(id, len, index, line, col, elem_ty) => {
            // A constant index inside the array's compile-time length is
            // provably in bounds: the check elides (M2.10). An out-of-range
            // constant keeps the runtime check and its trap.
            if let Expr::Number(n) = &**index {
                if *n >= 0 && (*n as usize) < *len {
                    Emitted { text: format!("v{id}[{n}]"), ty: *elem_ty, owned: false, moves: Vec::new(), materialized: false }
                } else {
                    let i = emit_expr(index, out, next, false, ctx);
                    Emitted { text: format!("v{id}[ae_index({}, {len}, {line}, {col})]", i.text), ty: *elem_ty, owned: false, moves: i.moves, materialized: false }
                }
            } else {
                let i = emit_expr(index, out, next, false, ctx);
                Emitted { text: format!("v{id}[ae_index({}, {len}, {line}, {col})]", i.text), ty: *elem_ty, owned: false, moves: i.moves, materialized: false }
            }
        }
        Expr::Len(e, line, col) => {
            let t = emit_expr(e, out, next, false, ctx);
            let id = *next; *next += 1;
            let call = match t.ty {
                Type::String | Type::StrView => format!("ae_str_len(AE_VIEW({}), {line}, {col})", t.text),
                Type::Vector(elem_id) => format!("{}_len({}, {line}, {col})", c_output::vector_family(ctx, elem_id), t.text),
                // A view operand is the family pointer; the i64 family's len
                // takes the header by value, the other families the pointer.
                Type::VectorRef(elem_id) => {
                    let family = c_output::vector_family(ctx, elem_id);
                    if family == "ae_gvec" {
                        format!("ae_gvec_len(*{}, {line}, {col})", t.text)
                    } else {
                        format!("{}_len({}, {line}, {col})", family, t.text)
                    }
                }
                Type::Slice(_) | Type::SliceMut(_) => format!("ae_slice_len({}, {line}, {col})", t.text),
                Type::MapOf(id) => format!("{}_len(&{}, {line}, {col})", c_output::map_family(ctx, id), t.text),
                // A borrow-typed map operand already is the header pointer.
                Type::MapRef(id) => format!("{}_len({}, {line}, {col})", c_output::map_family(ctx, id), t.text),
                _ => format!("ae_gvec_len({}, {line}, {col})", t.text),
            };
            out.push_str(&format!("    int64_t t{id} = {call};\n"));
            if t.owned { drop_owned_temp(out, &t, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::Int(IntTy::I64), owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::F64VecNew(line, col) => Emitted {
            text: format!("ae_gvec_new((int64_t)sizeof(double), NULL, {line}, {col})"),
            ty: vector_type(ctx, Type::Float(FloatTy::F64)), owned: true, moves: Vec::new(), materialized: true
        },
        Expr::StrVecNew(line, col) => Emitted {
            text: format!("ae_strvec_new({line}, {col})"),
            ty: vector_type(ctx, Type::String), owned: true, moves: Vec::new(), materialized: false,
        },
        Expr::MapNew(line, col, kind, map_id) => {
            let id = *next; *next += 1;
            if matches!(kind, MapKind::Generic) {
                let value = ctx.map_types(*map_id).1;
                let c_val = c_output::c_type_field(value, ctx);
                let drop_fn = c_output::gmap_drop_expr(ctx, ctx.structs, ctx.enums, *map_id);
                let copy_fn = c_output::gmap_copy_expr(ctx, ctx.structs, ctx.enums, *map_id);
                let new_fn = if matches!(ctx.map_types(*map_id).0, Type::Int(IntTy::I64)) {
                    "ae_gmap_new_i64"
                } else {
                    "ae_gmap_new"
                };
                out.push_str(&format!(
                    "    ae_gmap t{id} = {new_fn}((int64_t)sizeof({c_val}), {drop_fn}, {copy_fn}, {line}, {col});\n"
                ));
                Emitted { text: format!("t{id}"), ty: Type::MapOf(*map_id), owned: true, moves: Vec::new(), materialized: true }
            } else {
                let (c_ty, new_fn, key_ty, val_ty) = match kind {
                    MapKind::Float => ("ae_mapf", "ae_mapf_new", Type::String, Type::Float(FloatTy::F64)),
                    MapKind::Str => ("ae_maps", "ae_maps_new", Type::String, Type::String),
                    MapKind::Int => ("ae_map", "ae_map_new", Type::String, Type::Int(IntTy::I64)),
                    MapKind::IInt => ("ae_imap", "ae_imap_new", Type::Int(IntTy::I64), Type::Int(IntTy::I64)),
                    MapKind::IStr => ("ae_imaps", "ae_imaps_new", Type::Int(IntTy::I64), Type::String),
                    MapKind::IFloat => ("ae_imapf", "ae_imapf_new", Type::Int(IntTy::I64), Type::Float(FloatTy::F64)),
                    MapKind::Generic => unreachable!("generic maps emit above"),
                };
                let ty = Type::MapOf(ctx.find_map_types(key_ty, val_ty).expect("pre-interned map types"));
                out.push_str(&format!("    {c_ty} t{id} = {new_fn}({line}, {col});\n"));
                Emitted { text: format!("t{id}"), ty, owned: true, moves: Vec::new(), materialized: true }
            }
        }
        Expr::MapGet(place, key, ty, line, col) => {
            let k = emit_expr(key, out, next, false, ctx);
            let recv = match place {
                MapPlace::Pointer(expr, _, _) => map_pointer_recv(expr, out, next, ctx),
                _ => if place.by_ref() { format!("&{}", place.text()) } else { place.text() },
            };
            let key_arg = if place.key_is_int(ctx) { k.text.clone() } else { format!("AE_VIEW({})", k.text) };
            let id = *next; *next += 1;
            if matches!(place.kind(), MapKind::Generic) {
                let Type::Enum(_, eid) = *ty else { unreachable!("generic map_get returns Result") };
                let value = ctx.map_types(place.map_id()).1;
                let c_val = c_output::c_type_field(value, ctx);
                let payload = *next; *next += 1;
                out.push_str(&format!("    {c_val} t{payload} = {{0}};\n"));
                out.push_str(&format!(
                    "    {}t{id} = {}({recv}, {key_arg}, &t{payload}, {line}, {col}) ? (ae_e{eid}){{ AE_E{eid}_0, {{ .v0 = {{ t{payload} }} }} }} : (ae_e{eid}){{ AE_E{eid}_1, {{ .v1 = {{ (ae_string){{ (char *)ae_missing_key_text, (int64_t)(sizeof ae_missing_key_text - 1) }} }} }} }};\n",
                    ty.c_temp(ctx),
                    gmap_op(place, ctx, "get_copy")
                ));
            } else {
                // The result family and the runtime family are one choice: a
                // string value reads as ReadResult's Ok(string) copy.
                let get_fn = match place.kind() {
                    MapKind::Float => "ae_mapf_get",
                    MapKind::Str => "ae_maps_get",
                    MapKind::Int => "ae_map_get",
                    MapKind::IInt => "ae_imap_get",
                    MapKind::IStr => "ae_imaps_get",
                    MapKind::IFloat => "ae_imapf_get",
                    MapKind::Generic => unreachable!("generic maps emit above"),
                };
                out.push_str(&format!("    {}t{id} = {get_fn}({recv}, {key_arg}, {line}, {col});\n", ty.c_temp(ctx)));
            }
            if k.owned { drop_owned_temp(out, &k, ctx); }
            Emitted { text: format!("t{id}"), ty: *ty, owned: true, moves: Vec::new(), materialized: true }
        }
        Expr::MapHas(place, key, line, col) => {
            let k = emit_expr(key, out, next, false, ctx);
            let id = *next; *next += 1;
            let has_fn = gmap_op(place, ctx, "has");
            let recv = match place {
                MapPlace::Pointer(expr, _, _) => map_pointer_recv(expr, out, next, ctx),
                _ => if place.by_ref() { format!("&{}", place.text()) } else { place.text() },
            };
            let key_arg = if place.key_is_int(ctx) { k.text.clone() } else { format!("AE_VIEW({})", k.text) };
            out.push_str(&format!("    bool t{id} = {has_fn}({recv}, {key_arg}, {line}, {col});\n"));
            if k.owned { drop_owned_temp(out, &k, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::Bool, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::MapInc(..) => emit_map_inc_expr(expr, out, next, moving, ctx),
        Expr::MapRemove(place, key, line, col) => {
            let k = emit_expr(key, out, next, false, ctx);
            let id = *next; *next += 1;
            let remove_fn = gmap_op(place, ctx, "remove");
            let remove_recv = match place {
                MapPlace::Pointer(expr, _, _) => {
                    format!("({} *){}", place.family(), map_pointer_recv(expr, out, next, ctx))
                }
                _ => if place.by_ref() {
                    format!("&{}", place.text())
                } else {
                    format!("({} *){}", place.family(), place.text())
                },
            };
            let key_arg = if place.key_is_int(ctx) { k.text.clone() } else { format!("AE_VIEW({})", k.text) };
            out.push_str(&format!("    bool t{id} = {remove_fn}({remove_recv}, {key_arg}, {line}, {col});\n"));
            if k.owned { drop_owned_temp(out, &k, ctx); }
            Emitted { text: format!("t{id}"), ty: Type::Bool, owned: false, moves: Vec::new(), materialized: true }
        }
        Expr::MapKeys(place, line, col) => {
            let id = *next; *next += 1;
            let keys_fn = gmap_op(place, ctx, "keys");
            let keys_recv = match place {
                MapPlace::Pointer(expr, _, _) => map_pointer_recv(expr, out, next, ctx),
                _ => if place.by_ref() { format!("&{}", place.text()) } else { place.text() },
            };
            // String keys build an `ae_strvec`; i64 keys build the generic
            // `ae_gvec` header (8-byte elements, no drop hook).
            if place.key_is_int(ctx) {
                out.push_str(&format!("    ae_gvec t{id} = {keys_fn}({keys_recv}, {line}, {col});\n"));
                Emitted { text: format!("t{id}"), ty: vector_type(ctx, Type::Int(IntTy::I64)), owned: true, moves: Vec::new(), materialized: true }
            } else {
                out.push_str(&format!("    ae_strvec t{id} = {keys_fn}({keys_recv}, {line}, {col});\n"));
                Emitted { text: format!("t{id}"), ty: vector_type(ctx, Type::String), owned: true, moves: Vec::new(), materialized: true }
            }
        }
        // `values(m)`: a fresh vector in key byte order; a string value is
        // copied out (the element-read rule: the table keeps its storage).
        Expr::MapValues(place, line, col) => {
            let id = *next; *next += 1;
            let values_fn = format!("{}_values", place.family());
            let recv = match place {
                MapPlace::Pointer(expr, _, _) => map_pointer_recv(expr, out, next, ctx),
                _ => if place.by_ref() { format!("&{}", place.text()) } else { place.text() },
            };
            let (c_ty, elem) = match place.kind() {
                MapKind::Float => ("ae_gvec", Type::Float(FloatTy::F64)),
                MapKind::Str | MapKind::IStr => ("ae_strvec", Type::String),
                MapKind::Int | MapKind::IInt => ("ae_gvec", Type::Int(IntTy::I64)),
                MapKind::IFloat => ("ae_gvec", Type::Float(FloatTy::F64)),
                MapKind::Generic => ("ae_gvec", ctx.map_types(place.map_id()).1),
            };
            out.push_str(&format!("    {c_ty} t{id} = {values_fn}({recv}, {line}, {col});\n"));
            Emitted { text: format!("t{id}"), ty: vector_type(ctx, elem), owned: true, moves: Vec::new(), materialized: true }
        }
        _ => return None,
    };
    Some(emitted)
}

fn emit_map_inc_expr(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    _moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let Expr::MapInc(place, key, delta, line, col) = expr else {
        unreachable!("emit_map_inc_expr is only called for its own expression variant")
    };
        let k = emit_expr(key, out, next, false, ctx);
        let d = emit_expr(delta, out, next, false, ctx);
        let id = *next; *next += 1;
        // The reader rejects map_inc on a string-valued map, so only the
        // two additive families reach the emitter.
        let (inc_fn, c_ty, ty) = if place.kind() == MapKind::IFloat {
            ("ae_imapf_inc_f64", "double", Type::Float(FloatTy::F64))
        } else if place.f64_value() {
            ("ae_mapf_inc", "double", Type::Float(FloatTy::F64))
        } else if place.kind() == MapKind::IInt {
            ("ae_imap_inc", "int64_t", Type::Int(IntTy::I64))
        } else {
            ("ae_map_inc", "int64_t", Type::Int(IntTy::I64))
        };
        // The mutating calls take a mutable header; a borrow place is
        // spelled const (the view's release rules), so the mutability
        // the language already gates (the `var` binding check) is
        // restored with an explicit cast.
        let inc_recv = match place {
            MapPlace::Pointer(expr, _, _) => {
                format!("({} *){}", place.family(), map_pointer_recv(expr, out, next, ctx))
            }
            _ => if place.by_ref() {
                format!("&{}", place.text())
            } else {
                format!("({} *){}", place.family(), place.text())
            },
        };
        let key_arg = if place.key_is_int(ctx) { k.text.clone() } else { format!("AE_VIEW({})", k.text) };
        out.push_str(&format!("    {c_ty} t{id} = {inc_fn}({inc_recv}, {key_arg}, {}, {line}, {col});\n", d.text));
        if d.owned { drop_owned_temp(out, &d, ctx); }
        if k.owned { drop_owned_temp(out, &k, ctx); }
        Emitted { text: format!("t{id}"), ty, owned: false, moves: Vec::new(), materialized: true }
}


fn emit_vec_index_of_expr(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    _moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let Expr::VecIndexOf(base, index, line, col, elem_ty) = expr else {
        unreachable!("emit_vec_index_of_expr is only called for its own expression variant")
    };
        // An element read through a field receiver (`r.cells[0]`). The
        // base is an lvalue, so the pointer accessors take its address;
        // the by-value accessors copy the vector header. A deref-chain
        // base (ADR-0245) is already the borrow pointer: access through
        // it directly.
        let b = emit_expr(base, out, next, false, ctx);
        let view_ptr = matches!(b.ty, Type::VectorRef(_));
        let guard = if view_ptr {
            format!("if (!({})->data) ae_fail(\"use of moved vector\", {line}, {col});\n", b.text)
        } else {
            format!("    if (!({}).data) ae_fail(\"use of moved vector\", {line}, {col});\n", b.text)
        };
        out.push_str(&guard);
        let i = emit_expr(index, out, next, false, ctx);
        let ptr = if view_ptr { b.text.clone() } else { format!("&({})", b.text) };
        let get = if *elem_ty == Type::String {
            format!("(*ae_strvec_get_const({ptr}, {}, {line}, {col}))", i.text)
        } else {
            let c_elem = c_output::c_type_field(*elem_ty, ctx);
            let storage = const_storage(&c_elem);
            format!("(*(({storage})ae_gvec_at({ptr}, {}, {line}, {col})))", i.text)
        };
        // A String element borrows the vector's bytes: the bound value
        // is a view (an owned-shape copy would double-release).
        let (text, ty) = if *elem_ty == Type::String {
            (format!("AE_VIEW({get})"), Type::StrView)
        } else {
            (get, *elem_ty)
        };
        Emitted { text, ty, owned: false, moves: i.moves, materialized: true }
}

fn emit_vec_lit_expr(
    expr: &Expr,
    out: &mut String,
    next: &mut usize,
    _moving: bool,
    ctx: &CodegenCtx<'_>,
) -> Emitted {
    let Expr::VecLit(values, vector_ty, line, column) = expr else {
        unreachable!("emit_vec_lit_expr is only called for its own expression variant")
    };
        let t = *next; *next += 1;
        let elem_ty = match *vector_ty {
            Type::Vector(id) => ctx.vector_elem(id),
            _ => Type::Int(IntTy::I64),
        };
        let is_gvec = matches!(*vector_ty, Type::Vector(id) if c_output::vector_family(ctx, id) == "ae_gvec");
        if is_gvec {
            let c_elem = c_output::c_type_field(elem_ty, ctx);
            let drop_fn = match *vector_ty {
                Type::Vector(id) => c_output::gvec_drop_expr(ctx, id, ctx.structs, ctx.enums),
                _ => "NULL".to_owned(),
            };
            out.push_str(&format!("    ae_gvec t{t} = ae_gvec_new((int64_t)sizeof({c_elem}), {drop_fn}, {line}, {column});\n"));
            let moving = is_owned_type(elem_ty, ctx.structs, ctx.enums);
            for value in values {
                let element = emit_expr(value, out, next, moving, ctx);
                let e = *next; *next += 1;
                out.push_str(&format!("    {c_elem} t{e} = {};\n", element.text));
                out.push_str(&format!("    ae_gvec_push(&t{t}, &t{e}, {line}, {column});\n"));
                null_moves(out, &element.moves, ctx);
            }
        } else if elem_ty == Type::String {
            // A string literal vector: elements that are views are copied
            // into the vector, owned strings move in (ADR-0235).
            out.push_str(&format!("    ae_strvec t{t} = ae_strvec_new({line}, {column});\n"));
            for value in values {
                let view = string_expr_is_view(value);
                let element = emit_expr(value, out, next, !view, ctx);
                let text = if view {
                    format!("ae_str_copy_view(AE_VIEW({}), {line}, {column})", element.text)
                } else {
                    element.text.clone()
                };
                out.push_str(&format!("    ae_strvec_push(&t{t}, {text}, {line}, {column});\n"));
                null_moves(out, &element.moves, ctx);
            }
        } else {
            // Only the string family has its own literal form left.
            unreachable!("vector literal family: every non-string element uses ae_gvec")
        }
        Emitted { text: format!("t{t}"), ty: *vector_ty, owned: true, moves: Vec::new(), materialized: true }
}

