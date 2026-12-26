use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use super::{
    BorrowKind, CompileContext, EnumDef, Function, Generics, IntTy, PartialMoves,
    ResolvedExpressions, SharedFunctions, StructDef, Token, Type,
};

/// Lexical stream, source text, and current token position.
pub(super) struct TokenCursor<'a> {
    pub(super) file: String,
    pub(super) source: &'a str,
    pub(super) tokens: Rc<Vec<Token>>,
    pub(super) shared_source: Rc<str>,
    pub(super) pos: usize,
}

/// Lexical bindings, variable IDs, and resolved expression cache.
#[derive(Default)]
pub(super) struct BindingScope {
    pub(super) names: HashMap<String, (usize, bool, Type)>,
    pub(super) slot_names: HashMap<usize, String>,
    pub(super) binding_ranges: HashMap<usize, Range<usize>>,
    pub(super) capture_origins: HashMap<usize, usize>,
    pub(super) resolved_expressions: Rc<OnceCell<ResolvedExpressions>>,
    pub(super) next_var: usize,
    pub(super) scopes: Vec<Vec<(usize, Type)>>,
    pub(super) owned_params: Vec<(usize, Type)>,
    pub(super) shadow_ok: bool,
}

/// Recursion, loop, and `unsafe` nesting state.
#[derive(Default)]
pub(super) struct ControlFlowGuards {
    pub(super) expression_depth: usize,
    pub(super) expression_nodes: usize,
    pub(super) block_depth: usize,
    pub(super) loop_depth: usize,
    pub(super) loop_scopes: Vec<usize>,
    pub(super) loop_labels: Vec<Option<usize>>,
    pub(super) next_label: usize,
    pub(super) unsafe_depth: usize,
}

/// Program item tables and diagnostics context.
pub(super) struct LoweringTables<'a> {
    pub(super) functions: &'a mut SharedFunctions,
    pub(super) structs: &'a mut Vec<StructDef>,
    pub(super) struct_names: &'a mut HashMap<String, usize>,
    pub(super) enums: &'a mut Vec<EnumDef>,
    pub(super) enum_names: &'a mut HashMap<String, usize>,
    pub(super) generics: &'a mut Generics,
    pub(super) ctx: &'a mut CompileContext,
    pub(super) id_order: Vec<usize>,
    pub(super) pending: Vec<Function>,
}

/// Active function or impl signature context.
pub(super) struct FnSignatureContext {
    pub(super) in_main: bool,
    pub(super) fn_name: String,
    pub(super) return_type: Type,
    pub(super) subst: HashMap<String, Type>,
    pub(super) trait_bounds: HashMap<String, Vec<usize>>,
    pub(super) receiver: Option<Type>,
    pub(super) impl_self: Option<Type>,
    pub(super) inherent_impl: bool,
    pub(super) impl_fn_id: Option<usize>,
    pub(super) fn_once_type_params: HashSet<String>,
    pub(super) fn_once_slots: HashSet<usize>,
}

impl Default for FnSignatureContext {
    fn default() -> Self {
        Self {
            in_main: false,
            fn_name: String::new(),
            return_type: Type::Int(IntTy::I64),
            subst: HashMap::new(),
            trait_bounds: HashMap::new(),
            receiver: None,
            impl_self: None,
            inherent_impl: false,
            impl_fn_id: None,
            fn_once_type_params: HashSet::new(),
            fn_once_slots: HashSet::new(),
        }
    }
}

/// Legacy frontend move/borrow tracking state (isolated for retirement under Constitution §4).
#[derive(Default)]
pub(super) struct LegacyBorrowState {
    pub(super) moved: HashSet<usize>,
    pub(super) partial_moves: PartialMoves,
    pub(super) field_move_probe: bool,
    pub(super) borrows: Vec<(usize, usize, BorrowKind)>,
    pub(super) deferred_write_conflicts: Vec<(usize, usize, String, &'static str, Option<String>)>,
    pub(super) deferred_borrow_spawns: Vec<(usize, Vec<usize>, usize)>,
    pub(super) call_borrows: Vec<(usize, usize)>,
    pub(super) mut_borrows: Vec<(usize, usize)>,
}
