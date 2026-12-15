//! C struct and enum layout and ownership helper emission.

use std::fmt::Write as _;

use super::*;
use super::c_types::{c_type_field, map_family, vector_family};

/// One prelude enum's C layout, in three independently-emittable pieces
/// (ADR-66): the typedef/tags, the release function, the forfeit function.
/// A struct-typed payload (ADR-0234) drags the payload struct's definition and
/// its ownership helpers into the typedef piece, because C needs the complete
/// type before the enum that stores it by value.
pub(in crate::frontend) fn prelude_enum_pieces(enums: &[EnumDef], eid: usize, structs: &[StructDef], ctx: &CompileContext) -> (String, String, String) {
    let def = &enums[eid];
    let mut typedef = String::new();
    let mut emitted_structs = std::collections::HashSet::new();
    for (_, fields) in &def.variants {
        for ty in fields {
            // Prelude payload structs ride with their enum's typedef piece
            // (ADR-0234); a user struct payload is emitted by the user layout
            // pass before the enum that names it (S4.2/B5).
            if let Type::Struct(k) = ty
                && structs[*k].file == PRELUDE
                && emitted_structs.insert(*k)
            {
                emit_payload_struct(&mut typedef, *k, structs, ctx);
            }
        }
    }
    let _ = writeln!(typedef, "\ntypedef enum {{");
    for v in 0..def.variants.len() {
        if v > 0 { typedef.push_str(",\n"); }
        let _ = write!(typedef, "    AE_E{eid}_{v} = {v}");
    }
    let _ = writeln!(typedef, "\n}} ae_e{eid}_tag;");
    let mut members = String::new();
    for (vidx, (_, fields)) in def.variants.iter().enumerate() {
        if fields.is_empty() { continue; }
        let _ = writeln!(typedef, "typedef struct {{");
        for (index, ty) in fields.iter().enumerate() {
            let _ = writeln!(typedef, "    {} p{index};", c_type_field(*ty, ctx));
        }
        let _ = writeln!(typedef, "}} ae_e{eid}_v{vidx};");
        let _ = writeln!(members, "        ae_e{eid}_v{vidx} v{vidx};");
    }
    // A union needs at least one member; enums without payloads get a
    // placeholder so the initializer form stays uniform.
    if members.is_empty() { members.push_str("        char ae_empty;\n"); }
    // A tagged typedef, not an anonymous one: a recursive type spells its
    // enum pointee as `struct ae_e{k} *` inside another struct's definition,
    // before this typedef appears. The tag is forward-declarable; an anonymous
    // struct would give that pointer a distinct, incompatible type.
    let _ = writeln!(typedef, "typedef struct ae_e{eid} {{\n    ae_e{eid}_tag tag;\n    union {{\n{members}    }} u;\n}} ae_e{eid};");
    let mut release = String::new();
    let mut forfeit = String::new();
    let _ = writeln!(release, "static void ae_e{eid}_release(ae_e{eid} *v) {{");
    let _ = writeln!(forfeit, "static void ae_e{eid}_forfeit(ae_e{eid} *v) {{");
    for (vidx, (_, fields)) in def.variants.iter().enumerate() {
        if fields.is_empty() { continue; }
        let _ = writeln!(release, "    if (v->tag == AE_E{eid}_{vidx}) {{");
        let _ = writeln!(forfeit, "    if (v->tag == AE_E{eid}_{vidx}) {{");
        for (index, ty) in fields.iter().enumerate() {
            match ty {
                Type::String => {
                    let _ = writeln!(release, "        ae_str_release(&v->u.v{vidx}.p{index});");
                    let _ = writeln!(forfeit, "        ae_str_forfeit(&v->u.v{vidx}.p{index});");
                }
                Type::Vector(id) => {
                    let fam = vector_family(ctx, *id);
                    let _ = writeln!(release, "        {fam}_release(&v->u.v{vidx}.p{index});");
                    let _ = writeln!(forfeit, "        {fam}_forfeit(&v->u.v{vidx}.p{index});");
                }
                Type::MapOf(id) => {
                    let fam = map_family(ctx, *id);
                    let _ = writeln!(release, "        {fam}_release(&v->u.v{vidx}.p{index});");
                    let _ = writeln!(forfeit, "        {fam}_forfeit(&v->u.v{vidx}.p{index});");
                }
                Type::Bool => {
                    let _ = writeln!(release, "        v->u.v{vidx}.p{index} = false;");
                    let _ = writeln!(forfeit, "        v->u.v{vidx}.p{index} = false;");
                }
                // A payload struct (ADR-0234): a copy struct just zeroes;
                // an owning struct runs the helpers emitted with its typedef.
                Type::Struct(k) if structs[*k].is_copy => {
                    let _ = writeln!(release, "        v->u.v{vidx}.p{index} = (ae_t{k}){{0}};");
                    let _ = writeln!(forfeit, "        v->u.v{vidx}.p{index} = (ae_t{k}){{0}};");
                }
                Type::Struct(k) => {
                    let _ = writeln!(release, "        ae_t{k}_release(&v->u.v{vidx}.p{index});");
                    let _ = writeln!(forfeit, "        ae_t{k}_forfeit(&v->u.v{vidx}.p{index});");
                }
                Type::Enum(_, k) if enums[*k].is_copy => {
                    let _ = writeln!(release, "        v->u.v{vidx}.p{index} = (ae_e{k}){{0}};");
                    let _ = writeln!(forfeit, "        v->u.v{vidx}.p{index} = (ae_e{k}){{0}};");
                }
                Type::Enum(_, k) => {
                    let _ = writeln!(release, "        ae_e{k}_release(&v->u.v{vidx}.p{index});");
                    let _ = writeln!(forfeit, "        ae_e{k}_forfeit(&v->u.v{vidx}.p{index});");
                }
                Type::DynTrait(_) => {
                    let _ = writeln!(release, "        ae_dyn_release(&v->u.v{vidx}.p{index});");
                    let _ = writeln!(forfeit, "        v->u.v{vidx}.p{index} = NULL;");
                }
                _ => {
                    let _ = writeln!(release, "        v->u.v{vidx}.p{index} = 0;");
                    let _ = writeln!(forfeit, "        v->u.v{vidx}.p{index} = 0;");
                }
            }
        }
        release.push_str("    }\n");
        forfeit.push_str("    }\n");
    }
    release.push_str("}\n");
    forfeit.push_str("}\n");
    (typedef, release, forfeit)
}

/// ADR-0234: one prelude payload struct, its field layout, and (for an owning
/// struct) the release/forfeit helpers the enum's own helpers call.
fn emit_payload_struct(out: &mut String, k: usize, structs: &[StructDef], ctx: &CompileContext) {
    let def = &structs[k];
    let _ = writeln!(out, "\ntypedef struct ae_t{k} {{");
    for (name, ty) in &def.fields {
        let _ = writeln!(out, "    {} {name};", c_type_field(*ty, ctx));
    }
    if def.fields.is_empty() { out.push_str("    char ae_empty;\n"); }
    let _ = writeln!(out, "}} ae_t{k};");
    if def.is_copy { return; }
    let mut release = String::new();
    let mut forfeit = String::new();
    for (name, ty) in &def.fields {
        if *ty == Type::String {
            let _ = writeln!(release, "    ae_str_release(&v->{name});");
            let _ = writeln!(forfeit, "    ae_str_forfeit(&v->{name});");
        }
    }
    let _ = writeln!(out, "static void ae_t{k}_release(ae_t{k} *v) {{\n{release}}}");
    let _ = writeln!(out, "static void ae_t{k}_forfeit(ae_t{k} *v) {{\n{forfeit}}}");
}

pub(in crate::frontend) fn emit_enum_layouts(enums: &[EnumDef], from: usize, to: usize, structs: &[StructDef], out: &mut String, ctx: &CompileContext) {
    // User enums (and any caller that wants a contiguous block) emit all three
    // pieces; the prelude path hands them to the pruner instead (ADR-66).
    for eid in from..to {
        let (typedef, release, forfeit) = prelude_enum_pieces(enums, eid, structs, ctx);
        out.push_str(&typedef);
        if !enums[eid].is_copy {
            out.push_str(&release);
            out.push_str(&forfeit);
        }
    }
}

/// One user struct's C layout and ownership helpers (S4.2/B5). By-value struct
/// fields are emitted first; `emitted` also carries the payload structs that
/// were written ahead of the enum naming them, so the later struct pass skips
/// them.
pub(in crate::frontend) fn emit_user_struct_layout(
    out: &mut String,
    sid: usize,
    structs: &[StructDef],
    enums: &[EnumDef],
    emitted: &mut [bool],
    ctx: &CompileContext,
) {
    if emitted[sid] { return; }
    emitted[sid] = true;
    for (_, ty) in &structs[sid].fields {
        if let Type::Struct(k) = ty && *k >= structs.iter().take_while(|def| def.file == PRELUDE).count() {
            emit_user_struct_layout(out, *k, structs, enums, emitted, ctx);
        }
    }
    let def = &structs[sid];
    let mut layout = String::new();
    for (n, ty) in &def.fields {
        let _ = writeln!(layout, "    {} {n};", c_type_field(*ty, ctx));
    }
    if layout.is_empty() {
        layout.push_str("    char ae_empty;\n");
    }
    let mut release = String::new();
    let mut forfeit = String::new();
    let mut activate = "((void)0)".to_owned();
    if let Some(drop_id) = def.drop_fn {
        if def.repr_c {
            let _ = writeln!(release, "    ae_fn_{drop_id}(v);");
        } else {
            let mut live = "ae_live".to_owned();
            while def.fields.iter().any(|(name, _)| name == &live) {
                live.push('_');
            }
            let _ = writeln!(layout, "    bool {live};");
            activate = format!("((value).{live} = true)");
            let _ = writeln!(release, "    if (!v->{live}) return;\n    v->{live} = false;\n    ae_fn_{drop_id}(v);");
            let _ = writeln!(forfeit, "    v->{live} = false;");
        }
    }
    let _ = writeln!(out, "\n#define AE_T{sid}_ACTIVATE(value) {activate}");
    for (n, ty) in &def.fields {
        match ty {
            Type::String => {
                let _ = writeln!(release, "    ae_str_release(&v->{n});");
                let _ = writeln!(forfeit, "    ae_str_forfeit(&v->{n});");
            }
            Type::Vector(id) => {
                let fam = vector_family(ctx, *id);
                let _ = writeln!(release, "    {fam}_release(&v->{n});");
                let _ = writeln!(forfeit, "    {fam}_forfeit(&v->{n});");
            }
            Type::Struct(k) if !structs[*k].is_copy => {
                let _ = writeln!(release, "    ae_t{k}_release(&v->{n});");
                let _ = writeln!(forfeit, "    ae_t{k}_forfeit(&v->{n});");
            }
            Type::MapOf(id) => {
                let fam = map_family(ctx, *id);
                let _ = writeln!(release, "    {fam}_release(&v->{n});");
                let _ = writeln!(forfeit, "    {fam}_forfeit(&v->{n});");
            }
            Type::Enum(_, k) if !enums[*k].is_copy => {
                let _ = writeln!(release, "    ae_e{k}_release(&v->{n});");
                let _ = writeln!(forfeit, "    ae_e{k}_forfeit(&v->{n});");
            }
            Type::DynTrait(_) => {
                let _ = writeln!(release, "    ae_dyn_release(&v->{n});");
                let _ = writeln!(forfeit, "    v->{n} = NULL;");
            }
            other => {
                // Owned fields got a release/forfeit call above. Scalars
                // zero so a released slot reads as visibly empty; copy
                // handles (cell/channel/exec/pool/scope) and views own
                // nothing, so releasing them is a no-op — and their C
                // types are struct values no literal zero can assign.
                match other {
                    Type::Bool => {
                        let _ = writeln!(release, "    v->{n} = false;");
                        let _ = writeln!(forfeit, "    v->{n} = false;");
                    }
                    Type::Int(_) | Type::Float(_) | Type::Char => {
                        let _ = writeln!(release, "    v->{n} = 0;");
                        let _ = writeln!(forfeit, "    v->{n} = 0;");
                    }
                    _ => {}
                }
            }
        }
    }
    let _ = writeln!(out, "\ntypedef struct ae_t{sid} {{\n{layout}}} ae_t{sid};");
    if let Some(drop_id) = def.drop_fn {
        let ret = if def.drop_returns_unit { "void" } else { "int64_t" };
        let _ = writeln!(out, "static {ret} ae_fn_{drop_id}(ae_t{sid} *v);");
    }
    if !def.is_copy {
        let _ = writeln!(out, "static void ae_t{sid}_release(ae_t{sid} *v) {{\n{release}}}");
        let _ = writeln!(out, "static void ae_t{sid}_forfeit(ae_t{sid} *v) {{\n{forfeit}}}");
    }
}
