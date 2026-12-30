use super::*;

impl<'a> Parser<'a> {
    /// The inherent (non-generic) method a receiver type names, if the call
    /// is one the resolved route can lower: a borrowed receiver, a return
    /// the route admits, and value parameters only. The call gate and the
    /// lowering share this, so the route admits exactly what it can emit.
    /// Generic-instance methods need `instantiate_impl_method` (a `&mut self`
    /// operation) and stay on the typed route.
    pub(in super::super) fn resolve_inherent_method(
        &self,
        method_name: &str,
        base_ty: Type,
    ) -> Option<(Signature, Option<Type>, Type)> {
        let type_name = match base_ty {
            Type::Struct(sid) | Type::StructMut(sid) | Type::StructRef(sid) => {
                self.tables.structs.get(sid)?.name.clone()
            }
            Type::Enum(name, _) => name.to_owned(),
            _ => return None,
        };
        let definition = self
            .tables
            .generics
            .inherent
            .get(&format!("{type_name}#{method_name}"))?;
        // Any receiver kind is admitted: borrowed receivers keep their
        // bookkeeping and a by-value receiver moves (enum receivers are by
        // value only). A receiver-less associated function is not a method
        // call through a value.
        let receiver = definition.receiver;
        receiver?;
        let signature = definition.signature.clone();
        let ret = signature.ret;
        // A method's return may be any owned value the free-function surface
        // gives: scalars, strings, enums, owned structs, and the container
        // families (`words() -> vec[string]`, a map-returning builder).
        let ret_ok = scalar_type(ret)
            || matches!(ret, Type::String | Type::Enum(..))
            || matches!(ret, Type::Vector(_) | Type::MapOf(_))
            || owned_plain_struct(ret, self.tables.structs)
            || owned_field_struct(ret, self.tables.structs);
        // `params[0]` is the receiver; the value parameters follow it. Every
        // borrow spelling a free function accepts belongs here too: a method
        // may take `&string` (a view), a container borrow, or a slice.
        let params_ok = signature.params.iter().skip(1).copied().all(|ty| {
            scalar_type(ty)
                || matches!(
                    ty,
                    Type::Atomic
                        | Type::Struct(_)
                        | Type::String
                        | Type::StrView
                        | Type::Vector(_)
                        | Type::VectorRef(_)
                        | Type::MapRef(_)
                        | Type::StructRef(_)
                        | Type::StructMut(_)
                        | Type::Slice(_)
                        | Type::SliceMut(_)
                        | Type::ArrayOf(..)
                )
        });
        if !ret_ok || !params_ok {
            return None;
        }
        Some((signature, receiver, base_ty))
    }

    /// Whether the inherent table declares `method` on this receiver type at
    /// all, receiver-less entries included. The call gate uses it to admit a
    /// method the route's receiver rules refuse (an associated function called
    /// through a value); the lowering then reports the typed route's own
    /// diagnostic instead of a shape rejection.
    pub(in super::super) fn inherent_entry_exists(&self, method: &str, base_ty: Type) -> bool {
        let type_name = match base_ty {
            Type::Struct(sid) | Type::StructMut(sid) | Type::StructRef(sid) => {
                self.tables.structs.get(sid).map(|defn| defn.name.clone())
            }
            Type::Enum(name, _) => Some(name.to_owned()),
            _ => None,
        };
        type_name.is_some_and(|name| {
            self.tables
                .generics
                .inherent
                .contains_key(&format!("{name}#{method}"))
        })
    }

    /// Whether any declaration answers `name` as a callable — a function
    /// (file-local, imported, or an `extern`/`unsafe fn`), a generic function,
    /// a trait method of a constrained parameter, or a reserved builtin.
    /// Visibility and signature shape stay the call gate's business; this
    /// answers identity alone, so an unknown call can reach the lowering's
    /// `resolve_trait_call` (the typed route's E0207).
    pub(in super::super) fn call_has_signature(&self, name: &str) -> bool {
        if RESERVED.contains(&name) {
            return true;
        }
        // Intrinsics the typed expression parser dispatches by name and live
        // in neither table: a call to one is known.
        if typed_intrinsic(name) {
            return true;
        }
        if self.tables.functions.contains_key(name)
            || self.tables.generics.fn_names.contains_key(name)
        {
            return true;
        }
        self.sig.trait_bounds.values().flatten().any(|&tid| {
            self.tables
                .generics
                .traits
                .get(tid)
                .is_some_and(|defn| defn.methods.iter().any(|method| method.name == name))
        })
    }

    pub(in super::super) fn live_owned(&self) -> Vec<(usize, Type)> {
        // Parameters are owned by the callee but live outside the block
        // scopes; a `return` must release them exactly like a local unless
        // the body moved them out (the drops pass trims by `moved`). A slot
        // present in both lists (the receiver, which the entry scope already
        // holds) is released once.
        let mut seen = std::collections::HashSet::new();
        self.bindings
            .scopes
            .iter()
            .rev()
            .flat_map(|s| s.iter().rev())
            .copied()
            .chain(self.bindings.owned_params.iter().rev().copied())
            .filter(|(id, ty)| self.is_owned(*ty) && seen.insert(*id))
            .collect()
    }
    pub(in super::super) fn expression_index_for(
        &self,
        file: &str,
        tokens: &Rc<Vec<Token>>,
    ) -> Rc<OnceCell<ResolvedExpressions>> {
        if self.cursor.file == file && Rc::ptr_eq(&self.cursor.tokens, tokens) {
            Rc::clone(&self.bindings.resolved_expressions)
        } else {
            Rc::default()
        }
    }

    // Planning aid for the P1.1 slices: with AE_ROUTE_REASONS=1 the first
    // statement that keeps a body off the route is printed with its source
    // line. A compound statement fails because one of the statements inside
    // it fails, so the walk descends into blocks and reports the innermost
    // failing statement — the shape to support next.
    pub(in super::super) fn report_route_reason(
        &self,
        label: &str,
        statement: &ae_syntax::statement::Statement,
        fails: &dyn Fn(&ae_syntax::statement::Statement) -> bool,
    ) {
        if std::env::var_os("AE_ROUTE_REASONS").is_none() {
            return;
        }
        use ae_syntax::statement::{ElseBranch, StatementKind};
        let mut current = statement;
        loop {
            let nested: Option<&ae_syntax::statement::Statement> = match &current.kind {
                StatementKind::If {
                    then_body,
                    else_body,
                    ..
                } => then_body
                    .iter()
                    .find(|s| fails(s))
                    .or_else(|| match else_body {
                        Some(ElseBranch::Block(body)) => body.iter().find(|s| fails(s)),
                        Some(ElseBranch::If(branch)) => fails(branch).then_some(branch.as_ref()),
                        None => None,
                    }),
                StatementKind::While { body, .. }
                | StatementKind::ForRange { body, .. }
                | StatementKind::ForIn { body, .. } => body.iter().find(|s| fails(s)),
                StatementKind::Match { arms, .. } => arms
                    .iter()
                    .flat_map(|arm| arm.body.iter())
                    .find(|s| fails(s)),
                StatementKind::Unsafe(body) | StatementKind::Defer(body) => body.iter().find(|s| fails(s)),
                _ => None,
            };
            match nested {
                Some(next) => current = next,
                None => break,
            }
        }
        let text = self
            .cursor
            .source
            .get(current.range.clone())
            .unwrap_or("")
            .lines()
            .next()
            .unwrap_or("")
            .trim();
        let line = 1 + self.cursor.source[..current.range.start.min(self.cursor.source.len())]
            .matches('\n')
            .count();
        eprintln!(
            "route reason {label} {}:{line}: {}",
            self.cursor.file,
            text.chars().take(80).collect::<String>()
        );
    }

    pub(in super::super) fn resolved_expressions(&self) -> &ResolvedExpressions {
        self.bindings
            .resolved_expressions
            .get_or_init(|| self.build_resolved_expressions())
    }
}
