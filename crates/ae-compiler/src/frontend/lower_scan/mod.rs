//! Lowering module: scan (P1.4 parser split).
mod defs;
mod exprs;
mod stmts;

use super::*;

impl<'a> Parser<'a> {
    /// Builds the module's resolved-expression index. Separate from the cell
    /// so a caller that also needs `&mut self` can pin the Rc locally and
    /// keep the reference off `self`.
    pub(super) fn build_resolved_expressions(&self) -> ResolvedExpressions {
        let mut expressions = ResolvedExpressions::default();
        let Ok((module, body_errors)) = ae_hir::resolver::module::parse_module_tokens_recovering(&self.cursor.file, self.cursor.source, &self.cursor.tokens) else {
            return expressions;
        };
        expressions.shared_body_errors.extend(body_errors);
        let resolution = ae_hir::resolver::resolve::resolve_with_tokens(&module, &[], &self.cursor.tokens);
        self.scan_definitions(&module, &resolution, &mut expressions);
        self.scan_statements(&module, &resolution, &mut expressions);
        self.scan_function_expressions(module, resolution, &mut expressions);
        expressions
    }
}
