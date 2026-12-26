//! Type syntax, definitions, constructors, and generic instantiation.

use super::*;

mod defs;
mod generics;
mod named;
mod params;

pub(super) use generics::{seed_preset_result_instantiations, specialization_key};
pub(super) use named::{map_enum_value_ok, map_pair_supported, map_struct_value_ok, map_vector_elem_ok, scalar_type};
