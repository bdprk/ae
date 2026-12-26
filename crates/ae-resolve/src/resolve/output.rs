use super::*;

/// Everything the pass produced: the def table, the occurrences per
/// function (same order as `Module::functions`) and the name-level
/// diagnostics. Diagnostics never stop the walk — the dump stays complete.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolution {
    pub defs: Vec<DefEntry>,
    pub functions: Vec<FnOccurrences>,
    /// Every classified type spelling, in source order (struct fields and
    /// variant payloads first, then functions in module order).
    pub spellings: Vec<SpellingEntry>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FnOccurrences {
    /// Index into `Module::functions`.
    pub function: usize,
    /// The function's own def id (locals name it as their owner).
    pub function_def: DefId,
    pub occurrences: Vec<Occurrence>,
    /// Scope ranges of local bindings, in declaration order. A later
    /// closure parameter can shadow an earlier binding within its range.
    pub binding_visibility: Vec<(DefId, Range<usize>)>,
    /// Successfully parsed closure bodies reached during name resolution.
    pub closure_bodies: Vec<ClosureBody>,
    /// Type argument ranges for expression specializations, keyed by base-name offset.
    pub specialization_arguments: HashMap<usize, Arc<[Range<usize>]>>,
    /// The pointer qualifier for each cast, keyed by the pointee type offset.
    pub pointer_cast_targets: HashMap<usize, bool>,
    /// Closure syntax keyed by the opening pipe token offset.
    pub closure_headers: HashMap<usize, Arc<Expression>>,
    /// Scalar type-check results, indexed by full expression byte range.
    pub expression_types: HashMap<Range<usize>, ExpressionType>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExpressionType {
    Checked(Scalar),
    Rejected(OperatorError),
    Deferred,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClosureBody {
    pub start: usize,
    /// The body's closing brace end, so a consumer can scope it precisely.
    pub end: usize,
    pub statements: Arc<[Statement]>,
    /// A duplicate could denote valid shadowing in the compiler's closure scope.
    pub has_binding_conflict: bool,
    /// The outer defs the body reads — the closure's captures. The compiler
    /// decides the capture MODE (borrow vs value); this is the name
    /// resolution fact a body route needs to re-admit reads of outer
    /// bindings from inside the closure.
    pub captures: Vec<DefId>,
}
