//! C11 emission: the public entry points and the emission submodules.
//!
//! Expression, place, operand and rvalue emission lives in [`expr`]; statement
//! and terminator emission in [`stmt`]; function, body and module assembly in
//! [`body`].

mod body;
mod expr;
mod intrinsic;
mod stmt;

use ae_layout::TargetSpec;
use ae_mir::{Body, validate};

pub(crate) use self::body::{
    build_fn_name_map, emit_extern_decls, emit_fn_body, emit_fn_decl, emit_main_wrapper,
};

use crate::CodegenError;
use crate::runtime::emit_preamble;
use crate::types::ModuleTypes;

/// Configuration for C11 code generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmitConfig {
    pub target: TargetSpec,
    pub emit_main_wrapper: bool,
}

impl Default for EmitConfig {
    fn default() -> Self {
        Self {
            target: TargetSpec::host(),
            emit_main_wrapper: false,
        }
    }
}

/// Emits a standalone C11 translation unit for a single MIR [`Body`].
pub fn emit_body_c(body: &Body, config: &EmitConfig) -> Result<String, CodegenError> {
    emit_module_c(std::slice::from_ref(body), config)
}

/// Emits a standalone C11 translation unit for a module of MIR [`Body`] functions.
pub fn emit_module_c(bodies: &[Body], config: &EmitConfig) -> Result<String, CodegenError> {
    for body in bodies {
        if let Err(errors) = validate(body) {
            return Err(CodegenError::InvalidMir {
                body_name: body.name.clone(),
                errors,
            });
        }
    }

    let types = ModuleTypes::collect(bodies);
    let (fn_names, def_map) = build_fn_name_map(bodies);

    let mut program = String::with_capacity(bodies.len() * 512 + 256);
    if types.has_dyn_traits {
        types.emit_dyn_prelude(&mut program);
    }
    // Ownership helpers name the user drop functions, so the function name
    // map is built first; forward declarations for the bodies still follow
    // the typedefs.
    types.emit_typedefs(&mut program, &def_map)?;
    emit_extern_decls(&mut program, bodies, &types, &def_map);

    for (body, c_name) in bodies.iter().zip(fn_names.iter()) {
        emit_fn_decl(&mut program, body, c_name, &types);
        program.push_str(";\n");
    }
    if !bodies.is_empty() {
        program.push('\n');
    }
    // Spawn entry trampolines call the lifted functions, so they follow the
    // forward declarations and precede the definitions.
    types.emit_task_entries(&mut program, &def_map)?;
    types.emit_dyn_support(&mut program, &def_map)?;

    for (body, c_name) in bodies.iter().zip(fn_names.iter()) {
        emit_fn_body(&mut program, body, c_name, &types, &def_map)?;
    }

    if config.emit_main_wrapper {
        emit_main_wrapper(&mut program, bodies, &fn_names, config)?;
    }

    let mut out = String::with_capacity(program.len() + 32 * 1024);
    emit_preamble(&mut out, &program);
    out.push_str(&program);

    Ok(out)
}
