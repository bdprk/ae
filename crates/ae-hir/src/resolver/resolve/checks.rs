//! Name-level validation gates and diagnostic checks: arity, unsafe calls,
//! struct literal fields, return exhaustiveness, mutability, conditions, and
//! match exhaustiveness.

use std::ops::Range;

use ae_syntax::declaration::DeclarationKind;
use ae_syntax::expression::{Expression, ExpressionKind};
use ae_syntax::pattern::PatternKind;
use ae_syntax::statement::{ElseBranch, Statement, StatementKind};
use ae_syntax::Kind;

use crate::resolver::types::TypeSpelling;
use crate::resolver::{DefId, DefKind};

use super::Walker;

impl Walker<'_> {
    /// The compiler's value-arity rule at name level: a call whose callee
    /// resolved to a module function supplies exactly that function's
    /// parameter count (`function '{name}' expects {n} arguments, got {m}`).
    /// Method calls through a receiver are Field callees and stay out —
    /// their arity is type-checker material.
    pub(super) fn call_arity(&mut self, def: DefId, supplied: usize, range: Range<usize>) {
        let Some(entry) = self.defs.get(def.0 as usize) else {
            return;
        };
        if entry.kind != DefKind::Function || entry.imported {
            return;
        }
        let Some(declaration) = self.module.declarations.iter().find(|declaration| {
            declaration.name == entry.name
                && matches!(declaration.kind, DeclarationKind::Function { .. })
        }) else {
            return;
        };
        let DeclarationKind::Function { parameters, .. } = &declaration.kind else {
            return;
        };
        if parameters.len() != supplied {
            self.diagnostics.push(ae_syntax::diagnostic_range(
                &self.module.file,
                &self.module.source,
                range,
                &format!(
                    "function '{}' expects {} arguments, got {}",
                    entry.name,
                    parameters.len(),
                    supplied
                ),
            ));
        }
    }

    /// `unsafe fn` and `extern "C"` declarations of this module require an
    /// enclosing unsafe block at their call sites (the compiler's E0701).
    pub(super) fn unsafe_call_gate(&mut self, def: DefId, range: Range<usize>) {
        let Some(entry) = self.defs.get(def.0 as usize) else {
            return;
        };
        if entry.kind != DefKind::Function || entry.imported {
            return;
        }
        let Some(declaration) = self.module.declarations.iter().find(|declaration| {
            declaration.name == entry.name
                && matches!(declaration.kind, DeclarationKind::Function { .. })
        }) else {
            return;
        };
        let DeclarationKind::Function { unsafe_fn, abi, .. } = &declaration.kind else {
            return;
        };
        if *unsafe_fn || abi.is_some() {
            self.diagnostics.push(
                ae_syntax::diagnostic_range(
                    &self.module.file,
                    &self.module.source,
                    range,
                    &format!("call to unsafe function '{}' requires 'unsafe'", entry.name),
                )
                .with_code("E0701"),
            );
        }
    }

    /// Struct literal fields against the declared struct: unknown names,
    /// names specified twice, and declared fields the literal never
    /// covers, with the compiler's texts (probes u1-u3).
    pub(super) fn struct_literal_fields(
        &mut self,
        def: DefId,
        fields: &[ae_syntax::expression::FieldInitializer],
    ) {
        let Some(entry) = self.defs.get(def.0 as usize) else {
            return;
        };
        if entry.imported {
            return;
        }
        let struct_name = entry.name.clone();
        let Some(declaration) = self.module.declarations.iter().find(|declaration| {
            declaration.name == struct_name
                && matches!(declaration.kind, DeclarationKind::Struct { .. })
        }) else {
            return;
        };
        let DeclarationKind::Struct { fields: declared } = &declaration.kind else {
            return;
        };
        let mut covered: Vec<String> = Vec::new();
        for field in fields {
            if !declared
                .iter()
                .any(|declared_field| declared_field.name == field.name)
            {
                self.diagnostics.push(ae_syntax::diagnostic_range(
                    &self.module.file,
                    &self.module.source,
                    field.name_range.clone(),
                    &format!("struct '{struct_name}' has no field '{}'", field.name),
                ));
                continue;
            }
            if covered.contains(&field.name) {
                self.diagnostics.push(ae_syntax::diagnostic_range(
                    &self.module.file,
                    &self.module.source,
                    field.name_range.clone(),
                    &format!("field '{}' specified twice", field.name),
                ));
            }
            covered.push(field.name.clone());
        }
        for declared_field in declared {
            if !covered.contains(&declared_field.name) {
                self.diagnostics.push(ae_syntax::diagnostic_range(
                    &self.module.file,
                    &self.module.source,
                    declared_field.name_range.clone(),
                    &format!(
                        "missing field '{}' in '{} construction'",
                        declared_field.name, struct_name
                    ),
                ));
            }
        }
    }

    /// The compiler's type-arity rule at name level: a specialization of a
    /// module item supplies exactly that item's type-parameter count
    /// (`'{name}' takes {n} type argument(s), found {m}`). Prelude types
    /// are not module items and stay out.
    pub(super) fn type_argument_arity(
        &mut self,
        def: DefId,
        supplied: usize,
        range: Range<usize>,
    ) {
        let Some(entry) = self.defs.get(def.0 as usize) else {
            return;
        };
        if entry.imported {
            return;
        }
        let expected = match entry.kind {
            DefKind::Struct | DefKind::Enum | DefKind::Function | DefKind::Impl => self
                .module
                .declarations
                .iter()
                .find(|declaration| declaration.name == entry.name)
                .map(|declaration| declaration.type_parameters.len())
                .unwrap_or(0),
            _ => return,
        };
        if expected != supplied {
            self.diagnostics.push(ae_syntax::diagnostic_range(
                &self.module.file,
                &self.module.source,
                range,
                &format!(
                    "'{}' takes {} type argument(s), found {}",
                    entry.name, expected, supplied
                ),
            ));
        }
    }

    /// Whether every path through these statements ends in a return.
    /// A `return` anywhere in the list decides (what follows is
    /// unreachable); an `if` needs both branches; a `match` needs every
    /// arm; an `unsafe` block recurses; a `while` never guarantees —
    /// even `while true` is rejected by the compiler (probe r2).
    pub(super) fn definitely_returns(statements: &[Statement]) -> bool {
        for statement in statements {
            match &statement.kind {
                StatementKind::Return(_) => return true,
                StatementKind::If {
                    then_body,
                    else_body,
                    ..
                } => {
                    let then_returns = Walker::definitely_returns(then_body);
                    let else_returns = match else_body {
                        Some(ElseBranch::Block(body)) => Walker::definitely_returns(body),
                        Some(ElseBranch::If(nested)) => {
                            Walker::definitely_returns(std::slice::from_ref(nested))
                        }
                        None => false,
                    };
                    if then_returns && else_returns {
                        return true;
                    }
                }
                StatementKind::Match { arms, .. } if !arms.is_empty() => {
                    if arms.iter().all(|arm| Walker::definitely_returns(&arm.body)) {
                        return true;
                    }
                }
                StatementKind::Unsafe(body) if Walker::definitely_returns(body) => {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    /// A `&mut binding` / `&mut binding.field` needs a binding that is
    /// writable: a `var` local or a `&mut T` parameter (whose writes go
    /// through the pointer). The compiler's diagnostic is `cannot take a
    /// mutable pointer to an immutable binding; declare it with 'var'`
    /// (probe b1).
    pub(super) fn mutable_borrow_gate(&mut self, target: Option<DefId>, range: Range<usize>) {
        let Some(def) = target.and_then(|id| self.defs_local(id)) else {
            return;
        };
        if !def.mutable && !def.writable_through {
            self.diagnostics.push(ae_syntax::diagnostic_range(
                &self.module.file,
                &self.module.source,
                range,
                "cannot take a mutable pointer to an immutable binding; declare it with 'var'",
            ));
        }
    }

    /// A write to a binding that permits neither rebinding nor writes
    /// through is the compiler's "cannot assign to immutable variable"
    /// (probes: plain parameters, `let` bindings, `&self` receivers reject;
    /// `var` bindings and `&mut T` parameters accept).
    pub(super) fn writability(
        &mut self,
        target: Option<DefId>,
        name: &str,
        range: Range<usize>,
        through: bool,
    ) {
        let Some(def_id) = target else { return };
        let Some(entry) = self.defs_local(def_id) else {
            return;
        };
        let allowed = if through {
            entry.writable_through
        } else {
            entry.mutable
        };
        if !allowed {
            self.diagnostics.push(ae_syntax::diagnostic_range(
                &self.module.file,
                &self.module.source,
                range,
                &format!("cannot assign to immutable variable '{name}'"),
            ));
        }
    }

    /// A condition position (`if`, `while`) needs a boolean expression —
    /// the compiler's text applies when the shape is known; a deferred
    /// shape stays silent.
    pub(super) fn condition_check(&mut self, condition: &Expression) {
        let Some(shape) = self.infer_expression(condition) else {
            return;
        };
        if !matches!(shape, TypeSpelling::Primitive("bool")) {
            self.diagnostics.push(ae_syntax::diagnostic_range(
                &self.module.file,
                &self.module.source,
                condition.range.clone(),
                "condition must be a boolean expression",
            ));
        }
    }

    /// The compiler's rule: the match subject is a bare enum variable
    /// (`match needs a bare enum variable as its subject`, probes b2/b3 —
    /// even a field read of an enum value is rejected). A known shape that
    /// is not an enum value fails; unknown and deferred shapes stay silent.
    pub(super) fn match_subject_check(
        &mut self,
        subject: &Expression,
        subject_shape: &Option<TypeSpelling>,
    ) {
        let bare_variable = matches!(&subject.kind, ExpressionKind::Atom(Kind::Ident(_)));
        let is_enum_value = match subject_shape {
            Some(TypeSpelling::Named { def }) => self
                .defs
                .get(def.0 as usize)
                .is_some_and(|entry| entry.kind == DefKind::Enum),
            Some(TypeSpelling::GenericInstance { def, .. }) => self
                .defs
                .get(def.0 as usize)
                .is_some_and(|entry| entry.kind == DefKind::Enum),
            Some(TypeSpelling::Prelude { .. }) => true,
            _ => false,
        };
        if bare_variable && !is_enum_value && subject_shape.is_some() {
            self.diagnostics.push(ae_syntax::diagnostic_range(
                &self.module.file,
                &self.module.source,
                subject.range.clone(),
                "match needs a bare enum variable as its subject",
            ));
        }
    }

    /// Every variant of the matched enum needs an arm unless an arm binds
    /// the whole value (`Binding` patterns are catch-alls). Generic enums
    /// name the missing variant with their instantiated arguments.
    pub(super) fn exhaustiveness(
        &mut self,
        subject: &Expression,
        arms: &[ae_syntax::statement::MatchArm],
    ) {
        let subject_shape = self.infer_expression(subject);
        let (enum_def, type_arguments, generic) = match subject_shape {
            Some(TypeSpelling::Named { def }) => (def, Vec::new(), false),
            Some(TypeSpelling::GenericInstance { def, arguments }) => (def, arguments, true),
            _ => return,
        };
        let Some(variants) = self.variants.get(&enum_def) else {
            return;
        };
        let type_arguments = &type_arguments;
        let enum_entry = self.defs.get(enum_def.0 as usize);
        let mut covered: Vec<String> = Vec::new();
        let mut catch_all = false;
        for arm in arms {
            match &arm.pattern.kind {
                PatternKind::Wildcard | PatternKind::Binding(_) => catch_all = true,
                PatternKind::Variant { variant, .. } => covered.push(variant.clone()),
            }
        }
        if catch_all {
            return;
        }
        let enum_name = enum_entry
            .map(|entry| entry.name.clone())
            .unwrap_or_default();

        for variant_name in variants.keys() {
            if covered
                .iter()
                .any(|covered_name| covered_name == variant_name)
            {
                continue;
            }
            let spelled = if generic {
                let arguments: Vec<String> = type_arguments
                    .iter()
                    .map(|argument| argument.describe())
                    .collect();
                format!("{enum_name}[{}]::{variant_name}", arguments.join(", "))
            } else {
                format!("{enum_name}::{variant_name}")
            };
            self.diagnostics.push(ae_syntax::diagnostic_range(
                &self.module.file,
                &self.module.source,
                subject.range.clone(),
                &format!("match is not exhaustive: '{spelled}' is not handled"),
            ));
        }
    }
}
