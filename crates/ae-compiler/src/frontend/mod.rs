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
mod cfg;
mod movewalk;
mod borrowscope;
mod drops;
mod mir;
pub mod mir_pure;
pub use mir_pure::{format_pure_mir_path, lower_path_to_pure_mir};
pub mod interp;
mod expression;
mod types;
mod declarations;
pub use loader::{PackageImports, check_path, check_path_with_imports, check_path_diagnostic, check_path_diagnostic_with_imports, describe_path, FrontendDiagnostic, FrontendError, SourceUnit};
mod loader;
use loader::{load_program, load_program_with_imports, parse_source};
mod capability_audit;
use capability_audit::audit_generic_fn;
mod generic_trait_check;
use generic_trait_check::check_generic_fn_trait_methods;
mod codegen;
mod codegen_mir;
mod c_output;
pub(crate) use ae_syntax::{Kind, Token, lex};
#[allow(unused_imports)]
use codegen::*;
use c_output::*;



pub(super) const PRELUDE_I64_VEC_ELEM_ID: usize = 0;
pub(super) const PRELUDE_STR_VEC_ELEM_ID: usize = 1;
pub(super) const PRELUDE_F64_VEC_ELEM_ID: usize = 2;
pub(super) const PRELUDE_I64_MAP_ID: usize = 0;
pub(super) const PRELUDE_F64_MAP_ID: usize = 1;
pub(super) const PRELUDE_I64_ARRAY_ELEM_ID: usize = 0;

mod context;
mod prelude;

pub use context::CompileContext;
pub(crate) use context::TypeDisplay;
use prelude::{
    MATH_FNS, MAX_ENUM_TYPES, MAX_STRUCT_TYPES, PRELUDE, PRELUDE_STRUCT_COUNT, RESERVED,
    prelude_enums, prelude_generics, prelude_payload_structs, prelude_result_families,
};

mod typed_tree;
pub(in crate::frontend) use typed_tree::*;

struct Parser<'a> { file: String, source: &'a str, tokens: Rc<Vec<Token>>, shared_source: Rc<str>, pos: usize, names: HashMap<String, (usize, bool, Type)>, binding_ranges: HashMap<usize, std::ops::Range<usize>>, capture_origins: HashMap<usize, usize>, resolved_expressions: Rc<OnceCell<ResolvedExpressions>>, next_var: usize, expression_depth: usize, expression_nodes: usize, block_depth: usize, loop_depth: usize, loop_scopes: Vec<usize>, loop_labels: Vec<Option<usize>>, next_label: usize, unsafe_depth: usize, functions: &'a mut SharedFunctions, structs: &'a mut Vec<StructDef>, struct_names: &'a mut HashMap<String, usize>, enums: &'a mut Vec<EnumDef>, enum_names: &'a mut HashMap<String, usize>, generics: &'a mut Generics, ctx: &'a mut CompileContext, id_order: Vec<usize>, in_main: bool, return_type: Type, moved: std::collections::HashSet<usize>, partial_moves: PartialMoves, field_move_probe: bool, borrows: Vec<(usize, usize, BorrowKind)>, deferred_write_conflicts: Vec<(usize, usize, String, &'static str, Option<String>)>, deferred_borrow_spawns: Vec<(usize, Vec<usize>, usize)>, call_borrows: Vec<(usize, usize)>, mut_borrows: Vec<(usize, usize)>, scopes: Vec<Vec<(usize, Type)>>, owned_params: Vec<(usize, Type)>, subst: HashMap<String, Type>, trait_bounds: HashMap<String, Vec<usize>>, receiver: Option<Type>, impl_self: Option<Type>, inherent_impl: bool, shadow_ok: bool, impl_fn_id: Option<usize>, fn_once_type_params: std::collections::HashSet<String>, fn_once_slots: std::collections::HashSet<usize>, pending: Vec<Function> }
impl Parser<'_> {
    pub(super) fn is_owned(&self, ty: Type) -> bool {
        is_owned_type(ty, self.structs, self.enums)
    }
}
#[derive(Debug, Default)]
struct Program { files: Vec<Vec<Function>>, structs: Vec<StructDef>, enums: Vec<EnumDef>, ctx: CompileContext }

#[allow(clippy::too_many_arguments)]
fn make_parser<'a>(file: &str, source: &'a str, tokens: Rc<Vec<Token>>, functions: &'a mut SharedFunctions, structs: &'a mut Vec<StructDef>, struct_names: &'a mut HashMap<String, usize>, enums: &'a mut Vec<EnumDef>, enum_names: &'a mut HashMap<String, usize>, generics: &'a mut Generics, ctx: &'a mut CompileContext) -> Parser<'a> {
    Parser { file: file.to_owned(), source, tokens, shared_source: Rc::from(source), pos: 0, names: HashMap::new(), binding_ranges: HashMap::new(), capture_origins: HashMap::new(), resolved_expressions: Rc::default(), next_var: 0, expression_depth: 0, expression_nodes: 0, block_depth: 0, loop_depth: 0, loop_scopes: Vec::new(), loop_labels: Vec::new(), next_label: 0, unsafe_depth: 0, functions, structs, struct_names, enums, enum_names, generics, ctx, id_order: Vec::new(), in_main: false, return_type: Type::Int(IntTy::I64), moved: std::collections::HashSet::new(), partial_moves: PartialMoves::default(), field_move_probe: false, borrows: Vec::new(), deferred_write_conflicts: Vec::new(), deferred_borrow_spawns: Vec::new(), call_borrows: Vec::new(), mut_borrows: Vec::new(), scopes: Vec::new(), owned_params: Vec::new(), subst: HashMap::new(), trait_bounds: HashMap::new(), receiver: None, impl_self: None, inherent_impl: false, shadow_ok: false, impl_fn_id: None, fn_once_type_params: std::collections::HashSet::new(), fn_once_slots: std::collections::HashSet::new(), pending: Vec::new() }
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
