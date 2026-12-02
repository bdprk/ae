//! Function and trait declaration collection and instantiation.
mod collect;
mod impls;
mod items;
mod traits;

use super::*;

/// How a borrowed argument is passed and whether it needs a call-scoped
/// struct borrow. Classification uses concrete compiler type identities.
#[derive(Clone, Copy)]
pub(super) enum CallBorrow {
    Forward,
    Address,
    Struct { address: bool },
}

impl CallBorrow {
    pub(super) fn classify(expected: Type, actual: Type) -> Option<Self> {
        match (expected, actual) {
            (Type::VectorRef(wanted), Type::Vector(found)) if wanted == found => Some(Self::Address),
            (Type::MapRef(wanted), Type::MapOf(found)) if wanted == found => Some(Self::Address),
            (Type::VectorRef(_) | Type::ArrayOf(..) | Type::StructRef(_), actual)
                if expected == actual => Some(Self::Forward),
            (Type::StructRef(wanted) | Type::StructMut(wanted), Type::Struct(found) | Type::StructMut(found))
                if wanted == found => Some(Self::Struct { address: matches!(actual, Type::Struct(_)) }),
            _ => None,
        }
    }

    pub(super) fn address(self) -> bool {
        match self {
            Self::Forward => false,
            Self::Address => true,
            Self::Struct { address } => address,
        }
    }
}

impl Parser<'_> {
    // `pub` marks an item as importable from other files. It is consumed by the
    // declaration passes, never by expression parsing.
    // The C-ABI shape of a type crossing an `extern "C"` boundary (M2.12
    // U8): scalars pass directly; a `#[repr(C)]` struct passes by value
    // when every field is itself C-shaped (recursively); raw pointers and
    // borrowed arrays are the spec's pointer forms. An owned type is
    // rejected at the declaration: the C side cannot honor its release
    // logic. The struct's own `#[repr(C)]` attribute is what makes its
    // layout a promise; without it the layout is the compiler's choice.
    #[allow(clippy::only_used_in_recursion)]
    pub(in crate::frontend) fn c_abi_shape(&self, ty: &Type, offset: usize) -> bool {
        match ty {
            Type::Int(_) | Type::Bool | Type::Float(_) | Type::Char => true,
            Type::Ptr(_) | Type::PtrMut(_) => true,
            Type::Struct(sid) => {
                let def = &self.tables.structs[*sid];
                if !def.repr_c {
                    return false;
                }
                def.fields.iter().all(|(_, fty)| self.c_abi_shape(fty, offset))
            }
            // M7.1.04: a function pointer crosses the C ABI when its own
            // signature is C-ABI shaped. Only non-capturing closures convert
            // to `fn(..)`, so the callee never sees an environment it could
            // outlive — the lifetime rule is enforced by the type, not here.
            Type::Fn(sig) => {
                let (params, returns) = self.tables.ctx.fn_sig(*sig);
                params.iter().chain(std::iter::once(&returns)).all(|ty| self.c_abi_shape(ty, offset))
            }
            _ => false,
        }
    }

    pub(in crate::frontend) fn take_pub(&mut self) -> bool {
        let is_pub = matches!(self.current(), Kind::Ident(name) if name == "pub");
        if is_pub { self.cursor.pos += 1; }
        is_pub
    }
    // Cross-file access check: an item defined in another file must be exported.
    // Prelude names are public by construction, and a file always sees its own.
    pub(in crate::frontend) fn check_export_types(&self, name: &str, params: &[Type], ret: Type) -> Result<(), ae_span::Diagnostic> {
        for ty in params.iter().copied().chain(std::iter::once(ret)) {
            let (kind, type_name, public) = match ty {
                Type::Struct(id) | Type::StructRef(id) | Type::StructMut(id) => {
                    ("struct", self.tables.structs[id].name.clone(), self.tables.structs[id].public)
                }
                Type::Fn(sig) => {
                    let (params, returns) = self.tables.ctx.fn_sig(sig);
                    self.check_export_types(name, &params, returns)?;
                    continue;
                }
                Type::Enum(_, id) => ("enum", self.tables.enums[id].name.to_owned(), self.tables.enums[id].public),
                _ => continue,
            };
            if !public { return Err(self.fail(&format!("public function '{name}' exposes private {kind} '{type_name}'"))); }
        }
        Ok(())
    }
    pub(in crate::frontend) fn require_public(&self, kind: &str, name: &str, file: &str, public: bool) -> Result<(), ae_span::Diagnostic> {
        if public || file == PRELUDE || file == self.cursor.file { return Ok(()); }
        Err(self.fail(&format!("{kind} '{name}' is private to {file} (mark it 'pub' to export it)")))
    }
    // Second pass skips struct bodies (already collected, must not re-register).
    pub(in crate::frontend) fn skip_struct_def(&mut self) {
        self.cursor.pos += 2; // 'struct' Name
        self.skip_type_params();
        self.skip_collected_body();
    }
    // Enum bodies are collected in the first pass, skipped in the second.
    // Step over `[T, U]` when a declaration is skipped in the second pass.
    pub(in crate::frontend) fn skip_type_params(&mut self) {
        self.cursor.pos = ae_syntax::declaration::skip_type_parameter_list(&self.cursor.tokens, self.cursor.pos);
    }
    // Skip `(params) -> Ret { body }` without interpreting it. Used for a
    // generic declaration, whose body is parsed at each instantiation instead.
    pub(in crate::frontend) fn skip_function_body(&mut self) -> Result<usize, ae_span::Diagnostic> {
        while *self.current() != Kind::LBrace {
            if *self.current() == Kind::Eof { return Err(self.fail("expected '{' before end of file")); }
            self.cursor.pos += 1;
        }
        self.skip_balanced_braces()?;
        Ok(self.cursor.pos)
    }
    pub(in crate::frontend) fn skip_enum_def(&mut self) {
        self.cursor.pos += 2; // 'enum' Name
        self.skip_type_params();
        self.skip_collected_body();
    }

    fn skip_collected_body(&mut self) {
        let boundary = ae_syntax::declaration::brace_body_end(&self.cursor.tokens, self.cursor.pos + 1);
        self.cursor.pos = boundary.unwrap_or_else(|end| end);
    }

    pub(super) fn advance_to_body_end(&mut self, end: usize) {
        self.cursor.pos += self.cursor.tokens[self.cursor.pos..].partition_point(|token| token.offset < end);
    }

    pub(in crate::frontend) fn skip_balanced_braces(&mut self) -> Result<(), ae_span::Diagnostic> {
        self.take(Kind::LBrace)?;
        match ae_syntax::declaration::brace_body_end(&self.cursor.tokens, self.cursor.pos) {
            Ok(end) => {
                self.cursor.pos = end;
                Ok(())
            }
            Err(end) => {
                self.cursor.pos = end;
                Err(self.fail("expected '}' before end of file"))
            }
        }
    }
}
