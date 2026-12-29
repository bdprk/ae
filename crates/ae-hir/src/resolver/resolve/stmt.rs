//! Statement and match-pattern resolution.

use ae_syntax::declaration::DeclarationKind;
use ae_syntax::expression::{Expression, ExpressionKind};
use ae_syntax::pattern::{Pattern, PatternKind};
use ae_syntax::statement::{ElseBranch, Statement, StatementKind};
use ae_syntax::Kind;

use crate::resolver::types::{classify, SpellingEntry, SpellingRole, TypeSpelling};
use crate::resolver::{DefKind, Occurrence, Role};

use super::scope::Lookup;
use super::{ExpressionType, Walker};

impl Walker<'_> {
    pub(super) fn statement(&mut self, statement: &Statement) {
        match &statement.kind {
            StatementKind::Binding {
                mutable,
                name,
                name_range,
                ty,
                initializer,
            } => {
                self.expr(initializer, Role::Read);
                // A `let v: Type = …` annotation is the binding's declared
                // shape: it wins over the initializer's inference and joins
                // the spelling table (so hover and type dumps show it).
                let annotated = ty.as_ref().map(|range| {
                    let spelled = classify(
                        self.tokens,
                        &|name: &str| self.items.get(name).copied(),
                        &self.type_params,
                        self.self_name.as_deref(),
                        range.clone(),
                    );
                    let spelling = spelled.spelling.clone();
                    self.spellings.push(SpellingEntry {
                        owner: self.function_def,
                        role: SpellingRole::LocalBinding,
                        name: name.clone(),
                        spelled,
                    });
                    spelling
                });
                let inferred = annotated.or_else(|| self.infer_expression(initializer));
                let binding = self.declare(
                    name.clone(),
                    DefKind::Binding,
                    name_range.clone(),
                    *mutable,
                    *mutable,
                    inferred,
                    statement.range.end,
                );
                if let Some(ExpressionType::Checked(scalar)) =
                    self.expression_types.get(&initializer.range)
                {
                    self.scalar_bindings.insert(binding, *scalar);
                }
            }
            StatementKind::Assign { target, value, .. } => {
                self.assign_target(target);
                self.expr(value, Role::Read);
            }
            StatementKind::PointerStore {
                pointer,
                pointer_range,
                value,
            } => {
                // Writing through the pointer does not modify the pointer
                // binding, so an immutable `let` pointer stays writable
                // through — the compiler agrees.
                self.occurrence(
                    pointer,
                    pointer_range.clone(),
                    Role::DerefWrite,
                    Lookup::LocalOnly,
                );
                self.expr(value, Role::Read);
            }
            StatementKind::Print(value) | StatementKind::Assert(value) => {
                self.expr(value, Role::Read);
            }
            StatementKind::If {
                condition,
                then_body,
                else_body,
            } => {
                self.expr(condition, Role::Read);
                self.condition_check(condition);
                let then_range = self.block_range(condition.range.end, then_body);
                let then_end = then_range.end;
                self.block(then_body, then_range);
                match else_body {
                    Some(ElseBranch::Block(body)) => {
                        self.block(body, self.block_range(then_end, body));
                    }
                    Some(ElseBranch::If(nested)) => self.statement(nested),
                    None => {}
                }
            }
            StatementKind::While { condition, body } => {
                self.expr(condition, Role::Read);
                self.condition_check(condition);
                self.block(body, self.block_range(condition.range.end, body));
            }
            StatementKind::ForRange {
                binding,
                binding_range,
                start,
                end,
                body,
            } => {
                self.expr(start, Role::Read);
                self.expr(end, Role::Read);
                self.scoped_binding(
                    binding,
                    binding_range.clone(),
                    body,
                    self.block_range(end.range.end, body),
                    Some(TypeSpelling::Primitive("i64")),
                );
            }
            StatementKind::ForIn {
                binding,
                binding_range,
                iterable,
                body,
            } => {
                self.expr(iterable, Role::Read);
                // A vector iterable hands its element type to the binding.
                let element = match self.infer_expression(iterable) {
                    Some(TypeSpelling::Composite {
                        family: "vec",
                        arguments,
                    }) => arguments.into_iter().next(),
                    _ => None,
                };
                self.scoped_binding(
                    binding,
                    binding_range.clone(),
                    body,
                    self.block_range(iterable.range.end, body),
                    element,
                );
            }
            StatementKind::Match { subject, arms } => {
                self.expr(subject, Role::Read);
                let subject_shape = self.infer_expression(subject);
                self.match_subject_check(subject, &subject_shape);
                self.exhaustiveness(subject, arms);
                for arm in arms {
                    self.blocks
                        .push((self.block_range(arm.pattern.range.end, &arm.body), Vec::new()));
                    self.pattern(&arm.pattern, subject_shape.clone());
                    for statement in &arm.body {
                        self.statement(statement);
                    }
                    self.close_scope();
                }
            }
            StatementKind::Defer(body) => {
                self.block(body, self.block_range(statement.range.start, body));
            }
            StatementKind::Unsafe(body) => {
                self.unsafe_depth += 1;
                self.block(body, self.block_range(statement.range.start, body));
                self.unsafe_depth -= 1;
            }
            StatementKind::Break | StatementKind::Continue => {}
            StatementKind::Expr { value, .. } => {
                self.expr(value, Role::Read);
            }
            StatementKind::Return(value) => {
                self.expr(value, Role::Read);
                // A returned shape must agree with the declaration when
                // both are known; a deferred shape stays silent.
                if let Some(declared) = self.declared_return.clone()
                    && !matches!(declared, TypeSpelling::Unknown(_))
                {
                    let returned = self.infer_expression(value);
                    if let Some(returned) = returned
                        && !self.contextual_return_matches(value, &declared)
                        && returned != declared
                    {
                        self.diagnostics.push(ae_syntax::diagnostic_range(
                            &self.module.file,
                            &self.module.source,
                            statement.range.clone(),
                            &format!("return type must be {}", declared.describe()),
                        ));
                    }
                }
            }
        }
    }

    /// An unspecialized struct literal can obtain arguments from the return type.
    /// Field compatibility is checked against the instantiated layout by typeck.
    /// A bare generic enum variant (`Option::None`, `Result::Ok(..)`) spells
    /// no type arguments; its concrete shape comes from the expected type, so
    /// a return of one agrees with a declared instantiation of the same enum.
    fn contextual_return_matches(&self, value: &Expression, declared: &TypeSpelling) -> bool {
        if let ExpressionKind::Struct { target, .. } = &value.kind
            && let ExpressionKind::Atom(Kind::Ident(name)) = &target.kind
            && let TypeSpelling::GenericInstance { def, .. } = declared
        {
            return self.items.get(name) == Some(def);
        }
        let callee = match &value.kind {
            ExpressionKind::Qualified { .. } => value,
            ExpressionKind::Call { callee, .. } => callee,
            _ => return false,
        };
        let ExpressionKind::Qualified { base, .. } = &callee.kind else { return false };
        let ExpressionKind::Atom(Kind::Ident(base_name)) = &base.kind else { return false };
        match declared {
            TypeSpelling::Prelude { name, .. } => *name == base_name.as_str(),
            TypeSpelling::Named { def }
            | TypeSpelling::GenericInstance { def, .. } => self.items.get(base_name) == Some(def),
            _ => false,
        }
    }

    /// Match-arm patterns bind names and point at variants. `inferred` is
    /// the shape a top-level binding pattern takes (the subject's); variant
    /// payloads type from the enum declaration's payload spellings, in
    /// payload order.
    fn pattern(&mut self, pattern: &Pattern, subject_shape: Option<TypeSpelling>) {
        match &pattern.kind {
            PatternKind::Wildcard => {}
            PatternKind::Binding(name) => {
                // The pattern covers exactly the binding's name token.
                self.declare(
                    name.clone(),
                    DefKind::PatternBinding,
                    pattern.range.clone(),
                    false,
                    false,
                    subject_shape,
                    pattern.range.end,
                );
            }
            PatternKind::Variant {
                enum_name,
                variant,
                variant_range,
                payload,
            } => {
                if let Some(enum_id) = self.items.get(enum_name)
                    && let Some(table) = self.variants.get(enum_id)
                    && let Some(variant_id) = table.get(variant)
                {
                    self.occurrences.push(Occurrence {
                        range: variant_range.clone(),
                        name: variant.clone(),
                        role: Role::Read,
                        target: Some(*variant_id),
                    });
                }
                // The payload bindings carry the variant's payload spellings,
                // classified against the enum's own type parameters.
                let (_enum_params, subject_arguments) = match &subject_shape {
                    Some(TypeSpelling::GenericInstance { def, arguments }) => {
                        let params = self
                            .defs
                            .get(def.0 as usize)
                            .map(|entry| entry.name.clone())
                            .and_then(|name| {
                                self.module
                                    .declarations
                                    .iter()
                                    .find(|declaration| declaration.name == name)
                            })
                            .map(|declaration| {
                                declaration
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| parameter.name.clone())
                                    .collect()
                            })
                            .unwrap_or_default();
                        (params, arguments.clone())
                    }
                    // The prelude's `Option[T]` is the one generic whose
                    // payloads types come from the subject.
                    Some(TypeSpelling::Prelude { name, arguments }) if *name == "Option" => {
                        (vec!["T".to_owned()], arguments.clone())
                    }
                    _ => (Vec::new(), Vec::new()),
                };
                let payload_shapes: Vec<Option<TypeSpelling>> = self
                    .module
                    .declarations
                    .iter()
                    .find(|declaration| {
                        declaration.name == *enum_name
                            && matches!(declaration.kind, DeclarationKind::Enum { .. })
                    })
                    .and_then(|declaration| match &declaration.kind {
                        DeclarationKind::Enum { variants } => variants
                            .iter()
                            .find(|candidate| candidate.name == *variant)
                            .map(|found| found.payload.clone()),
                        _ => None,
                    })
                    .map(|payload_ranges| {
                        let enum_params: Vec<String> = self
                            .module
                            .declarations
                            .iter()
                            .find(|declaration| declaration.name == *enum_name)
                            .map(|declaration| {
                                declaration
                                    .type_parameters
                                    .iter()
                                    .map(|parameter| parameter.name.clone())
                                    .collect()
                            })
                            .unwrap_or_default();
                        payload_ranges
                            .iter()
                            .map(|range| {
                                let shape = classify(
                                    self.tokens,
                                    &|lookup: &str| self.items.get(lookup).copied(),
                                    &enum_params,
                                    None,
                                    range.clone(),
                                )
                                .spelling;
                                Some(crate::resolver::types::substitute(
                                    shape,
                                    &enum_params,
                                    &subject_arguments,
                                ))
                            })
                            .collect()
                    })
                    // The compiler's prelude enums have no declaration here:
                    // `Option[T]`'s payloads are the subject's arguments in
                    // order (one for `Some`, none for `None`).
                    .or_else(|| {
                        if subject_arguments.is_empty() {
                            return None;
                        }
                        Some(
                            payload
                                .iter()
                                .map(|_| Some(subject_arguments.first().cloned()).flatten())
                                .collect(),
                        )
                    })
                    .unwrap_or_default();
                if let Some(payload) = payload {
                    for (index, inner) in payload.iter().enumerate() {
                        let shape = payload_shapes.get(index).cloned().flatten();
                        self.pattern(inner, shape);
                    }
                }
            }
        }
    }
}
