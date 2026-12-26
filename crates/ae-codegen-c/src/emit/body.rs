//! Function, body and module assembly: C names, declarations, definitions and
//! the main wrapper.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use ae_mir::Body;
use ae_ty::{DefId, TyKind};

use super::EmitConfig;
use super::stmt::{emit_statement, emit_terminator};
use crate::CodegenError;
use crate::types::ModuleTypes;

pub(crate) fn build_fn_name_map(bodies: &[Body]) -> (Vec<String>, BTreeMap<DefId, String>) {
    let mut names = Vec::with_capacity(bodies.len());
    let mut used = BTreeMap::<String, usize>::new();
    let mut def_map = BTreeMap::new();

    for body in bodies {
        // A `#[no_mangle]` exposure keeps its own name verbatim: the symbol
        // is part of the unit's C interface, with external linkage (M2.12 U7).
        let base = match &body.exposure {
            Some(c_name) => c_name.clone(),
            None => sanitize_fn_name(&body.name),
        };
        let count = used.entry(base.clone()).or_insert(0);
        let unique = if *count == 0 {
            base
        } else {
            format!("{base}_{}", *count)
        };
        *count += 1;

        if let Some(def_id) = body.def {
            def_map.insert(def_id, unique.clone());
        }
        names.push(unique);
    }

    (names, def_map)
}

fn sanitize_fn_name(name: &str) -> String {
    let mut out = String::from("ae_fn_");
    if name.is_empty() {
        out.push_str("anon");
        return out;
    }
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out
}

pub(crate) fn emit_fn_decl(out: &mut String, body: &Body, c_name: &str, types: &ModuleTypes) {
    let ret_ty = body
        .locals
        .first()
        .map(|l| l.ty)
        .unwrap_or(TyKind::Unit);
    let ret_c_ty = types.c_type(ret_ty);
    let _ = write!(out, "{ret_c_ty} {c_name}(");
    if body.arg_count == 0 {
        out.push_str("void");
    } else {
        for i in 0..body.arg_count {
            if i > 0 {
                out.push_str(", ");
            }
            let local_idx = i + 1;
            let arg_ty = body
                .locals
                .get(local_idx)
                .map(|l| l.ty)
                .unwrap_or(TyKind::Unit);
            let _ = write!(out, "{} _{local_idx}", types.c_type(arg_ty));
        }
    }
    out.push(')');
}

pub(crate) fn emit_fn_body(
    out: &mut String,
    body: &Body,
    c_name: &str,
    types: &ModuleTypes,
    def_map: &BTreeMap<DefId, String>,
) -> Result<(), CodegenError> {
    emit_fn_decl(out, body, c_name, types);
    out.push_str(" {\n");

    // Declare return place _0 and non-arg locals (_1..=arg_count are parameters).
    for (idx, decl) in body.locals.iter().enumerate() {
        if idx >= 1 && idx <= body.arg_count {
            let _ = writeln!(out, "    (void)_{idx};");
            continue;
        }
        let c_ty = types.c_type(decl.ty);
        let _ = writeln!(out, "    {c_ty} _{idx} = {{0}};");
        let _ = writeln!(out, "    (void)_{idx};");
    }

    let bb0_targeted = body.basic_blocks.iter().any(|bb| {
        bb.terminator
            .as_ref()
            .is_some_and(|t| t.kind.successors().contains(&ae_mir::BasicBlockId::ENTRY))
    });

    for (bb_idx, bb) in body.basic_blocks.iter().enumerate() {
        if bb_idx == 0 && !bb0_targeted {
            out.push_str("    if (0) { goto bb0; }\n");
        }
        let _ = writeln!(out, "bb{bb_idx}: ;");

        for stmt in &bb.statements {
            emit_statement(out, body, stmt, types, def_map)?;
        }

        if let Some(term) = &bb.terminator {
            emit_terminator(out, body, term, types, def_map)?;
        } else {
            return Err(CodegenError::UnsupportedFeature {
                body_name: body.name.clone(),
                detail: format!("bb{bb_idx} missing terminator"),
            });
        }
    }

    out.push_str("}\n\n");
    Ok(())
}

/// Foreign `extern "C"` prototypes, in declaration order. Symbols this unit
/// defines, and symbols the runtime preamble already supplies, are omitted.
pub(crate) fn emit_extern_decls(
    out: &mut String,
    bodies: &[Body],
    types: &ModuleTypes,
    defined: &BTreeMap<DefId, String>,
) {
    let mut seen = BTreeSet::new();
    let defined_names: BTreeSet<&str> = defined.values().map(String::as_str).collect();
    let mut decls: Vec<(DefId, String, Vec<TyKind>, TyKind)> = Vec::new();
    for body in bodies {
        for (def, symbol) in &body.meta.externs {
            if !seen.insert(*def) {
                continue;
            }
            if defined_names.contains(symbol.as_str()) || super::stmt::runtime_extern(symbol) {
                continue;
            }
            let (params, ret) = body
                .meta
                .extern_sigs
                .get(def)
                .cloned()
                .unwrap_or_else(|| (Vec::new(), TyKind::Unit));
            decls.push((*def, symbol.clone(), params, ret));
        }
    }
    decls.sort_by_key(|(def, _, _, _)| def.0);
    let wrote = !decls.is_empty();
    for (_, symbol, params, ret) in decls {
        let ret_c = types.c_type(ret);
        if params.is_empty() {
            let _ = writeln!(out, "{ret_c} {symbol}(void);");
        } else {
            let args = params
                .iter()
                .enumerate()
                .map(|(i, ty)| format!("{} v{i}", types.c_type(*ty)))
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(out, "{ret_c} {symbol}({args});");
        }
    }
    if wrote {
        out.push('\n');
    }
}

pub(crate) fn emit_main_wrapper(
    out: &mut String,
    bodies: &[Body],
    fn_names: &[String],
    _config: &EmitConfig,
) -> Result<(), CodegenError> {
    if bodies.is_empty() {
        return Err(CodegenError::InvalidEntry {
            detail: "cannot emit main wrapper for an empty module".to_owned(),
        });
    }

    let entry_idx = bodies
        .iter()
        .position(|b| b.name == "main")
        .unwrap_or(0);
    let entry_body = &bodies[entry_idx];
    let entry_c_name = &fn_names[entry_idx];

    if entry_body.arg_count != 0 {
        return Err(CodegenError::InvalidEntry {
            detail: format!(
                "entry function `{}` must take 0 arguments for main wrapper (found {})",
                entry_body.name, entry_body.arg_count
            ),
        });
    }

    let ret_ty = entry_body
        .locals
        .first()
        .map(|l| l.ty)
        .unwrap_or(TyKind::Unit);

    out.push_str(
        "int main(int argc, char **argv) {\n    ae_argc_g = argc;\n    ae_argv_g = argv;\n    int ae_plugin_worker_status = ae_plugin_worker_hook(argc, argv);\n    if (ae_plugin_worker_status >= 0) return ae_plugin_worker_status;\n",
    );
    match ret_ty {
        TyKind::Int(_) | TyKind::Char => {
            let _ = writeln!(out, "    return (int){entry_c_name}();");
        }
        TyKind::Bool => {
            let _ = writeln!(out, "    return {entry_c_name}() ? 1 : 0;");
        }
        _ => {
            let _ = writeln!(out, "    (void){entry_c_name}();");
            out.push_str("    return 0;\n");
        }
    }
    out.push_str("}\n");
    Ok(())
}
