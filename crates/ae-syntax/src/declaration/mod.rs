//! Top-level declaration grammar, attributes, type-spelling capture, and
//! declaration-level error recovery.

mod attributes;
mod parser;
mod recovery;
mod types;

#[cfg(test)]
mod tests;

use std::ops::Range;

pub use attributes::{
    parse_declaration_attribute, parse_declaration_attributes, parse_extern_function_prefix,
};
pub use parser::{parse_declaration_tokens, parse_declarations, parse_impl_method_tokens};
pub use recovery::{recover_declaration_tokens, recover_declarations, RecoveredDeclarations};
pub(crate) use types::expression_type_arguments;
pub use types::{
    brace_body_end, next_top_level_trait, pointer_mutability, skip_type_parameter_list,
    type_bound_tokens, type_spelling, validate_type_parameter,
};

pub const MAX_FUNCTION_PARAMETERS: usize = 64;
pub const MAX_TYPE_PARAMETERS: usize = 8;

/// One `name: Type` in a parameter list or struct body. The type stays a
/// byte range: the shared grammar records the spelling, the compiler
/// resolves it. A receiver spelled bare (`self`, `&self`, `&mut self`) has
/// no spelling after the name, so its `ty` is an empty range.
#[derive(Clone, Debug, PartialEq)]
pub struct TypedName {
    /// A leading ampersand on a receiver is outside its type range.
    pub borrowed_receiver: bool,
    pub name: String,
    pub name_range: Range<usize>,
    pub mutable: bool,
    pub ty: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeParameter {
    pub name: String,
    pub bounds: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnumVariant {
    pub name: String,
    pub payload: Vec<Range<usize>>,
    pub range: Range<usize>,
}

/// One `fn name(param: Type, ...) -> Type;` signature inside a trait body.
/// The types stay byte ranges: the compiler owns their semantics.
#[derive(Clone, Debug, PartialEq)]
pub struct TraitMethod {
    pub name: String,
    pub name_range: Range<usize>,
    pub parameters: Vec<TypedName>,
    pub returns: Range<usize>,
    pub range: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DeclarationKind {
    Function {
        parameters: Vec<TypedName>,
        returns: Option<Range<usize>>,
        unsafe_fn: bool,
        abi: Option<String>,
    },
    Struct {
        fields: Vec<TypedName>,
    },
    Enum {
        variants: Vec<EnumVariant>,
    },
    Trait {
        methods: Vec<TraitMethod>,
    },
    Impl {
        target: Option<Range<usize>>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum DeclarationAttribute {
    ReprC,
    NoMangle,
    DeriveCopy,
    /// `#[deprecated]` (S1.D.1): the declaration's name is frozen but its use
    /// should warn. The note-free form keeps the surface small; editions and
    /// the migration tool carry the replacement guidance.
    Deprecated,
    /// `#[stable]` (S1.D.2): explicitly inside the 1.0 compatibility promise.
    /// Today it is declarative; the stability policy reads the same name.
    Stable,
    /// `#[unstable]` (S1.D.2): usable, but outside the compatibility promise.
    /// Calls warn once per name per compilation.
    Unstable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Declaration {
    pub attribute: Option<DeclarationAttribute>,
    pub attributes: Vec<DeclarationAttribute>,
    pub name: String,
    pub type_parameters: Vec<TypeParameter>,
    pub kind: DeclarationKind,
    /// Whether the declaration was spelled `pub`. The grammar only records
    /// the flag; visibility is the compiler's decision.
    pub public: bool,
    pub range: Range<usize>,
    pub body: Option<Range<usize>>,
}
