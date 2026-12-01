//! A deterministic, normalized dump of the shared syntax tree (M7.2.02).
//!
//! The self-hosting parser differential needs a reference the AE parser can be
//! compared against, exactly as `token_dump` is the reference for the lexer.
//! This module renders the tree `crate::declaration` / `statement` /
//! `expression` / `pattern` build: one line per node, two spaces of indentation
//! per level, and byte offsets as spans. Nothing is sorted, nothing is
//! prettified — the same source always produces the same bytes, and two parsers
//! that agree on the grammar produce the same tree text.
//!
//! Function bodies are opaque byte ranges in the declaration grammar, so the
//! dump parses each body with `statement::parse_block` — the same shared
//! grammar the resolver uses (ADR-0224 R3a).
//!
//! Parse failures render as `error @ start..end: message`, which is what the
//! AE side has to reproduce for error-recovery comparison.

use std::ops::Range;

use ae_span::Diagnostic;

use crate::declaration::{Declaration, DeclarationAttribute, DeclarationKind};
use crate::expression::{Expression, ExpressionKind};
use crate::pattern::{Pattern, PatternKind};
use crate::statement::{ElseBranch, MatchArm, Statement, StatementKind};
use crate::{kind_name, token_text, Kind, Token};

/// Render the normalized tree of one source file, or the first parse error in
/// the `error @ start..end: message` form.
pub fn ast_dump(file: &str, source: &str) -> Result<String, String> {
    let tokens = crate::lex_diagnostic(source).map_err(|error| describe(&error))?;
    let imports = crate::module::parse_use_headers(file, source, &tokens)
        .map_err(|error| describe(&error))?;
    let declarations =
        crate::declaration::parse_declaration_tokens(file, source, &tokens, imports.body_start)
            .map_err(|error| describe(&error))?;
    let mut dumper = Dumper { file, source, tokens: &tokens, out: String::new() };
    dumper.line(0, &format!("module @ 0..{}", source.len()));
    for path in &imports.paths {
        dumper.line(1, &format!("use {path:?}"));
    }
    for declaration in &declarations {
        dumper.declaration(declaration, 1)?;
    }
    Ok(dumper.out)
}

/// The one-line rendering of a parse failure both sides must agree on.
pub fn describe(diagnostic: &Diagnostic) -> String {
    match &diagnostic.primary {
        Some(label) => format!(
            "error @ {}..{}: {}",
            label.span.range.start, label.span.range.end, diagnostic.message
        ),
        None => format!("error: {}", diagnostic.message),
    }
}

struct Dumper<'a> {
    file: &'a str,
    source: &'a str,
    tokens: &'a [Token],
    out: String,
}

impl Dumper<'_> {
    fn line(&mut self, depth: usize, text: &str) {
        for _ in 0..depth {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn span(&self, range: &Range<usize>) -> String {
        format!("@ {}..{}", range.start, range.end)
    }

    fn declaration(&mut self, declaration: &Declaration, depth: usize) -> Result<(), String> {
        let word = match &declaration.kind {
            DeclarationKind::Function { .. } => "fn",
            DeclarationKind::Struct { .. } => "struct",
            DeclarationKind::Enum { .. } => "enum",
            DeclarationKind::Trait { .. } => "trait",
            DeclarationKind::Impl { .. } => "impl",
        };
        let mut head = format!("decl {word} {}", declaration.name);
        if declaration.public {
            head.push_str(" pub");
        }
        if let DeclarationKind::Function { unsafe_fn: true, .. } = &declaration.kind {
            head.push_str(" unsafe");
        }
        if let DeclarationKind::Function { abi: Some(abi), .. } = &declaration.kind {
            head.push_str(&format!(" abi={abi}"));
        }
        if !declaration.attributes.is_empty() {
            let names: Vec<&str> =
                declaration.attributes.iter().map(attribute_name).collect();
            head.push_str(&format!(" attrs={}", names.join(",")));
        }
        let range = self.span(&declaration.range);
        self.line(depth, &format!("{head} {range}"));
        let child = depth + 1;
        for parameter in &declaration.type_parameters {
            let bounds = if parameter.bounds.is_empty() {
                String::new()
            } else {
                format!(" bounds={}", parameter.bounds.join(","))
            };
            self.line(child, &format!("generic {}{}", parameter.name, bounds));
        }
        match &declaration.kind {
            DeclarationKind::Function { parameters, returns, .. } => {
                for parameter in parameters {
                    let mutable = if parameter.mutable { " mut" } else { "" };
                    let span = self.span(&parameter.ty);
                    self.line(child, &format!("param {}{} {}", parameter.name, mutable, span));
                }
                if let Some(returns) = returns {
                    let span = self.span(returns);
                    self.line(child, &format!("returns {span}"));
                }
                if let Some(body) = &declaration.body {
                    let span = self.span(body);
                    self.line(child, &format!("body {span}"));
                    self.block(body, child + 1)?;
                }
            }
            DeclarationKind::Struct { fields } => {
                for field in fields {
                    let span = self.span(&field.ty);
                    self.line(child, &format!("field {} {}", field.name, span));
                }
            }
            DeclarationKind::Enum { variants } => {
                for variant in variants {
                    let span = self.span(&variant.range);
                    self.line(child, &format!("variant {} {}", variant.name, span));
                    for payload in &variant.payload {
                        let span = self.span(payload);
                        self.line(child + 1, &format!("payload {span}"));
                    }
                }
            }
            DeclarationKind::Trait { methods } => {
                for method in methods {
                    let span = self.span(&method.range);
                    self.line(child, &format!("method {} {}", method.name, span));
                    for parameter in &method.parameters {
                        let span = self.span(&parameter.ty);
                        self.line(child + 1, &format!("param {} {}", parameter.name, span));
                    }
                    let span = self.span(&method.returns);
                    self.line(child + 1, &format!("returns {span}"));
                }
            }
            DeclarationKind::Impl { target } => {
                if let Some(target) = target {
                    let span = self.span(target);
                    self.line(child, &format!("target {span}"));
                }
            }
        }
        Ok(())
    }

    /// Parse one `{ ... }` body range and dump its statements.
    fn block(&mut self, body: &Range<usize>, depth: usize) -> Result<(), String> {
        let Some(index) = self.tokens.iter().position(|token| token.offset == body.start) else {
            return Ok(());
        };
        let (statements, _) = crate::statement::parse_block(self.file, self.source, self.tokens, index)
            .map_err(|error| describe(&error))?;
        for statement in &statements {
            self.statement(statement, depth)?;
        }
        Ok(())
    }

    fn statements(&mut self, statements: &[Statement], depth: usize) -> Result<(), String> {
        for statement in statements {
            self.statement(statement, depth)?;
        }
        Ok(())
    }

    fn statement(&mut self, statement: &Statement, depth: usize) -> Result<(), String> {
        let span = self.span(&statement.range);
        let child = depth + 1;
        match &statement.kind {
            StatementKind::Binding { mutable, name, ty, initializer, .. } => {
                let mutable = if *mutable { 1 } else { 0 };
                let ty = match ty {
                    Some(ty) => self.span(ty),
                    None => "-".to_owned(),
                };
                self.line(depth, &format!("binding mutable={mutable} name={name} ty={ty} {span}"));
                self.expression(initializer, child)?;
            }
            StatementKind::Assign { target, operator, value } => {
                self.line(depth, &format!("assign op={} {span}", kind_name(operator)));
                self.expression(target, child)?;
                self.expression(value, child)?;
            }
            StatementKind::PointerStore { pointer, value, .. } => {
                self.line(depth, &format!("pointer_store ptr={pointer} {span}"));
                self.expression(value, child)?;
            }
            StatementKind::Print(value) => {
                self.line(depth, &format!("print {span}"));
                self.expression(value, child)?;
            }
            StatementKind::Assert(value) => {
                self.line(depth, &format!("assert {span}"));
                self.expression(value, child)?;
            }
            StatementKind::Return(value) => {
                self.line(depth, &format!("return {span}"));
                self.expression(value, child)?;
            }
            StatementKind::If { condition, then_body, else_body } => {
                self.line(depth, &format!("if {span}"));
                self.line(child, "cond");
                self.expression(condition, child + 1)?;
                self.line(child, "then");
                self.statements(then_body, child + 1)?;
                match else_body {
                    Some(ElseBranch::Block(body)) => {
                        self.line(child, "else");
                        self.statements(body, child + 1)?;
                    }
                    Some(ElseBranch::If(statement)) => {
                        self.line(child, "else");
                        self.statement(statement, child + 1)?;
                    }
                    None => {}
                }
            }
            StatementKind::While { condition, body } => {
                self.line(depth, &format!("while {span}"));
                self.line(child, "cond");
                self.expression(condition, child + 1)?;
                self.line(child, "body");
                self.statements(body, child + 1)?;
            }
            StatementKind::ForRange { binding, start, end, body, .. } => {
                self.line(depth, &format!("for_range name={binding} {span}"));
                self.line(child, "start");
                self.expression(start, child + 1)?;
                self.line(child, "end");
                self.expression(end, child + 1)?;
                self.line(child, "body");
                self.statements(body, child + 1)?;
            }
            StatementKind::ForIn { binding, iterable, body, .. } => {
                self.line(depth, &format!("for_in name={binding} {span}"));
                self.line(child, "iterable");
                self.expression(iterable, child + 1)?;
                self.line(child, "body");
                self.statements(body, child + 1)?;
            }
            StatementKind::Match { subject, arms } => {
                self.line(depth, &format!("match {span}"));
                self.line(child, "subject");
                self.expression(subject, child + 1)?;
                for arm in arms {
                    self.arm(arm, child)?;
                }
            }
            StatementKind::Break => self.line(depth, &format!("break {span}")),
            StatementKind::Continue => self.line(depth, &format!("continue {span}")),
            StatementKind::Unsafe(body) => {
                self.line(depth, &format!("unsafe {span}"));
                self.statements(body, child)?;
            }
            StatementKind::Expr { value, propagates } => {
                let propagates = if *propagates { 1 } else { 0 };
                self.line(depth, &format!("expr propagates={propagates} {span}"));
                self.expression(value, child)?;
            }
        }
        Ok(())
    }

    fn arm(&mut self, arm: &MatchArm, depth: usize) -> Result<(), String> {
        let span = self.span(&arm.range);
        self.line(depth, &format!("arm {span}"));
        self.pattern(&arm.pattern, depth + 1)?;
        self.line(depth + 1, "body");
        self.statements(&arm.body, depth + 2)
    }

    fn pattern(&mut self, pattern: &Pattern, depth: usize) -> Result<(), String> {
        let span = self.span(&pattern.range);
        match &pattern.kind {
            PatternKind::Wildcard => self.line(depth, &format!("wildcard {span}")),
            PatternKind::Binding(name) => self.line(depth, &format!("binding name={name} {span}")),
            PatternKind::Variant { enum_name, variant, payload, .. } => {
                self.line(depth, &format!("variant enum={enum_name} variant={variant} {span}"));
                if let Some(payload) = payload {
                    self.line(depth + 1, "payload");
                    for item in payload {
                        self.pattern(item, depth + 2)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn expression(&mut self, expression: &Expression, depth: usize) -> Result<(), String> {
        let span = self.span(&expression.range);
        let child = depth + 1;
        match &expression.kind {
            ExpressionKind::Atom(kind) => self.line(depth, &format!("Atom {} {span}", token_text(kind))),
            ExpressionKind::Unit => self.line(depth, &format!("Unit {span}")),
            ExpressionKind::Group(inner) => {
                self.line(depth, &format!("Group {span}"));
                self.expression(inner, child)?;
            }
            ExpressionKind::Propagate(inner) => {
                self.line(depth, &format!("Propagate {span}"));
                self.expression(inner, child)?;
            }
            ExpressionKind::AddressCast { binding, mutable, pointee, .. } => {
                let mutable = if *mutable { 1 } else { 0 };
                let pointee = self.span(pointee);
                self.line(depth, &format!("AddressCast binding={binding} mutable={mutable} pointee={pointee} {span}"));
            }
            ExpressionKind::PointerCast { base, mutable, pointee } => {
                let mutable = if *mutable { 1 } else { 0 };
                let pointee = self.span(pointee);
                self.line(depth, &format!("PointerCast mutable={mutable} pointee={pointee} {span}"));
                self.expression(base, child)?;
            }
            ExpressionKind::ScalarCast { base, target } => {
                let target = self.span(target);
                self.line(depth, &format!("ScalarCast target={target} {span}"));
                self.expression(base, child)?;
            }
            ExpressionKind::BorrowArgument { mutable, name, fields, index, .. } => {
                let mutable = if *mutable { 1 } else { 0 };
                self.line(depth, &format!("BorrowArgument name={name} mutable={mutable} {span}"));
                for (field, range) in fields {
                    let range = self.span(range);
                    self.line(child, &format!("field {field} {range}"));
                }
                if let Some(index) = index {
                    let index = self.span(index);
                    self.line(child, &format!("index {index}"));
                }
            }
            ExpressionKind::Array(elements) => {
                self.line(depth, &format!("Array {span}"));
                for element in elements {
                    self.expression(element, child)?;
                }
            }
            ExpressionKind::Vector(elements) => {
                self.line(depth, &format!("Vector {span}"));
                for element in elements {
                    self.expression(element, child)?;
                }
            }
            ExpressionKind::Struct { target, fields } => {
                self.line(depth, &format!("Struct {span}"));
                self.line(child, "target");
                self.expression(target, child + 1)?;
                for field in fields {
                    let name_range = self.span(&field.name_range);
                    self.line(child, &format!("field {} {}", field.name, name_range));
                    self.expression(&field.value, child + 1)?;
                }
            }
            ExpressionKind::Call { callee, arguments } => {
                self.line(depth, &format!("Call {span}"));
                self.line(child, "callee");
                self.expression(callee, child + 1)?;
                for argument in arguments {
                    self.line(child, "arg");
                    self.expression(argument, child + 1)?;
                }
            }
            ExpressionKind::Index { base, index } => {
                self.line(depth, &format!("Index {span}"));
                self.line(child, "base");
                self.expression(base, child + 1)?;
                self.line(child, "index");
                self.expression(index, child + 1)?;
            }
            ExpressionKind::Field { base, name } => {
                self.line(depth, &format!("Field name={name} {span}"));
                self.expression(base, child)?;
            }
            ExpressionKind::Specialization { base, arguments } => {
                self.line(depth, &format!("Specialization {span}"));
                self.expression(base, child)?;
                self.type_arguments(arguments, child);
            }
            ExpressionKind::BracketedCallTarget { base, arguments } => {
                self.line(depth, &format!("BracketedCallTarget {span}"));
                self.expression(base, child)?;
                self.type_arguments(arguments, child);
            }
            ExpressionKind::Qualified { base, name } => {
                self.line(depth, &format!("Qualified name={name} {span}"));
                self.expression(base, child)?;
            }
            ExpressionKind::Closure { params, return_type, body } => {
                let returns = self.span(return_type);
                let body = self.span(body);
                self.line(depth, &format!("Closure returns={returns} body={body} {span}"));
                for parameter in params {
                    let ty = self.span(&parameter.ty);
                    self.line(child, &format!("param {} {}", parameter.name, ty));
                }
            }
            ExpressionKind::Prefix { operator, operand } => {
                self.line(depth, &format!("Prefix op={} {span}", kind_name(operator)));
                self.expression(operand, child)?;
            }
            ExpressionKind::Binary { left, operator, right } => {
                self.line(depth, &format!("Binary op={} {span}", kind_name(operator)));
                self.expression(left, child)?;
                self.expression(right, child)?;
            }
        }
        Ok(())
    }

    fn type_arguments(&mut self, arguments: &[Range<usize>], depth: usize) {
        for argument in arguments {
            let span = self.span(argument);
            self.line(depth, &format!("type_arg {span}"));
        }
    }
}

fn attribute_name(attribute: &DeclarationAttribute) -> &'static str {
    match attribute {
        DeclarationAttribute::Deprecated => "deprecated",
        DeclarationAttribute::Stable => "stable",
        DeclarationAttribute::Unstable => "unstable",
        DeclarationAttribute::ReprC => "repr(C)",
        DeclarationAttribute::NoMangle => "no_mangle",
        DeclarationAttribute::DeriveCopy => "derive(Copy)",
    }
}

/// The syntax tree of one expression, for tests and one-shot probes.
pub fn expression_dump(file: &str, source: &str) -> Result<String, String> {
    let expression = crate::expression::parse_operator_expression(file, source)
        .map_err(|error| describe(&error))?;
    let tokens = crate::lex_diagnostic(source).map_err(|error| describe(&error))?;
    let mut dumper = Dumper { file, source, tokens: &tokens, out: String::new() };
    dumper.expression(&expression, 0)?;
    Ok(dumper.out)
}

/// `Kind` is public but its spelling is the dump's vocabulary; re-export the
/// token text so a caller can render an atom without reaching into the lexer.
pub fn kind_spelling(kind: &Kind) -> String {
    token_text(kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = r#"use "std/core/print.ae";

enum Shape {
    Circle(i64),
    Empty,
}

struct Point {
    x: i64,
    y: i64,
}

pub fn area(s: Shape) -> i64 {
    match s {
        Shape::Circle(r) => { return 3 * r * r; }
        Shape::Empty => { return 0; }
    }
}

fn main() {
    let p = Point { x: 1, y: 2 };
    let v = vec[1, 2, 3];
    var total = 0;
    for i in 0..3 {
        total += v[i];
    }
    if total > 3 && p.x == 1 {
        print(to_string(total));
    } else {
        print("small");
    }
    while total > 0 {
        total -= 1;
    }
}
"#;

    const GOLDEN: &str = r#"module @ 0..551
  use "std/core/print.ae"
  decl enum Shape @ 26..68
    variant Circle @ 43..54
      payload @ 50..53
    variant Empty @ 60..65
  decl struct Point @ 70..110
    field x @ 92..95
    field y @ 104..107
  decl fn area pub @ 112..252
    param s @ 127..132
    returns @ 137..140
    body @ 141..252
      match @ 147..250
        subject
          Atom Ident "s" @ 153..154
        arm @ 165..206
          variant enum=Shape variant=Circle @ 165..181
            payload
              binding name=r @ 179..180
          body
            return @ 187..204
              Binary op=Star @ 194..203
                Binary op=Star @ 194..199
                  Atom Number 3 @ 194..195
                  Atom Ident "r" @ 198..199
                Atom Ident "r" @ 202..203
        arm @ 215..244
          variant enum=Shape variant=Empty @ 215..227
          body
            return @ 233..242
              Atom Number 0 @ 240..241
  decl fn main @ 254..550
    body @ 264..550
      binding mutable=0 name=p ty=- @ 270..299
        Struct @ 278..298
          target
            Atom Ident "Point" @ 278..283
          field x @ 286..287
            Atom Number 1 @ 289..290
          field y @ 292..293
            Atom Number 2 @ 295..296
      binding mutable=0 name=v ty=- @ 304..325
        Vector @ 312..324
          Atom Number 1 @ 316..317
          Atom Number 2 @ 319..320
          Atom Number 3 @ 322..323
      binding mutable=1 name=total ty=- @ 330..344
        Atom Number 0 @ 342..343
      for_range name=i @ 349..393
        start
          Atom Number 0 @ 358..359
        end
          Atom Number 3 @ 361..362
        body
          assign op=PlusEqual @ 373..387
            Atom Ident "total" @ 373..378
            Index @ 382..386
              base
                Atom Ident "v" @ 382..383
              index
                Atom Ident "i" @ 384..385
      if @ 398..500
        cond
          Binary op=And @ 401..422
            Binary op=Greater @ 401..410
              Atom Ident "total" @ 401..406
              Atom Number 3 @ 409..410
            Binary op=EqEq @ 414..422
              Field name=x @ 414..417
                Atom Ident "p" @ 414..415
              Atom Number 1 @ 421..422
        then
          print @ 433..457
            Call @ 439..455
              callee
                Atom Ident "to_string" @ 439..448
              arg
                Atom Ident "total" @ 449..454
        else
          print @ 479..494
            Atom Text "small" @ 485..492
      while @ 505..548
        cond
          Binary op=Greater @ 511..520
            Atom Ident "total" @ 511..516
            Atom Number 0 @ 519..520
        body
          assign op=MinusEqual @ 531..542
            Atom Ident "total" @ 531..536
            Atom Number 1 @ 540..541
"#;

    #[test]
    fn the_dump_is_the_normalized_tree_of_the_whole_file() {
        assert_eq!(ast_dump("golden.ae", SOURCE).unwrap(), GOLDEN);
    }

    #[test]
    fn the_dump_is_deterministic_and_reparses() {
        let first = ast_dump("golden.ae", SOURCE).unwrap();
        let second = ast_dump("golden.ae", SOURCE).unwrap();
        assert_eq!(first, second);
        // Repository examples render without a panic and end in a newline. The
        // sources are embedded so the test does not depend on the test's cwd.
        for (path, source) in [
            ("examples/traits.ae", include_str!("../../../examples/traits.ae")),
            ("examples/enums.ae", include_str!("../../../examples/enums.ae")),
        ] {
            let dump = ast_dump(path, source).unwrap_or_else(|error| panic!("{path}: {error}"));
            assert!(dump.starts_with("module @ 0.."), "{path}");
            assert!(dump.ends_with('\n'), "{path}");
        }
    }

    #[test]
    fn a_parse_error_renders_one_positioned_line() {
        let error = ast_dump("broken.ae", "fn main() {\n    let = 3;\n}\n").unwrap_err();
        assert!(error.starts_with("error @ "), "{error}");
        assert!(error.ends_with(": expected identifier"), "{error}");
    }

    #[test]
    fn an_expression_dump_mirrors_the_statement_view() {
        let dump = expression_dump("expression.ae", "a + b * 2").unwrap();
        assert_eq!(
            dump,
            "Binary op=Plus @ 0..9\n  Atom Ident \"a\" @ 0..1\n  Binary op=Star @ 4..9\n    Atom Ident \"b\" @ 4..5\n    Atom Number 2 @ 8..9\n"
        );
    }
}

