//! The resolver pass: item registration, per-function scope walk, occurrence
//! recording. Scope rules mirror the compiler's frontend so the differential
//! corpus (compiler-accepted programs) resolves without diagnostics.

mod checks;
mod expr;
mod infer;
mod items;
mod scope;
mod stmt;

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use ae_span::Diagnostic;
use ae_syntax::expression::Expression;
use ae_syntax::statement::Statement;
use ae_syntax::Token;

use crate::resolver::module::Module;
use crate::resolver::typecheck::{OperatorError, Scalar};
use crate::resolver::types::{SpellingEntry, TypeSpelling};
use crate::resolver::{DefEntry, DefId, Occurrence};

use scope::ScopeFrame;

mod output;
pub use output::*;

mod api;
pub use api::{resolve, resolve_with_imports};

/// Resolve against the same token stream used to assemble the entry module.
pub fn resolve_with_tokens(
    module: &Module,
    imports: &[(String, Module)],
    tokens: &[Token],
) -> Resolution {
    let lexed: Vec<_> = imports.iter().filter_map(|(_, m)| {
        Some((m, ae_syntax::lex_diagnostic(&m.source).ok()?))
    }).collect();
    resolve_tokenized(module, lexed.iter().map(|(m, t)| (*m, t.as_slice())), tokens)
}

pub(super) fn resolve_tokenized<'a>(
    module: &Module,
    imports: impl Iterator<Item = (&'a Module, &'a [Token])>,
    tokens: &[Token],
) -> Resolution {
    let mut pass = Pass::new(module, tokens);
    pass.items();
    pass.seed_imports(imports);
    pass.spellings();
    pass.bodies();
    Resolution {
        defs: pass.defs,
        functions: pass.functions,
        spellings: pass.spellings,
        diagnostics: pass.diagnostics,
    }
}

pub(super) struct Pass<'m> {
    pub(super) module: &'m Module,
    pub(super) tokens: &'m [Token],
    pub(super) defs: Vec<DefEntry>,
    /// Item name -> def id. First registration wins; a duplicate is a
    /// diagnostic, not a replacement. Impl methods stay out of this table:
    /// a bare call never reaches them (the compiler routes `Type::method`
    /// and trait dispatch through types, which is R3c's business).
    pub(super) items: HashMap<String, DefId>,
    /// Enum def id -> variant name -> variant def id.
    pub(super) variants: HashMap<DefId, HashMap<String, DefId>>,
    /// A type item's def id -> its inherent impl's (method name, method def)
    /// pairs. Trait impls stay out: their methods dispatch through the trait
    /// (R3c).
    pub(super) methods: HashMap<DefId, Vec<(String, DefId)>>,
    pub(super) function_defs: Vec<DefId>,
    pub(super) functions: Vec<FnOccurrences>,
    pub(super) spellings: Vec<SpellingEntry>,
    pub(super) diagnostics: Vec<Diagnostic>,
}

impl<'m> Pass<'m> {
    fn new(module: &'m Module, tokens: &'m [Token]) -> Self {
        Pass {
            module,
            tokens,
            defs: Vec::new(),
            items: HashMap::new(),
            variants: HashMap::new(),
            methods: HashMap::new(),
            function_defs: Vec::new(),
            functions: Vec::new(),
            spellings: Vec::new(),
            diagnostics: Vec::new(),
        }
    }
}

pub(super) struct Walker<'w> {
    pub(super) module: &'w Module,
    pub(super) tokens: &'w [Token],
    pub(super) items: &'w HashMap<String, DefId>,
    pub(super) variants: &'w HashMap<DefId, HashMap<String, DefId>>,
    pub(super) methods: &'w HashMap<DefId, Vec<(String, DefId)>>,
    /// The item defs built in phase 1: field reads and call shapes need
    /// def-entry names without a second table.
    pub(super) defs: &'w [DefEntry],
    /// The enclosing function's type parameters plus its impl's, and the
    /// impl target when there is one: the context closure-parameter
    /// spellings classify in.
    pub(super) type_params: Vec<String>,
    pub(super) self_name: Option<String>,
    /// The function's declared return shape, when it declares one and the
    /// spelling classifies. Return statements check against it.
    pub(super) declared_return: Option<TypeSpelling>,
    /// The offset of the body's closing brace: the compiler points the
    /// missing-return diagnostic there.
    pub(super) body_end: Option<usize>,
    /// Nesting depth of `unsafe` blocks: the compiler gates pointer
    /// statement calls, `unsafe fn` calls and `extern "C"` calls on it.
    pub(super) unsafe_depth: usize,
    /// Type spellings met during the walk (closure parameters; the
    /// declarative ones are collected by the spellings phase).
    pub(super) spellings: Vec<SpellingEntry>,
    /// First local def id of this function.
    pub(super) base: u32,
    pub(super) function_def: DefId,
    pub(super) locals: Vec<DefEntry>,
    /// Live bindings use the compiler's flat name map. Closure parameters
    /// can replace a name temporarily; other live duplicates are E0104.
    pub(super) live: HashMap<String, DefId>,
    pub(super) blocks: Vec<ScopeFrame>,
    pub(super) binding_visibility: Vec<(DefId, Range<usize>)>,
    pub(super) occurrences: Vec<Occurrence>,
    pub(super) closure_bodies: Vec<ClosureBody>,
    pub(super) specialization_arguments: HashMap<usize, Arc<[Range<usize>]>>,
    pub(super) pointer_cast_targets: HashMap<usize, bool>,
    pub(super) closure_headers: HashMap<usize, Arc<Expression>>,
    pub(super) expression_types: HashMap<Range<usize>, ExpressionType>,
    pub(super) scalar_bindings: HashMap<DefId, Scalar>,
    pub(super) diagnostics: Vec<Diagnostic>,
}
