#![allow(clippy::result_large_err)]

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
pub(crate) use ae_ty::Type;
pub(crate) use ae_ty::{FloatTy, IntTy};
mod parser;
mod edition;
pub use edition::Edition;
mod route_marks;
mod route_body_expr;
mod route_body_stmt;
mod lower_scan;
mod lower_body;
mod lower_stmt;
mod lower_loop;
mod lower_expr;
mod lower_builtin;
pub use lower_builtin::{RUNTIME_OBJECT_INTRINSICS, RuntimeIntrinsic};
mod lower_builtin_io;
mod lower_builtin_stmt;
mod lower_call;
mod lower_check;
mod lower_shared;
mod lower_match;
#[cfg(test)]
mod parser_tests;
mod closures;
mod tree;
mod flow;
mod move_effects;
mod drops;
mod expr_type;
#[cfg(test)]
mod c_families;
pub mod mir_pure;
pub use mir_pure::{format_pure_mir_path, lower_path_to_pure_mir};
mod expression;
mod types;
mod declarations;
pub use loader::{PackageImports, check_path, check_path_with_imports, check_path_diagnostic, check_path_diagnostic_with_imports, describe_path, FrontendDiagnostic, FrontendError, SourceUnit};
pub use check_json::check_path_diagnostics_with_imports;
mod loader;
mod check_json;
use loader::parse_source;
mod capability_audit;
use capability_audit::audit_generic_fn;
mod generic_trait_check;
use generic_trait_check::check_generic_fn_trait_methods;
pub(crate) use ae_syntax::{Kind, Token, lex};



pub(super) const PRELUDE_I64_VEC_ELEM_ID: usize = 0;
pub(super) const PRELUDE_STR_VEC_ELEM_ID: usize = 1;
pub(super) const PRELUDE_F64_VEC_ELEM_ID: usize = 2;
pub(super) const PRELUDE_I64_MAP_ID: usize = 0;
pub(super) const PRELUDE_F64_MAP_ID: usize = 1;
pub(super) const PRELUDE_I64_ARRAY_ELEM_ID: usize = 0;

mod context;
mod prelude;
mod spelling;
use spelling::{ContainerFamily, container_spelling};

pub use context::CompileContext;
pub(crate) use context::TypeDisplay;
use prelude::{
    MATH_FNS, MAX_ENUM_TYPES, MAX_STRUCT_TYPES, PRELUDE, PRELUDE_STRUCT_COUNT, RESERVED,
    prelude_enums, prelude_generics, prelude_payload_structs, prelude_result_families,
};

mod typed_tree;
pub(in crate::frontend) use typed_tree::*;

mod parser_state;
use parser_state::{
    BindingScope, ControlFlowGuards, FnSignatureContext, LegacyBorrowState, LoweringTables,
    TokenCursor,
};

struct Parser<'a> {
    cursor: TokenCursor<'a>,
    bindings: BindingScope,
    guards: ControlFlowGuards,
    tables: LoweringTables<'a>,
    sig: FnSignatureContext,
    legacy_borrow: LegacyBorrowState,
}
impl Parser<'_> {
    pub(super) fn is_owned(&self, ty: Type) -> bool {
        is_owned_type(ty, self.tables.structs, self.tables.enums)
    }
    /// `ae-mir::borrowck` is the move/borrow authority. The parser still
    /// records moves so shared lowering can fall back, but it does not reject.
    pub(super) fn parser_owns_borrows(&self) -> bool {
        false
    }
    pub(super) fn remember_slot_name(&mut self, slot: usize, name: &str) {
        self.bindings.slot_names.insert(slot, name.to_owned());
    }
}
#[derive(Debug, Default)]
struct Program { files: Vec<Vec<Function>>, structs: Vec<StructDef>, enums: Vec<EnumDef>, ctx: CompileContext }

#[allow(clippy::too_many_arguments)]
fn make_parser<'a>(file: &str, source: &'a str, tokens: Rc<Vec<Token>>, functions: &'a mut SharedFunctions, structs: &'a mut Vec<StructDef>, struct_names: &'a mut HashMap<String, usize>, enums: &'a mut Vec<EnumDef>, enum_names: &'a mut HashMap<String, usize>, generics: &'a mut Generics, ctx: &'a mut CompileContext) -> Parser<'a> {
    Parser {
        cursor: TokenCursor {
            file: file.to_owned(),
            source,
            tokens,
            shared_source: Rc::from(source),
            pos: 0,
        },
        bindings: BindingScope::default(),
        guards: ControlFlowGuards::default(),
        tables: LoweringTables {
            functions,
            structs,
            struct_names,
            enums,
            enum_names,
            generics,
            ctx,
            id_order: Vec::new(),
            pending: Vec::new(),
        },
        sig: FnSignatureContext::default(),
        legacy_borrow: LegacyBorrowState::default(),
    }
}


mod driver;
pub use driver::{
    TrackedC, cfg_path, cfg_path_with_imports, check, codegen_mode, compile,
    compile_path, compile_path_parts, compile_path_parts_with_imports,
    compile_path_tracked, compile_path_tracked_with_imports, compile_path_with_imports,
    compile_with_context, explain, interpret_path, interpret_path_with_args,
    interpret_path_with_imports, mir_path, mir_path_with_imports, tree_path,
    tree_path_with_imports,
};
pub(crate) use driver::check_source_diagnostic;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod explain_tests;
