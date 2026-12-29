//! Type syntax, definitions, constructors, and generic instantiation.

use super::*;

mod defs;
mod generics;
mod layouts;
mod named;
mod params;

pub(super) use generics::{seed_preset_result_instantiations, specialization_key};
pub(super) use named::scalar_type;
