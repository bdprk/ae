//! Expression resolution, qualified member lookup, closure bodies, and
//! assignment targets.

use std::ops::Range;
use std::sync::Arc;

use ae_syntax::expression::{ClosureParam, Expression, ExpressionKind};
use ae_syntax::statement::parse_statements_until_close;
use ae_syntax::Kind;

use crate::resolver::types::{classify, SpellingEntry, SpellingRole};
use crate::resolver::{DefId, DefKind, Occurrence, Role};

use super::scope::Lookup;
use super::{ClosureBody, Walker};

impl Walker<'_> {
    /// Walk one expression and return what its root name resolved to, so a
    /// `Qualified` member can look up its qualifier. Only name-rooted shapes
    /// forward a target; composites return `None`.
    pub(super) fn expr(&mut self, expression: &Expression, role: Role) -> Option<DefId> {
        let target = self.walk_expression(expression, role);
        let checked = self.check_scalar_expression(expression, target);
        self.expression_types
            .insert(expression.range.clone(), checked);
        target
    }

    fn walk_expression(&mut self, expression: &Expression, role: Role) -> Option<DefId> {
        match &expression.kind {
            ExpressionKind::Atom(Kind::Ident(name)) => {
                let mode = match role {
                    Role::Construct | Role::Qualifier => Lookup::ItemsOnly,
                    _ => Lookup::Normal,
                };
                self.occurrence(name, expression.range.clone(), role, mode)
            }
            ExpressionKind::Atom(_) | ExpressionKind::Unit => None,
            ExpressionKind::Group(inner) | ExpressionKind::Propagate(inner) => {
                self.expr(inner, role)
            }
            ExpressionKind::AddressCast {
                binding,
                binding_range,
                mutable,
                pointee,
            } => {
                self.pointer_cast_targets.insert(pointee.start, *mutable);
                let range = binding_range.clone();
                let mutable = *mutable;
                let target = self.occurrence(binding, range.clone(), Role::Borrow, Lookup::LocalOnly);
                if mutable {
                    self.mutable_borrow_gate(target, range);
                }
                None
            }
            ExpressionKind::PointerCast {
                base,
                mutable,
                pointee,
            } => {
                self.pointer_cast_targets.insert(pointee.start, *mutable);
                self.expr(base, role)
            }
            // A scalar cast names a type, not a value: only the base is walked.
            ExpressionKind::ScalarCast { base, .. } => self.expr(base, role),
            ExpressionKind::BorrowArgument {
                name,
                name_range,
                mutable,
                index,
                ..
            } => {
                let mutable = *mutable;
                let target =
                    self.occurrence(name, name_range.clone(), Role::Borrow, Lookup::LocalOnly);
                if mutable {
                    self.mutable_borrow_gate(target, name_range.clone());
                }
                // `&name[index]` reads the index; `&name[start..end]` reads both
                // bounds (ADR-0236 rung 3). The bracket contents are a byte
                // range in the shared grammar, so parse them back into trees
                // and resolve them like any other read.
                if let Some(range) = index {
                    let parts: Vec<Range<usize>> =
                        match ae_syntax::expression::split_range_argument(self.tokens, range) {
                            Some((start, end)) => vec![start, end],
                            None => vec![range.clone()],
                        };
                    for part in parts {
                        let start = self.tokens.partition_point(|token| token.offset < part.start);
                        if let Ok((expression, _)) = ae_syntax::expression::parse_expression_tokens(
                            &self.module.file,
                            &self.module.source,
                            self.tokens,
                            start,
                            false,
                        ) {
                            self.expr(&expression, Role::Read);
                        }
                    }
                }
                None
            }
            ExpressionKind::Array(items) | ExpressionKind::Vector(items) => {
                for item in items {
                    self.expr(item, Role::Read);
                }
                None
            }
            ExpressionKind::Struct { target, fields } => {
                let construct_target = self.expr(target, Role::Construct);
                if let Some(def) = construct_target {
                    self.struct_literal_fields(def, fields);
                }
                for field in fields {
                    self.expr(&field.value, Role::Read);
                }
                construct_target
            }
            ExpressionKind::Call { callee, arguments } => {
                let callee_target = self.expr(callee, Role::Call);
                if self.unsafe_depth == 0 {
                    // Statement-position pointer calls are unsafe on their
                    // own (the compiler's text, no code).
                    if let ExpressionKind::Atom(Kind::Ident(name)) = &callee.kind
                        && matches!(name.as_str(), "ptr_write" | "ptr_drop_in_place")
                    {
                        self.diagnostics.push(ae_syntax::diagnostic_range(
                            &self.module.file,
                            &self.module.source,
                            callee.range.clone(),
                            &format!(
                                "{} is an unsafe operation; wrap it in an 'unsafe {{ ... }}' block",
                                name
                            ),
                        ));
                    }
                    // A module function declared `unsafe fn` or
                    // `extern "C"` needs an enclosing unsafe block (E0701).
                    if let Some(def) = callee_target {
                        self.unsafe_call_gate(def, callee.range.clone());
                    }
                }
                if let Some(def) = callee_target {
                    self.call_arity(def, arguments.len(), callee.range.clone());
                }
                for argument in arguments {
                    self.expr(argument, Role::Read);
                }
                callee_target
            }
            ExpressionKind::Index { base, index } => {
                let base_target = self.expr(base, role);
                self.expr(index, Role::Read);
                base_target
            }
            ExpressionKind::Field { base, .. } => self.expr(base, role),
            // `Name[Types]` behind a call or standalone: the grammar kept
            // the argument ranges precisely so the resolver could decide by
            // the base name (local index vs generic item).
            ExpressionKind::Specialization { base, arguments } => {
                self.specialization_arguments
                    .insert(base.range.start, arguments.as_slice().into());
                let base_target = self.expr(base, role);
                if let Some(def) = base_target {
                    self.type_argument_arity(def, arguments.len(), base.range.clone());
                }
                base_target
            }
            ExpressionKind::BracketedCallTarget { base, arguments } => {
                self.specialization_arguments
                    .insert(base.range.start, arguments.as_slice().into());
                self.expr(base, role)
            }
            ExpressionKind::Qualified { base, name } => {
                let base_target = self.expr(base, Role::Qualifier);
                self.qualified_member(base_target, name, role, expression.range.clone(), base.range.end)
            }
            ExpressionKind::Closure {
                params,
                body,
                return_type,
            } => {
                self.closure_headers
                    .insert(expression.range.start, Arc::new(expression.clone()));
                self.closure(params, body, return_type);
                None
            }
            ExpressionKind::Prefix {
                operator: _,
                operand,
            } => self.expr(operand, role),
            ExpressionKind::Binary { left, right, .. } => {
                self.expr(left, Role::Read);
                self.expr(right, Role::Read);
                None
            }
        }
    }

    /// `Name::member` in expression position: a variant of a known enum or
    /// an associated function of a known type's inherent impl. The grammar
    /// keeps the member as a bare string, so its range is scanned out of the
    /// tokens between the qualifier and the end of this expression. An
    /// unknown member is recorded as an occurrence with no target — the type
    /// checker owns the rejection.
    fn qualified_member(
        &mut self,
        base: Option<DefId>,
        name: &str,
        role: Role,
        window: Range<usize>,
        after: usize,
    ) -> Option<DefId> {
        let target = base.and_then(|base_def| {
            if let Some(table) = self.variants.get(&base_def) {
                return table.get(name).copied();
            }
            self.methods.get(&base_def).and_then(|list| {
                list.iter()
                    .find(|(method_name, _)| method_name == name)
                    .map(|(_, id)| *id)
            })
        });
        let range = self.member_range(name, after, window.end);
        self.occurrences.push(Occurrence {
            range,
            name: name.to_owned(),
            role,
            target,
        });
        target
    }

    /// A closure body is a brace-balanced range the grammar keeps opaque.
    /// The resolver parses it with the shared statement grammar inside a
    /// nested scope: the parameters bind for the body and die with it, and
    /// occurrences inside resolve against parameters, enclosing locals and
    /// items. Capture semantics stay with the type checker (R3c).
    fn closure(&mut self, params: &[ClosureParam], body: &Range<usize>, return_type: &Range<usize>) {
        let diagnostics_start = self.diagnostics.len();
        self.blocks.push((body.start + 1..body.end, Vec::new()));
        for param in params {
            let shape = if param.ty.start == param.ty.end {
                None
            } else {
                let spelled = classify(
                    self.tokens,
                    &|name: &str| self.items.get(name).copied(),
                    &self.type_params,
                    self.self_name.as_deref(),
                    param.ty.clone(),
                );
                self.spellings.push(SpellingEntry {
                    owner: self.function_def,
                    role: SpellingRole::ClosureParameter,
                    name: param.name.clone(),
                    spelled: spelled.clone(),
                });
                Some(spelled.spelling)
            };
            self.declare(
                param.name.clone(),
                DefKind::ClosureParameter,
                param.name_range.clone(),
                false,
                false,
                shape,
                body.start + 1,
            );
        }
        // The closure's return spelling sits between the parameters and the
        // body; an empty range means the spelling carries no return type.
        let closure_return = if return_type.start != return_type.end {
            let spelled = classify(
                self.tokens,
                &|name: &str| self.items.get(name).copied(),
                &self.type_params,
                self.self_name.as_deref(),
                return_type.clone(),
            );
            let shape = spelled.spelling.clone();
            self.spellings.push(SpellingEntry {
                owner: self.function_def,
                role: SpellingRole::ClosureReturn,
                name: String::new(),
                spelled,
            });
            Some(shape)
        } else {
            None
        };
        if let Some(open) = self
            .tokens
            .iter()
            .position(|token| token.offset == body.start)
        {
            let occurrences_start = self.occurrences.len();
            let locals_start = self.locals.len();
            let prev_return = std::mem::replace(&mut self.declared_return, closure_return);
            // The grammar accepted the literal's header; a body that does
            // not parse stays opaque rather than inventing diagnostics.
            if let Ok((statements, _)) = parse_statements_until_close(
                &self.module.file,
                &self.module.source,
                self.tokens,
                open + 1,
            ) {
                for statement in &statements {
                    self.statement(statement);
                }
                self.declared_return = prev_return;
                let has_binding_conflict = self.diagnostics[diagnostics_start..]
                    .iter()
                    .any(|diagnostic| diagnostic.code.as_deref() == Some("E0104"));
                // Captures: reads inside the body whose target is an
                // outer def (declared before this closure's locals
                // began). The compiler owns the capture mode.
                let mut captures: Vec<DefId> = Vec::new();
                for occurrence in &self.occurrences[occurrences_start..] {
                    if occurrence.role != Role::Read {
                        continue;
                    }
                    let Some(target) = occurrence.target else {
                        continue;
                    };
                    let outer = (self.base as usize..self.base as usize + locals_start)
                        .contains(&(target.0 as usize));
                    if outer && !captures.contains(&target) {
                        captures.push(target);
                    }
                }
                self.closure_bodies.push(ClosureBody {
                    start: body.start,
                    end: body.end,
                    statements: statements.into(),
                    has_binding_conflict,
                    captures,
                });
            }
        }
        self.close_scope();
    }

    fn member_range(&self, name: &str, after: usize, end: usize) -> Range<usize> {
        for token in self.tokens {
            if token.offset < after {
                continue;
            }
            if token.end > end {
                break;
            }
            if let Kind::Ident(spelled) = &token.kind
                && spelled == name
            {
                return token.offset..token.end;
            }
        }
        after..after
    }

    /// The left side of an assignment: the root name must be a live local
    /// (the compiler answers `E0101` otherwise), names nested under index or
    /// field access keep the same rule, everything else stays a plain read
    /// for the type checker to reject.
    pub(super) fn assign_target(&mut self, target: &Expression) {
        self.assign_target_at(target, false);
    }

    /// `through` is false for the assignment's root name (rebinding, needs
    /// `var`) and true once the name sits under field or index access
    /// (writes through the binding, needs `var` or a `&mut` / `*mut` type).
    fn assign_target_at(&mut self, target: &Expression, through: bool) {
        match &target.kind {
            ExpressionKind::Atom(Kind::Ident(name)) => {
                let resolved =
                    self.occurrence(name, target.range.clone(), Role::Write, Lookup::LocalOnly);
                self.writability(resolved, name, target.range.clone(), through);
            }

            ExpressionKind::Group(inner) => self.assign_target_at(inner, through),
            ExpressionKind::Index { base, index } => {
                self.assign_target_at(base, true);
                self.expr(index, Role::Read);
            }
            ExpressionKind::Field { base, .. } => self.assign_target_at(base, true),
            // A call, a literal, a pointer cast … is not a writable place;
            // keep it as a read so the type checker owns the rejection.
            _ => {
                self.expr(target, Role::Read);
            }
        }
    }
}
