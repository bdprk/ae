//! Type discovery, C11 type mapping, and topological `typedef` emission.

mod collect;
mod dyn_vtables;
mod emit;
mod infer;
mod names;

use std::collections::{BTreeMap, BTreeSet};

use ae_mir::DynVtableInfo;
use ae_ty::{DefId, TyKind};

pub(crate) use names::{c_type_name, c_type_name_in, int_c_bounds};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum TypeDefKey {
    Struct(usize),
    Closure(usize),
    Enum(usize),
    Array(usize, usize),
    FnSig(usize),
}

/// Discovered aggregate/array layouts across all bodies in a module.
#[derive(Debug, Default)]
pub(crate) struct ModuleTypes {
    pub structs: BTreeMap<usize, Vec<Option<TyKind>>>,
    pub closures: BTreeMap<usize, Vec<Option<TyKind>>>,
    pub enums: BTreeMap<usize, BTreeMap<usize, Vec<Option<TyKind>>>>,
    pub arrays: BTreeMap<(usize, usize), Option<TyKind>>,
    /// Raw-pointer interner id -> pointee type, carried on each body.
    pub pointees: BTreeMap<usize, TyKind>,
    /// Function-pointer signature id -> (params, return), carried on each
    /// body; the emitter spells `ae_fn_t{id}` from it.
    pub fn_sigs: BTreeMap<usize, (Vec<TyKind>, TyKind)>,
    /// Struct id -> (user drop function, its return type, live-flag member).
    pub drop_fns: BTreeMap<usize, (DefId, TyKind, String)>,
    /// Vector element interner id -> element type, carried on each body.
    pub vector_elems: BTreeMap<usize, TyKind>,
    /// Slice element interner id -> element type, carried on each body.
    pub slice_elems: BTreeMap<usize, TyKind>,
    /// Map interner id -> (key type, value type), carried on each body.
    pub map_types: BTreeMap<usize, (TyKind, TyKind)>,
    /// Closure/function DefId -> captured slot types, for spawn entry
    /// trampolines (the lifted function's parameters are those slots).
    pub task_spawns: BTreeMap<DefId, Vec<TyKind>>,
    /// Thread spawn sites: closure DefId -> (captured slots, return type).
    pub thread_spawns: BTreeMap<DefId, (Vec<TyKind>, TyKind)>,
    /// Thread spawn sites whose callable is a `fn() -> T` value rather than a
    /// closure literal. The callable rides the context, so each signature
    /// needs its own context struct and trampoline (ADR-0214).
    pub thread_fn_spawns: BTreeSet<usize>,
    /// Vtable id -> trait object layout, merged from the module's bodies.
    pub dyn_vtables: BTreeMap<usize, DynVtableInfo>,
    /// Whether any type in the module mentions `dyn Trait`; the prelude
    /// defines `AeDynObj` only when it is needed.
    pub has_dyn_traits: bool,
}

impl ModuleTypes {
    /// The element type of a vector interner id, when the body carried it.
    pub fn vector_elem(&self, id: usize) -> Option<TyKind> {
        self.vector_elems.get(&id).copied()
    }

    /// The element type of a slice interner id, when the body carried it.
    pub fn slice_elem(&self, id: usize) -> Option<TyKind> {
        self.slice_elems.get(&id).copied()
    }

    /// The (key, value) types of a map interner id, when the body carried
    /// them.
    pub fn map_types(&self, id: usize) -> Option<(TyKind, TyKind)> {
        self.map_types.get(&id).copied()
    }

    /// The C name of `ty`, resolving the map families through this module's
    /// interner table (a string-valued map spells `ae_maps`).
    pub fn c_type(&self, ty: TyKind) -> String {
        c_type_name_in(&self.map_types, ty)
    }

    /// The C expression naming a per-element drop thunk (`NULL` for a Copy
    /// element kind). The thunks release the value in place so the vector can
    /// drop every element it owns.
    pub fn elem_drop_expr(&self, ty: TyKind) -> String {
        match ty {
            TyKind::String => "ae_str_release_elem".to_owned(),
            TyKind::Struct(id) if self.structs.contains_key(&id) => {
                format!("ae_rel_struct_elem_{id}")
            }
            TyKind::Enum(_, id) if self.enums.contains_key(&id) => {
                format!("ae_rel_enum_elem_{id}")
            }
            TyKind::Vector(_) => "ae_vec_release_elem".to_owned(),
            TyKind::MapOf(id) => {
                let family = match self.map_types.get(&id) {
                    Some((TyKind::String, TyKind::String)) => "ae_maps",
                    Some((TyKind::String, TyKind::Int(ae_ty::IntTy::I64) | TyKind::Float(_))) => "ae_map",
                    Some((TyKind::Int(_), TyKind::Float(_))) => "ae_imapf",
                    Some((TyKind::Int(_), TyKind::String)) => "ae_imaps",
                    Some((TyKind::Int(_), TyKind::Int(ae_ty::IntTy::I64))) => "ae_imap",
                    Some(_) => "ae_gmap",
                    _ => "ae_map",
                };
                format!("{family}_release_elem")
            }
            TyKind::DynTrait(_) => "ae_dyn_release_elem".to_owned(),
            _ => "NULL".to_owned(),
        }
    }

    /// True when a struct's bytes can be duplicated with `memcpy`: every
    /// field is a scalar, a Copy nested struct, or another memcpy-only shape.
    pub fn struct_memcpy_ok(&self, id: usize) -> bool {
        let Some(fields) = self.structs.get(&id) else { return false; };
        fields.iter().all(|field| match field {
            Some(TyKind::String | TyKind::Vector(_) | TyKind::MapOf(_)) => false,
            Some(TyKind::Struct(inner)) => self.struct_memcpy_ok(*inner),
            Some(TyKind::Enum(_, eid)) => self.enum_memcpy_ok(*eid),
            Some(_) | None => true,
        })
    }

    /// True when an enum's bytes can be duplicated with `memcpy`: every
    /// payload is a scalar, a memcpy-ok struct, or another memcpy-ok enum.
    pub fn enum_memcpy_ok(&self, id: usize) -> bool {
        let Some(variants) = self.enums.get(&id) else { return false; };
        variants.values().all(|fields| {
            fields.iter().all(|field| match field {
                None => true,
                Some(TyKind::String | TyKind::Vector(_) | TyKind::MapOf(_)) => false,
                Some(TyKind::Struct(sid)) => self.struct_memcpy_ok(*sid),
                Some(TyKind::Enum(_, inner)) => *inner != id && self.enum_memcpy_ok(*inner),
                Some(_) => true,
            })
        })
    }

    /// Element kinds whose storage the vector runtime can release. Containers
    /// that need their own model (maps) and inline arrays fail closed until
    /// their stage lands.
    pub fn elem_supported(&self, ty: TyKind) -> bool {
        !matches!(
            ty,
            TyKind::ArrayOf(_, _)
                | TyKind::Thread(_)
                | TyKind::Guard
                | TyKind::TaskScope
                | TyKind::Shared(_)
                | TyKind::Mutex
                | TyKind::Chan
                | TyKind::Exec
                | TyKind::Pool
                | TyKind::Atomic
        )
    }
}
