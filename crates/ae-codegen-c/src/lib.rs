//! Standalone pure MIR to C11 backend for the AE compiler (P3.2).
//!
//! Emits portable C11 directly from validated [`ae_mir::Body`] graphs without
//! depending on `ae-syntax`, `ae-hir`, or `ae-compiler`.

mod emit;
mod runtime;
mod types;

use std::fmt;

use ae_mir::MirValidationError;
use ae_ty::DefId;

pub use crate::emit::{EmitConfig, emit_body_c, emit_module_c};

/// Structured error returned when MIR cannot be lowered to C11.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodegenError {
    InvalidMir {
        body_name: String,
        errors: Vec<MirValidationError>,
    },
    UnsupportedType {
        body_name: String,
        detail: String,
    },
    UnsupportedFeature {
        body_name: String,
        detail: String,
    },
    UnresolvedCall {
        body_name: String,
        def_id: DefId,
    },
    InvalidEntry {
        detail: String,
    },
    TypeCycle {
        detail: String,
    },
}

impl fmt::Display for CodegenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMir { body_name, errors } => {
                write!(
                    f,
                    "invalid MIR body `{body_name}` ({} validation error(s))",
                    errors.len()
                )
            }
            Self::UnsupportedType { body_name, detail } => {
                write!(f, "body `{body_name}`: unsupported type: {detail}")
            }
            Self::UnsupportedFeature { body_name, detail } => {
                write!(f, "body `{body_name}`: unsupported feature: {detail}")
            }
            Self::UnresolvedCall { body_name, def_id } => {
                write!(
                    f,
                    "body `{body_name}`: unresolved call to DefId({})",
                    def_id.0
                )
            }
            Self::InvalidEntry { detail } => write!(f, "invalid entry point: {detail}"),
            Self::TypeCycle { detail } => write!(f, "type cycle: {detail}"),
        }
    }
}

impl std::error::Error for CodegenError {}
