//! Parser and single-pass semantic checker: tokens to typed statements.
use super::route_marks::*;
use super::*;

#[derive(Default)]
pub(super) struct SharedExpressionEffects {
    pub(super) moves: Vec<usize>,
    pub(super) call_borrows: Vec<usize>,
    pub(super) mut_borrows: Vec<usize>,
}

/// The remedy attached to a use-after-move diagnostic. The move is not tracked
/// to a byte range, so this names both available fixes instead of pointing at a
/// site that may not exist.
pub(super) fn moved_value_hint(diagnostic: ae_span::Diagnostic) -> ae_span::Diagnostic {
    diagnostic.with_suggestion("Owned values move on assignment or when passed by value; read what you need before the move, or build a fresh value.")
}

/// The remedy for `s = f(s)`, where the assignment target is consumed by the
/// call on its own right-hand side.
pub(super) fn moved_self_assignment_hint(diagnostic: ae_span::Diagnostic) -> ae_span::Diagnostic {
    diagnostic.with_suggestion("This call consumes the value being assigned to; bind the result to a new name, or read its fields into locals first.")
}

impl<'a> Parser<'a> {
    pub(super) fn current(&self) -> &Kind {
        &self.cursor.tokens[self.cursor.pos].kind
    }
    /// A lowering site reached a shape the resolved route does not cover.
    /// The token-level expression parser is no longer a fallback: the shape
    /// is a diagnostic with its own span, so a program cannot silently take
    /// a different parser after the cutover.
    pub(super) fn unsupported_expression(&mut self) -> Result<(Expr, Type), ae_span::Diagnostic> {
        Err(self.fail("this expression is not supported by the resolved route yet"))
    }

    /// The diagnostic for a bare generic-enum variant used without its type
    /// arguments (`Option::None`, `Result::Ok(1)`): the example lists one
    /// sample argument per declared parameter, so `Option` suggests `[i64]`
    /// and `Result` suggests `[i64, string]`.
    pub(in crate::frontend) fn generic_enum_inference_error(
        &self,
        base_name: &str,
        variant: &str,
        offset: usize,
    ) -> ae_span::Diagnostic {
        let example = match self.tables.generics.names.get(base_name) {
            Some(&gid) => {
                let args: Vec<&str> = self.tables.generics.defs[gid]
                    .params
                    .iter()
                    .enumerate()
                    .map(|(index, _)| if index == 0 { "i64" } else { "string" })
                    .collect();
                format!(
                    "let x: {base_name}[{}] = {base_name}::{variant}",
                    args.join(", ")
                )
            }
            None => format!("let x: {base_name} = {base_name}::{variant}"),
        };
        self.error_at(
            offset,
            &format!(
                "cannot infer the type arguments of '{base_name}'; annotate the binding, e.g. '{example}'"
            ),
        )
        .with_code("E0502")
    }

    /// Whether a propagation operand is a shape the shared route can lower:
    /// a direct call (marked by the scan), a pure builtin call, or a variant
    /// construction. Anything else keeps the typed token parse.
    pub(super) fn shared_propagation_operand(
        &self,
        operand: &ae_syntax::expression::Expression,
    ) -> bool {
        use ae_syntax::expression::ExpressionKind;
        let ExpressionKind::Call { callee, .. } = &operand.kind else {
            return false;
        };
        match &callee.kind {
            ExpressionKind::Atom(Kind::Ident(name)) => {
                self.resolved_expressions()
                    .direct_calls
                    .contains(&operand.range.start)
                    || (resolved_builtin(name) && !typed_intrinsic(name))
            }
            ExpressionKind::Qualified { .. } => self
                .resolved_expressions()
                .enum_constructors
                .contains(&operand.range.start),
            ExpressionKind::Field { name, .. } => {
                IntMethodKind::from_name(name).is_some_and(IntMethodKind::is_checked)
            }
            _ => false,
        }
    }

    /// The slot a resolved definition names, or the typed route's unknown-
    /// variable diagnostic when a permissive scan handed the lowering an id
    /// the current scope does not bind. A mutant gets a diagnostic, never a
    /// panic.
    pub(super) fn resolved_slot(
        &self,
        def: Option<&ae_resolve::DefId>,
        slots: &HashMap<ae_resolve::DefId, (usize, Type)>,
        offset: usize,
        name: &str,
    ) -> Result<(usize, Type), ae_span::Diagnostic> {
        let def = self.resolved_definition(def, offset, name)?;
        slots.get(&def).copied().ok_or_else(|| {
            self.error_at(offset, &format!("unknown variable '{name}'"))
                .with_code("E0101")
        })
    }

    pub(super) fn resolved_definition(
        &self,
        def: Option<&ae_resolve::DefId>,
        offset: usize,
        name: &str,
    ) -> Result<ae_resolve::DefId, ae_span::Diagnostic> {
        def.copied().ok_or_else(|| {
            self.error_at(offset, &format!("unknown variable '{name}'"))
                .with_code("E0101")
        })
    }

    pub(super) fn fail(&self, message: &str) -> ae_span::Diagnostic {
        let token = &self.cursor.tokens[self.cursor.pos];
        ae_syntax::diagnostic_range(
            &self.cursor.file,
            self.cursor.source,
            token.offset..token.end,
            message,
        )
    }
    // The display form of one instantiation in the recursion trace (M1.3.06):
    // names only, rendered never compared — cycles compare the interned key.
    pub(super) fn instantiation_display(&self, name: &str, args: &[Type]) -> String {
        if args.is_empty() {
            return name.to_owned();
        }
        format!(
            "{}[{}]",
            name,
            args.iter()
                .map(|t| t.name(self.tables.ctx))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
    pub(super) fn instantiation_trace(&self, current: &str) -> String {
        let mut chain: Vec<&str> = self
            .tables
            .generics
            .instantiation_trace
            .iter()
            .map(|(_, _, display)| display.as_str())
            .collect();
        chain.push(current);
        chain.join(" -> ")
    }
    pub(super) fn error_at(&self, offset: usize, message: &str) -> ae_span::Diagnostic {
        let end = self
            .cursor
            .tokens
            .binary_search_by_key(&offset, |token| token.offset)
            .ok()
            .map_or(offset, |index| self.cursor.tokens[index].end);
        ae_syntax::diagnostic_range(&self.cursor.file, self.cursor.source, offset..end, message)
    }
    pub(super) fn binding_label(
        &self,
        diagnostic: ae_span::Diagnostic,
        id: usize,
    ) -> ae_span::Diagnostic {
        let Some(range) = self.bindings.binding_ranges.get(&id) else {
            return diagnostic;
        };
        let source = ae_span::SourceFile {
            name: Some(&self.cursor.file),
            text: self.cursor.source,
        };
        match source.span(range.clone()) {
            Some(span) => diagnostic.with_secondary(span, "binding declared here"),
            None => diagnostic,
        }
    }
    pub(super) fn immutable_binding_error(
        &self,
        diagnostic: ae_span::Diagnostic,
        id: usize,
    ) -> ae_span::Diagnostic {
        let diagnostic = self.binding_label(diagnostic, id);
        if diagnostic.secondary.is_empty() {
            diagnostic
        } else {
            diagnostic.with_suggestion("If mutation is intended, declare the binding with `var`.")
        }
    }
    pub(super) fn duplicate_binding_error(&self, name: &str) -> ae_span::Diagnostic {
        self.duplicate_binding_error_at(self.cursor.tokens[self.cursor.pos].offset, name)
    }

    // The tree-driven callers know the offending token's range already, so
    // they name it directly instead of relying on the moving cursor.
    pub(super) fn duplicate_binding_error_at(&self, at: usize, name: &str) -> ae_span::Diagnostic {
        let diagnostic = self
            .error_at(at, &format!("duplicate variable '{name}'"))
            .with_code("E0104");
        match self.bindings.names.get(name) {
            Some(&(id, _, _)) => self.binding_label(diagnostic, id),
            None => diagnostic,
        }
    }
    pub(super) fn take(&mut self, expected: Kind) -> Result<(), ae_span::Diagnostic> {
        ae_syntax::expect_token(
            &self.cursor.file,
            self.cursor.source,
            &self.cursor.tokens[self.cursor.pos],
            expected,
        )?;
        self.cursor.pos += 1;
        Ok(())
    }
    pub(super) fn identifier(&mut self) -> Result<String, ae_span::Diagnostic> {
        let name = ae_syntax::parse_identifier(
            &self.cursor.file,
            self.cursor.source,
            &self.cursor.tokens[self.cursor.pos],
        )?;
        self.cursor.pos += 1;
        Ok(name.to_owned())
    }
    // Whether an `unsafe` block's body contains any operation the block
    // exists to legalize: a raw dereference, a pointer store, or a call to
    // a declared extern / `unsafe fn`. Nested `unsafe` blocks check their
    // own bodies — the outer block's warning is about ITS body. W0702

    pub(super) fn position(&self) -> (usize, usize) {
        let token = &self.cursor.tokens[self.cursor.pos];
        (token.line, token.column)
    }

    pub(super) fn call_at(
        &mut self,
        end: usize,
        id: usize,
        args: Vec<crate::frontend::Argument>,
        ret: Type,
    ) -> Expr {
        let at = end.saturating_sub(1);
        self.seek_scalar_offset(at);
        let (line, column) = self.position();
        Expr::Call(id, args, ret, line, column)
    }
    // Prelude result types are always registered, so naming one cannot fail.
    pub(super) fn prelude_type(&self, name: &str) -> Type {
        match self.tables.enum_names.get(name) {
            Some(&id) => Type::Enum(self.tables.enums[id].name, id),
            None => unreachable!("prelude enum {name} is registered for every program"),
        }
    }

    // A container loan prevents the shared route from taking ownership.
    // MIR checks the actual lifetime of views and call arguments.
    pub(super) fn has_container_loan(&self, id: usize) -> bool {
        self.legacy_borrow.borrows.iter().any(|&(slot, _, kind)| {
            slot == id && kind == BorrowKind::Container
        })
    }

    pub(super) fn is_borrowed(&self, id: usize) -> bool {
        self.legacy_borrow
            .borrows
            .iter()
            .any(|&(bid, _, _)| bid == id)
            || self
                .legacy_borrow
                .call_borrows
                .iter()
                .any(|&(bid, _)| bid == id)
            || self
                .legacy_borrow
                .mut_borrows
                .iter()
                .any(|&(bid, _)| bid == id)
    }

}

mod methods;
