//! Whole-program C translation unit assembly.

use std::fmt::Write as _;

use super::*;
use super::c_types::{c_return, c_type, c_type_field, gmap_copy_thunk, gmap_drop_thunk, gvec_drop_thunk};
use super::layouts::{emit_enum_layouts, emit_user_struct_layout, prelude_enum_pieces};
use super::prune::{ae_symbols, prelude_macro_prefixes, prune_runtime, runtime_result_aliases};

/// `full` is the self-contained C translation unit that `emit-c` prints.
/// `runtime_len` marks where the program-specific suffix begins: the runtime
/// part is the reachable subset of the fixed runtime prefix, the suffix holds
/// user layouts and functions. Both views come from one string so they cannot
/// disagree about what the program means.
pub(in crate::frontend) struct GeneratedC {
    pub(in crate::frontend) full: String,
    runtime_len: usize,
}

impl GeneratedC {
    pub(in crate::frontend) fn into_parts(mut self) -> (String, String) {
        let user = self.full.split_off(self.runtime_len);
        (self.full, user)
    }
}

fn emit_body(function: &Function, out: &mut String, ctx: &CompileContext, structs: &[StructDef], enums: &[EnumDef]) -> Result<(), String> {
    let cg = codegen::CodegenCtx { ctx, structs, enums };
    if codegen_mir::enabled() {
        let prepared = mir::prepare_function(function, ctx)?;
        codegen_mir::emit_function_body(&prepared, out, &cg);
    } else {
        emit_statements(&function.body, out, &mut 0, &cg);
    }
    Ok(())
}

pub(in crate::frontend) fn emit_program(program: &mut Program) -> Result<GeneratedC, String> {
    let files = &program.files;
    let structs = &program.structs;
    let enums = &program.enums;
    let prelude_count = prelude_enums().0.len();
    // Fallible built-ins and platform helpers name prelude enum types, so the
    // prelude layouts come before runtime_ex.c. Their order is checked here
    // rather than trusted; a reordered prelude would silently change payload
    // ids in generated code.
    let names: Vec<&str> = enums.iter().take(6).map(|def| def.name).collect();
    if names != ["ReadResult", "IntResult", "DirResult", "FileResult", "StatusResult", "BoolResult"] {
        return Err(format!("internal: prelude enums must be registered first and in order, found {names:?}"));
    }
    // The runtime reaches the pruner in three parts (ADR-66): the core, the
    // platform extensions, and one layout piece-triple per prelude enum. The
    // pruner emits a prelude layout only when the program references it, so a
    // program that uses no fallible built-in carries none of their layouts.
    let core = include_str!("../../runtime.c");
    let ex = include_str!("../../runtime_ex.c");
    let prelude: Vec<(String, String, String)> = (0..prelude_count)
        .map(|eid| prelude_enum_pieces(enums, eid, structs, &program.ctx))
        .collect();
    let mut out = String::new();
    if program.ctx.has_dyn_traits() {
        out.push_str("typedef struct AeDynObj AeDynObj;\n");
    }
    // Struct layouts and their ownership helpers. Release zeroes every field
    // and frees owned ones; forfeit only zeroes (the value moved elsewhere).
    // The prelude payload structs (ADR-0234) ride with the prelude enum layout
    // that stores them, so they are emitted there and skipped here.
    let prelude_payloads = structs.iter().take_while(|def| def.file == PRELUDE).count();
    // S4.2/B5: a user enum variant may store a user struct by value. Its
    // typedef and ownership helpers must exist before the enum layout names
    // the struct, so each enum flushes its payload structs first. Declaration
    // order guarantees any enum field inside such a struct was declared
    // before the enum being emitted, so that enum's layout is already out.
    let mut payload_structs = vec![false; structs.len()];
    for eid in prelude_count..enums.len() {
        for (_, fields) in &enums[eid].variants {
            for ty in fields {
                if let Type::Struct(k) = ty && *k >= prelude_payloads {
                    emit_user_struct_layout(&mut out, *k, structs, enums, &mut payload_structs, &program.ctx);
                }
            }
        }
        // User enums are emitted after the runtime prefix. runtime_ex.c only
        // names prelude ids, so this does not change any type it can
        // reference.
        emit_enum_layouts(enums, eid, eid + 1, structs, &mut out, &program.ctx);
    }
    // Emission order: a struct whose field holds another struct BY VALUE
    // needs the inner typedef and its release/forfeit helpers emitted first
    // (C reads the typedef name at the field declaration and the helpers at
    // the release body). Declaration order used to guarantee that; the
    // self-reference registration reserves the outer slot before its fields
    // resolve, so a nested instantiation can now land after the container.
    // Walk the by-value edges in DFS post-order; pointer fields impose no
    // order (they spell the struct's tag) and by-value cycles cannot exist
    // (the layout would never terminate).
    let mut order = Vec::with_capacity(structs.len() - prelude_payloads);
    {
        let mut done = vec![false; structs.len()];
        let mut visiting = vec![false; structs.len()];
        fn visit(
            sid: usize,
            structs: &[StructDef],
            start: usize,
            done: &mut [bool],
            visiting: &mut [bool],
            order: &mut Vec<usize>,
        ) {
            if sid < start || done[sid] { return; }
            if visiting[sid] { return; }
            visiting[sid] = true;
            for (_, ty) in &structs[sid].fields {
                if let Type::Struct(k) = ty {
                    visit(*k, structs, start, done, visiting, order);
                }
            }
            visiting[sid] = false;
            done[sid] = true;
            order.push(sid);
        }
        for sid in prelude_payloads..structs.len() {
            visit(sid, structs, prelude_payloads, &mut done, &mut visiting, &mut order);
        }
    }
    for sid in order {
        if payload_structs[sid] { continue; }
        emit_user_struct_layout(&mut out, sid, structs, enums, &mut payload_structs, &program.ctx);
    }
    // The `extern "C"` declarations' prototypes (M2.12 slice 4): the call
    // site emits the C symbol bare, so without a prototype every foreign
    // call is an implicit declaration — an error at C99 and UB at C89 (the
    // implicit `int` return truncates i64). The prototypes sit after the
    // struct typedefs, so a `#[repr(C)]` parameter names a complete type.
    for (c_name, params, ret) in program.ctx.extern_declarations() {
        let params_c = if params.is_empty() {
            "void".to_owned()
        } else {
            params.iter().enumerate().map(|(index, ty)| c_type(*ty, index, true, &program.ctx)).collect::<Vec<_>>().join(", ")
        };
        out.push_str(&format!("{} {}({});
", c_return(ret, &program.ctx), c_name, params_c));
    }

    let all: Vec<&Function> = files.iter().flatten().collect();
    for function in &all {
        if function.is_main { continue; }
        let non_unit_params: Vec<_> = function.params.iter().copied().filter(|&(_, ty)| ty != Type::Unit).collect();
        let params = if non_unit_params.is_empty() { "void".to_owned() } else { non_unit_params.iter().map(|&(id, ty)| c_type(ty, id, false, &program.ctx)).collect::<Vec<_>>().join(", ") };
        let ret = c_return(function.returns, &program.ctx);
        out.push_str(&format!("\nAE_USED static {ret} ae_fn_{}({params});\n", function.id));
    }
    // Thread support (ADR-0214): the context layouts and trampolines the
    // program's spawn sites reference, then the one slot type. They sit after
    // the functions they call and before the bodies that call them. The
    // return value is the context's first member, so wait reads it without
    // knowing the capture layout.
    let spawned: Vec<crate::frontend::closures::SpawnedThread> = program.ctx.take_spawned();
    if !spawned.is_empty() {
        out.push_str("
typedef struct { void *native; void *ctx; void (*release)(void *); } ae_thread_slot;
");
    }
    for entry in &spawned {
        match entry {
            crate::frontend::closures::SpawnedThread::Closure { fn_id, captures, borrows, ret } => {
                let mut all = captures.clone();
                all.extend(borrows.iter().map(|(_, ty)| *ty));
                let fields = all.iter().enumerate()
                    .map(|(index, ty)| format!("    {} f{index};
", c_type_field(*ty, &program.ctx)))
                    .collect::<Vec<_>>().join("");
                out.push_str(&format!("
typedef struct {{
    {} ret;
{fields}}} ae_thread_ctx_{fn_id};
", c_type_field(*ret, &program.ctx)));
                // A mutex capture is copy-semantics: the ctx store copies
                // the handle, so the copy must take a reference, and the
                // release paired with wait's ctx free drops it. Shared
                // boxes keep the process-lifetime baseline (registry
                // cleanup at exit), so only mutexes need the pairing.
                let mutex_fields: Vec<usize> = all.iter().enumerate()
                    .filter(|(_, ty)| matches!(**ty, crate::frontend::Type::Mutex))
                    .map(|(index, _)| index)
                    .collect();
                if !mutex_fields.is_empty() {
                    let releases = mutex_fields.iter()
                        .map(|index| format!("    ae_mutex_release(c->f{index});
"))
                        .collect::<Vec<_>>().join("");
                    out.push_str(&format!("
static void ae_thread_ctx_release_{fn_id}(ae_thread_ctx_{fn_id} *c) {{
{releases}}}
"));
                }
                let arguments = if all.is_empty() {
                    String::new()
                } else {
                    (0..all.len()).map(|index| format!("c->f{index}")).collect::<Vec<_>>().join(", ")
                };
                out.push_str(&format!("static void ae_thread_entry_{fn_id}(void *raw) {{
    ae_thread_ctx_{fn_id} *c = raw;
    c->ret = ae_fn_{fn_id}({arguments});
}}
"));
            }
            crate::frontend::closures::SpawnedThread::FnValue { sig, ret } => {
                let ret_c = c_type_field(*ret, &program.ctx);
                out.push_str(&format!("
typedef struct {{
    {ret_c} ret;
    {ret_c} (*fn)(void);
}} ae_thread_fncall_{sig};
"));
                out.push_str(&format!("static void ae_thread_entry_f{sig}(void *raw) {{
    ae_thread_fncall_{sig} *c = raw;
    c->ret = c->fn();
}}
"));
            }
        }
    }
    out.push_str(&emit_dyn_support(&program.ctx, structs, enums));
    // Function bodies are emitted into their own buffer: a generic vector of
    // owned elements needs one drop thunk per element type, and the thunks
    // must be defined before their first use. Scanning the finished bodies
    // keeps the emitted set exact (an interned element the program never
    // stores names no thunk and keeps no runtime unit alive).
    let mut bodies = String::new();
    for function in &all {
        if function.is_main { continue; }
        let non_unit_params: Vec<_> = function.params.iter().copied().filter(|&(_, ty)| ty != Type::Unit).collect();
        let params = if non_unit_params.is_empty() { "void".to_owned() } else { non_unit_params.iter().map(|&(id, ty)| c_type(ty, id, true, &program.ctx)).collect::<Vec<_>>().join(", ") };
        let ret = c_return(function.returns, &program.ctx);
        let signature = match program.ctx.exposure_name(function.id) {
            // A `#[no_mangle]` exposure keeps its own name with external
            // linkage (M2.12 U7); the rest stay internal to the unit.
            Some(name) => format!("{ret} {name}({params})"),
            None => format!("AE_USED static {ret} ae_fn_{}({params})", function.id),
        };
        bodies.push_str(&format!("\n{signature} {{\n"));
        emit_body(function, &mut bodies, &program.ctx, structs, enums)?;
        // Defensive backstop: even a future control-flow analysis bug must not
        // produce a C function that falls through without returning a value.
        bodies.push_str("    ae_fail(\"function exited without return\", 0, 0);\n}\n");
    }
    let main = all.iter().find(|f| f.is_main).expect("load_program checks exactly one main");
    let mut main_buf = String::new();
    emit_body(main, &mut main_buf, &program.ctx, structs, enums)?;
    bodies.push_str("\nint main(int argc, char **argv) {\n    ae_args_init(argc, argv);\n    ae_argc_g = (int64_t)argc;\n    ae_argv_g = argv;\n");
    if bodies.contains("ae_plugin_open") || main_buf.contains("ae_plugin_open") {
        bodies.push_str("    int ae_plugin_worker_status = ae_plugin_worker_hook(argc, argv);\n");
        bodies.push_str("    if (ae_plugin_worker_status >= 0) return ae_plugin_worker_status;\n");
    }
    bodies.push_str(&main_buf);
    bodies.push_str("    if (fflush(NULL) == EOF) return 1;\n    return 0;\n}\n");
    // Drop thunks for the owned element types the bodies actually name.
    {
        let mut needed: Vec<usize> = Vec::new();
        for symbol in ae_symbols(&bodies) {
            if let Some(id) = symbol.strip_prefix("ae_gdrop").and_then(|digits| digits.parse::<usize>().ok())
                && id < program.ctx.vector_elem_count() && !needed.contains(&id) {
                    needed.push(id);
                }
        }
        needed.sort_unstable();
        for id in needed {
            if let Some(thunk) = gvec_drop_thunk(&program.ctx, id, structs, enums) {
                out.push_str(&thunk);
            }
        }
        let mut maps: Vec<usize> = Vec::new();
        let mut copies: Vec<usize> = Vec::new();
        for symbol in ae_symbols(&bodies) {
            if let Some(id) = symbol.strip_prefix("ae_gmdrop").and_then(|digits| digits.parse::<usize>().ok())
                && id < program.ctx.map_types_count() && !maps.contains(&id) {
                    maps.push(id);
                }
            if let Some(id) = symbol.strip_prefix("ae_gmcopy").and_then(|digits| digits.parse::<usize>().ok())
                && id < program.ctx.map_types_count() && !copies.contains(&id) {
                    copies.push(id);
                }
        }
        maps.sort_unstable();
        copies.sort_unstable();
        for id in maps {
            if let Some(thunk) = gmap_drop_thunk(&program.ctx, structs, enums, id) {
                out.push_str(&thunk);
            }
        }
        for id in copies {
            if let Some(thunk) = gmap_copy_thunk(&program.ctx, structs, enums, id) {
                out.push_str(&thunk);
            }
        }
    }
    out.push_str(&bodies);
    let mut fn_typedefs = String::new();
    if out.contains("ae_fn_t") {
        let mut roots = Vec::new();
        let bytes = out.as_bytes();
        let mut i = 0usize;
        while i + 7 <= bytes.len() {
            if &bytes[i..i + 7] == b"ae_fn_t"
                && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
            {
                let mut end = i + 7;
                while end < bytes.len() && bytes[end].is_ascii_digit() { end += 1; }
                if end > i + 7 && (end == bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_'))
                    && let Ok(sig) = out[i + 7..end].parse::<usize>()
                    && !roots.contains(&sig)
                {
                    roots.push(sig);
                }
                i = end;
                continue;
            }
            i += 1;
        }
        fn visit_sig(sig: usize, ctx: &CompileContext, seen: &mut HashSet<usize>, order: &mut Vec<usize>) {
            if !seen.insert(sig) { return; }
            let (params, ret) = ctx.fn_sig(sig);
            for p in params {
                if let Type::Fn(inner) = p { visit_sig(inner, ctx, seen, order); }
            }
            if let Type::Fn(inner) = ret { visit_sig(inner, ctx, seen, order); }
            order.push(sig);
        }
        let mut seen = HashSet::new();
        let mut order = Vec::new();
        for sig in roots { visit_sig(sig, &program.ctx, &mut seen, &mut order); }
        for sig in order {
            let (params, ret) = program.ctx.fn_sig(sig);
            let c_params = if params.is_empty() {
                "void".to_owned()
            } else {
                params.iter().map(|t| match t {
                    Type::VectorRef(_) | Type::StructRef(_) | Type::StructMut(_) | Type::ArrayOf(..) => c_type(*t, 0, false, &program.ctx),
                    _ => t.c_temp(&program.ctx).trim_end().to_owned(),
                }).collect::<Vec<_>>().join(", ")
            };
            let c_ret = c_return(ret, &program.ctx);
            let _ = writeln!(fn_typedefs, "typedef {c_ret} (*ae_fn_t{sig})({c_params});");
        }
    }
    // The fixed prefix is program-independent; emit only its reachable part.
    // `split_off` avoids copying the 100 KB runtime text.
    let user = if fn_typedefs.is_empty() { out } else { format!("{fn_typedefs}{out}") };
    // MinGW's stdio macros expand field names such as `stdout` in user
    // structs and field accesses. The runtime prefix needs those macros, so
    // suspend them only around the generated user translation unit.
    let user = format!(
        "#if defined(_WIN32)\n\
         #pragma push_macro(\"stdout\")\n\
         #pragma push_macro(\"stderr\")\n\
         #pragma push_macro(\"stdin\")\n\
         #undef stdout\n\
         #undef stderr\n\
         #undef stdin\n\
         #endif\n\
         {user}\n\
         #if defined(_WIN32)\n\
         #pragma pop_macro(\"stdin\")\n\
         #pragma pop_macro(\"stderr\")\n\
         #pragma pop_macro(\"stdout\")\n\
         #endif\n"
    );
    let prefixes = prelude_macro_prefixes(enums);
    let aliases = runtime_result_aliases(enums);
    let (full, pruned_len) = prune_runtime(core, ex, &prelude, &prefixes, &aliases, &user);
    Ok(GeneratedC { full, runtime_len: pruned_len })
}
