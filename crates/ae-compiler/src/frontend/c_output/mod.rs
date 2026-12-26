//! C type mapping, runtime pruning and whole-program C assembly.

use super::*;

mod c_types;
mod dyn_objects;
mod layouts;
mod program;
mod prune;

pub(super) use c_types::{c_type_field, gmap_copy_expr, gmap_drop_expr, gvec_drop_expr, map_family, map_moved_probe, vector_family};
pub(super) use dyn_objects::emit_dyn_support;
pub(super) use program::{GeneratedC, emit_program};
#[cfg(test)]
pub(super) use prune::{
    WIN32_DECLARED_MARKER, WIN32_HEADER_INCLUDE, WIN32_HEADER_MARKER, WIN32_HEADER_OMITTED,
    prune_runtime, runtime_units,
};
