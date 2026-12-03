#![forbid(unsafe_code)]
//! Standalone Pure-MIR to WebAssembly 1.0 binary and WAT backend.
//!
//! Lowers validated [`ae_mir::Body`] graphs using [`ae_layout::TargetSpec::Wasm32Unknown`]
//! into WebAssembly 1.0 binary modules and deterministic WAT text without external
//! dependencies.

mod aggregate;
mod arith;
pub mod data;
pub mod encode;
pub mod lower;
mod mem;
pub mod validate;
mod wasi;
pub mod wat;

use std::fmt;

use ae_layout::TargetSpec;
use ae_mir::{Body, MirValidationError};
use ae_ty::DefId;

pub use crate::data::{
    DEFAULT_DATA_BASE, StaticDataPool, WASM_PAGE_SIZE, WasmDataSegment, attach_static_data,
    memory_pages_for_sp, stack_pointer_above_data,
};
pub use crate::encode::{
    WasmModule, decode_sleb128, decode_uleb128, encode_module, encode_sleb128, encode_uleb128,
};
pub use crate::lower::{lower_module, lower_module_with_options};
pub use crate::validate::{WasmSummary, validate_wasm_binary};
pub use crate::wat::format_wat;

/// Target specification used by the WebAssembly 1.0 backend.
pub const WASM_TARGET: TargetSpec = TargetSpec::Wasm32Unknown;

/// Structured error returned when MIR cannot be lowered to WebAssembly 1.0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WasmEmitError {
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
    EmptyModule,
}

impl fmt::Display for WasmEmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMir { body_name, errors } => {
                write!(f, "invalid MIR body `{body_name}` ({} validation error(s))", errors.len())
            }
            Self::UnsupportedType { body_name, detail } => {
                write!(f, "body `{body_name}`: unsupported type: {detail}")
            }
            Self::UnsupportedFeature { body_name, detail } => {
                write!(f, "body `{body_name}`: unsupported feature: {detail}")
            }
            Self::UnresolvedCall { body_name, def_id } => {
                write!(f, "body `{body_name}`: unresolved call to DefId({})", def_id.0)
            }
            Self::EmptyModule => write!(f, "cannot emit a WebAssembly module with zero bodies"),
        }
    }
}

impl std::error::Error for WasmEmitError {}

/// Structured error returned by checked WebAssembly 1.0 emission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WasmCodegenError {
    /// MIR lowering or encoding failed.
    Emit(WasmEmitError),
    /// Encoded WebAssembly binary failed structural validation.
    Validation(String),
}

impl fmt::Display for WasmCodegenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Emit(err) => write!(f, "{err}"),
            Self::Validation(msg) => write!(f, "wasm binary validation failed: {msg}"),
        }
    }
}

impl std::error::Error for WasmCodegenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Emit(err) => Some(err),
            Self::Validation(_) => None,
        }
    }
}

impl From<WasmEmitError> for WasmCodegenError {
    fn from(err: WasmEmitError) -> Self {
        Self::Emit(err)
    }
}

/// Options controlling WebAssembly ABI exports and WASI entry-point generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WasmEmitOptions {
    /// Export linear memory as `"memory"` (kind `0x02`, index `0`) when present.
    pub export_memory: bool,
    /// Emit and export a WASI-compatible `_start () -> ()` wrapper when a 0-arg `main` exists.
    pub wasi_start: bool,
}

impl Default for WasmEmitOptions {
    fn default() -> Self {
        Self {
            export_memory: true,
            wasi_start: false,
        }
    }
}

/// Lowers and encodes a single [`Body`] into WebAssembly 1.0 binary bytes.
pub fn emit_body_wasm(body: &Body) -> Result<Vec<u8>, WasmEmitError> {
    emit_body_wasm_with_options(body, WasmEmitOptions::default())
}

/// Lowers and encodes a single [`Body`] into WebAssembly 1.0 binary bytes with options.
pub fn emit_body_wasm_with_options(
    body: &Body,
    options: WasmEmitOptions,
) -> Result<Vec<u8>, WasmEmitError> {
    emit_module_wasm_with_options(std::slice::from_ref(body), options)
}

/// Lowers and encodes a slice of [`Body`] functions into WebAssembly 1.0 binary bytes.
pub fn emit_module_wasm(bodies: &[Body]) -> Result<Vec<u8>, WasmEmitError> {
    emit_module_wasm_with_options(bodies, WasmEmitOptions::default())
}

/// Lowers and encodes a slice of [`Body`] functions into WebAssembly 1.0 binary bytes with options.
pub fn emit_module_wasm_with_options(
    bodies: &[Body],
    options: WasmEmitOptions,
) -> Result<Vec<u8>, WasmEmitError> {
    let module = lower_module_with_options(bodies, options)?;
    Ok(encode_module(&module))
}

/// Lowers and formats a single [`Body`] into deterministic WAT text.
pub fn emit_body_wat(body: &Body) -> Result<String, WasmEmitError> {
    emit_body_wat_with_options(body, WasmEmitOptions::default())
}

/// Lowers and formats a single [`Body`] into deterministic WAT text with options.
pub fn emit_body_wat_with_options(
    body: &Body,
    options: WasmEmitOptions,
) -> Result<String, WasmEmitError> {
    emit_module_wat_with_options(std::slice::from_ref(body), options)
}

/// Lowers and formats a slice of [`Body`] functions into deterministic WAT text.
pub fn emit_module_wat(bodies: &[Body]) -> Result<String, WasmEmitError> {
    emit_module_wat_with_options(bodies, WasmEmitOptions::default())
}

/// Lowers and formats a slice of [`Body`] functions into deterministic WAT text with options.
pub fn emit_module_wat_with_options(
    bodies: &[Body],
    options: WasmEmitOptions,
) -> Result<String, WasmEmitError> {
    let module = lower_module_with_options(bodies, options)?;
    Ok(format_wat(&module))
}

/// Alias for [`emit_module_wasm_with_options`].
pub fn emit_wasm_with_options(
    bodies: &[Body],
    options: WasmEmitOptions,
) -> Result<Vec<u8>, WasmEmitError> {
    emit_module_wasm_with_options(bodies, options)
}

/// Alias for [`emit_module_wat_with_options`].
pub fn emit_wat_with_options(
    bodies: &[Body],
    options: WasmEmitOptions,
) -> Result<String, WasmEmitError> {
    emit_module_wat_with_options(bodies, options)
}

/// Lowers, encodes, and structurally validates a slice of [`Body`] functions into
/// WebAssembly 1.0 binary bytes and a [`WasmSummary`].
pub fn emit_wasm_checked(bodies: &[Body]) -> Result<(Vec<u8>, WasmSummary), WasmCodegenError> {
    emit_wasm_checked_with_options(bodies, WasmEmitOptions::default())
}

/// Lowers, encodes, and structurally validates a slice of [`Body`] functions with
/// options into WebAssembly 1.0 binary bytes and a [`WasmSummary`].
pub fn emit_wasm_checked_with_options(
    bodies: &[Body],
    options: WasmEmitOptions,
) -> Result<(Vec<u8>, WasmSummary), WasmCodegenError> {
    let bytes = emit_module_wasm_with_options(bodies, options)?;
    let summary = validate_wasm_binary(&bytes).map_err(WasmCodegenError::Validation)?;
    Ok((bytes, summary))
}
