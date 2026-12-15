use crate::frontend::*;
use super::Emitted;

pub(in crate::frontend) fn release_var(out: &mut String, id: usize, ty: Type, ctx: &CompileContext) {
    match ty {
        Type::Vector(elem_id) => out.push_str(&format!("    {}_release(&v{id});\n", c_output::vector_family(ctx, elem_id))),
        Type::MapOf(map_id) => out.push_str(&format!("    {}_release(&v{id});\n", c_output::map_family(ctx, map_id))),
        Type::Struct(k) => out.push_str(&format!("    ae_t{k}_release(&v{id});\n")),
        Type::Enum(_, k) => out.push_str(&format!("    ae_e{k}_release(&v{id});\n")),
        Type::DynTrait(_) => out.push_str(&format!("    ae_dyn_release(&v{id});\n")),
        // A never-joined handle leaks its thread slot (spec/concurrency.md
        // §1 rule 3); the release is idempotent because wait nulls the
        // variable first.
        Type::Thread(_) => out.push_str(&format!("    ae_free(v{id});\n")),
        // The cell is process-lifetime (spec/concurrency.md §8): nothing
        // releases it, and copies share it. Shared boxes keep the
        // documented process-lifetime baseline (a registry cleanup frees
        // them at exit). Mutexes are refcounted: a scope-exit release drops
        // the handle's reference and the last release closes the native
        // handle (no leaked kernel object on a long-lived server).
        Type::Atomic | Type::Shared(_) | Type::Chan => {}
        Type::Mutex => out.push_str(&format!("    ae_mutex_release(v{id});\n")),
        // ADR-0216: scope exit unlocks the mutex guard (idempotent if moved).
        Type::Guard => out.push_str(&format!("    ae_mutex_unlock(&v{id});\n")),
        Type::TaskScope => out.push_str(&format!("    ae_scope_release(&v{id});\n")),
        // A view borrows another owner's bytes and releases nothing
        // (ADR-0245 stage 2: a heap view binds like any other view).
        Type::StrView => {}
        Type::VectorRef(_) => {}
        Type::MapRef(_) => {}
        _ => out.push_str(&format!("    ae_str_release(&v{id});\n")),
    }
}
// Release one enum payload or struct field in place, addressed by an arbitrary
// C lvalue. Propagation discards Ok/Some payloads it does not bind, and those
// payloads may be any owned type, not just strings (ADR-34).
pub(in crate::frontend) fn release_member(out: &mut String, member: &str, ty: Type, ctx: &CompileContext) {
    match ty {
        Type::Vector(elem_id) => out.push_str(&format!("    {}_release(&{member});\n", c_output::vector_family(ctx, elem_id))),
        Type::MapOf(map_id) => out.push_str(&format!("    {}_release(&{member});\n", c_output::map_family(ctx, map_id))),
        Type::Struct(k) => out.push_str(&format!("    ae_t{k}_release(&{member});\n")),
        Type::Enum(_, k) => out.push_str(&format!("    ae_e{k}_release(&{member});\n")),
        Type::DynTrait(_) => out.push_str(&format!("    ae_dyn_release(&{member});\n")),
        // A view member releases nothing (it borrows another owner's bytes).
        Type::StrView => {}
        Type::VectorRef(_) | Type::MapRef(_) => {}
        _ => out.push_str(&format!("    ae_str_release(&{member});\n")),
    }
}
// An owned temporary (not a named slot) that a statement has finished using.
pub(in crate::frontend) fn drop_owned_temp(out: &mut String, emitted: &Emitted, ctx: &CompileContext) {
    match emitted.ty {
        Type::Vector(elem_id) => out.push_str(&format!("    {}_release(&{});\n", c_output::vector_family(ctx, elem_id), emitted.text)),
        Type::String => out.push_str(&format!("    ae_str_release(&{});\n", emitted.text)),
        Type::MapOf(map_id) => out.push_str(&format!("    {}_release(&{});\n", c_output::map_family(ctx, map_id), emitted.text)),
        Type::Struct(k) => out.push_str(&format!("    ae_t{k}_release(&{});\n", emitted.text)),
        Type::Enum(_, k) => out.push_str(&format!("    ae_e{k}_release(&{});\n", emitted.text)),
        Type::DynTrait(_) => out.push_str(&format!("    ae_dyn_release(&{});\n", emitted.text)),
        Type::Guard => out.push_str(&format!("    ae_mutex_unlock(&{});\n", emitted.text)),
        Type::TaskScope => out.push_str(&format!("    ae_scope_release(&{});\n", emitted.text)),
        // Shared/mutex handles are copy-semantics: no temporary release
        // (the documented process-lifetime baseline; refcount wiring is a
        // separate slice).
        _ => out.push_str(&format!("    free({});\n", emitted.text)),
    }
}
pub(in crate::frontend) fn null_moves(out: &mut String, moves: &[(usize, Type)], ctx: &CompileContext) {
    for &(id, ty) in moves {
        match ty {
            Type::Vector(elem_id) => out.push_str(&format!("    {}_forfeit(&v{id});\n", c_output::vector_family(ctx, elem_id))),
            Type::String => out.push_str(&format!("    ae_str_forfeit(&v{id});\n")),
            Type::MapOf(map_id) => out.push_str(&format!("    {}_forfeit(&v{id});\n", c_output::map_family(ctx, map_id))),
            Type::Struct(k) => out.push_str(&format!("    ae_t{k}_forfeit(&v{id});\n")),
            Type::Enum(_, k) => out.push_str(&format!("    ae_e{k}_forfeit(&v{id});\n")),
            Type::DynTrait(_) => out.push_str(&format!("    v{id} = NULL;\n")),
            Type::Guard => out.push_str(&format!("    v{id}.lock = NULL;\n")),
            Type::TaskScope => out.push_str(&format!("    v{id}.state = NULL;\n")),
            _ => out.push_str(&format!("    v{id} = NULL;\n")),
        }
    }
}

/// Zero one moved member in place so its owner's release frees it no more.
/// The member is a full C lvalue (`v3.inner.name`).
pub(in crate::frontend) fn forfeit_member(out: &mut String, member: &str, ty: Type, ctx: &CodegenCtx<'_>) {
    match ty {
        Type::String => out.push_str(&format!("    ae_str_forfeit(&{member});\n")),
        Type::Vector(elem_id) => out.push_str(&format!("    {}_forfeit(&{member});\n", c_output::vector_family(ctx, elem_id))),
        Type::MapOf(map_id) => out.push_str(&format!("    {}_forfeit(&{member});\n", c_output::map_family(ctx, map_id))),
        Type::Struct(k) => out.push_str(&format!("    ae_t{k}_forfeit(&{member});\n")),
        Type::Enum(_, k) => out.push_str(&format!("    ae_e{k}_forfeit(&{member});\n")),
        Type::DynTrait(_) => out.push_str(&format!("    {member} = NULL;\n")),
        Type::Thread(_) => out.push_str(&format!("    {member} = NULL;\n")),
        Type::Guard => out.push_str(&format!("    {member}.lock = NULL;\n")),
        Type::TaskScope => out.push_str(&format!("    {member}.state = NULL;\n")),
        _ => {}
    }
}
