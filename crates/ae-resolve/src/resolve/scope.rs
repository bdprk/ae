//! Phase 2 setup (`Pass::bodies`), lexical scope stack, local binding
//! declarations, and name-occurrence lookup.

use std::collections::HashMap;
use std::ops::Range;

use ae_syntax::declaration::DeclarationKind;
use ae_syntax::statement::Statement;
use ae_syntax::Kind;

use crate::types::{classify, TypeSpelling};
use crate::{DefEntry, DefId, DefKind, Occurrence, Role};

use super::{FnOccurrences, Pass, Walker};

/// Why a name is looked up. `LocalOnly` modes come with the compiler's
/// `E0101 unknown variable` when nothing live matches; value positions may
/// legitimately reach builtins/prelude/imports, so an unresolved `Normal`
/// or `ItemsOnly` lookup stays silent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lookup {
    Normal,
    LocalOnly,
    ItemsOnly,
}

pub(super) type ScopeFrame = (Range<usize>, Vec<(String, Option<DefId>)>);

impl<'m> Pass<'m> {
    /// Phase 2: per function, parameters then the body walk. Each
    /// function's locals number after everything registered so far —
    /// items first, then the previous functions' locals — so ids stay
    /// unique across the table.
    pub(super) fn bodies(&mut self) {
        for (index, unit) in self.module.functions.iter().enumerate() {
            let base = self.defs.len() as u32;
            let function_def = self.function_defs[index];
            let (type_params, self_name) = self.spelling_context(unit);
            let declared_return = match &unit.declaration.kind {
                DeclarationKind::Function {
                    returns: Some(range),
                    ..
                } if range.start != range.end => {
                    let lookup = |name: &str| self.items.get(name).copied();
                    Some(
                        classify(
                            self.tokens,
                            &lookup,
                            &type_params,
                            self_name.as_deref(),
                            range.clone(),
                        )
                        .spelling,
                    )
                }
                _ => None,
            };
            let body_range = unit.declaration.body.clone().unwrap_or(0..0);
            let mut walker = Walker {
                module: self.module,
                tokens: self.tokens,
                items: &self.items,
                variants: &self.variants,
                methods: &self.methods,
                defs: &self.defs,
                type_params: type_params.clone(),
                self_name: self_name.clone(),
                declared_return,
                body_end: None,
                unsafe_depth: 0,
                spellings: Vec::new(),
                base,
                function_def,
                locals: Vec::new(),
                live: HashMap::new(),
                blocks: vec![(body_range.clone(), Vec::new())],
                binding_visibility: Vec::new(),
                occurrences: Vec::new(),
                closure_bodies: Vec::new(),
                specialization_arguments: HashMap::new(),
                pointer_cast_targets: HashMap::new(),
                closure_headers: HashMap::new(),
                expression_types: HashMap::new(),
                scalar_bindings: HashMap::new(),
                diagnostics: Vec::new(),
            };
            if let DeclarationKind::Function { parameters, .. } = &unit.declaration.kind {
                for parameter in parameters {
                    // `&mut T` / `*mut T` parameters accept writes through
                    // the binding; everything else only by `var` (probes
                    // w7-w9). A bare receiver keeps an empty range and
                    // inherits `mutable` from the receiver spelling.
                    let writable_through = if parameter.ty.start == parameter.ty.end {
                        // A bare receiver: `&mut self` writes through, the
                        // by-value and `&self` forms do not (probe w1).
                        parameter.mutable
                    } else {
                        matches!(
                            classify(
                                self.tokens,
                                &|name: &str| self.items.get(name).copied(),
                                &type_params,
                                self_name.as_deref(),
                                parameter.ty.clone()
                            )
                            .spelling,
                            crate::TypeSpelling::Borrow { mutable: true, .. }
                                | crate::TypeSpelling::Pointer { mutable: true, .. }
                                // `&mut [T]` stores elements through the slice (ADR-0236 rung 4).
                                | crate::TypeSpelling::Slice { mutable: true, .. },
                        )
                    };
                    let inferred = if parameter.ty.start != parameter.ty.end {
                        Some(
                            classify(
                                self.tokens,
                                &|name: &str| self.items.get(name).copied(),
                                &type_params,
                                self_name.as_deref(),
                                parameter.ty.clone(),
                            )
                            .spelling,
                        )
                    } else if parameter.name == "self" {
                        // A receiver's shape comes from the impl target:
                        // by-value owns it, `&self` borrows, `&mut self`
                        // mutably borrows. The flavor sits in the tokens
                        // before the receiver's name (`&mut` / `&`).
                        let name_token = self
                            .tokens
                            .iter()
                            .position(|token| token.offset == parameter.name_range.start);
                        let borrowed = name_token
                            .map(|index| {
                                let mut back = index;
                                if back > 0 && self.tokens[back - 1].kind == Kind::Mut {
                                    back -= 1;
                                }
                                back > 0 && self.tokens[back - 1].kind == Kind::Amp
                            })
                            .unwrap_or(false);
                        let target = self_name
                            .as_deref()
                            .and_then(|name| self.items.get(name))
                            .map(|def| TypeSpelling::Named { def: *def });
                        match (borrowed, target) {
                            (true, Some(target)) => Some(TypeSpelling::Borrow {
                                mutable: parameter.mutable,
                                inner: Box::new(target),
                            }),
                            (_, target) => target,
                        }
                    } else {
                        None
                    };
                    walker.declare(
                        parameter.name.clone(),
                        DefKind::Parameter,
                        parameter.name_range.clone(),
                        parameter.mutable,
                        writable_through,
                        inferred,
                        body_range.start,
                    );
                }
            }
            let body_end = unit.declaration.body.as_ref().map(|body| body.end);
            walker.body_end = body_end;
            if let Some(body) = &unit.body {
                walker.block(body, body_range);
            }
            // A function that declares a return type must return on every
            // path; the compiler's `function may exit without returning a
            // value` sits on the closing brace (probes r1-r5: if/else both,
            // full match arms and unsafe blocks count, `while true` does
            // not).
            let non_unit_return = match &unit.declaration.kind {
                DeclarationKind::Function {
                    returns: Some(range),
                    ..
                } => self.module.source.get(range.clone()).map(str::trim) != Some("()"),
                _ => false,
            };
            if non_unit_return
                && let Some(body) = &unit.body
                && !Walker::definitely_returns(body)
                && let Some(end) = body_end
            {
                walker.diagnostics.push(ae_syntax::diagnostic_range(
                    &self.module.file,
                    &self.module.source,
                    end..end,
                    "function may exit without returning a value",
                ));
            }
            let Walker {
                locals,
                occurrences,
                binding_visibility,
                spellings,
                diagnostics,
                closure_bodies,
                specialization_arguments,
                pointer_cast_targets,
                closure_headers,
                expression_types,
                ..
            } = walker;
            self.defs.extend(locals);
            self.spellings.extend(spellings);
            self.diagnostics.extend(diagnostics);
            self.functions.push(FnOccurrences {
                function: index,
                function_def,
                occurrences,
                binding_visibility,
                closure_bodies,
                specialization_arguments,
                pointer_cast_targets,
                closure_headers,
                expression_types,
            });
        }
    }
}

impl Walker<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn declare(
        &mut self,
        name: String,
        kind: DefKind,
        range: Range<usize>,
        mutable: bool,
        writable_through: bool,
        inferred: Option<TypeSpelling>,
        visible_from: usize,
    ) -> DefId {
        let id = DefId(self.base + self.locals.len() as u32);
        self.locals.push(DefEntry {
            id,
            name: name.clone(),
            kind,
            range: range.clone(),
            owner: Some(self.function_def),
            mutable,
            writable_through,
            inferred,
            imported: false,
        });
        if kind != DefKind::ClosureParameter && self.live.contains_key(&name) {
            self.diagnostics.push(
                ae_syntax::diagnostic_range(
                    &self.module.file,
                    &self.module.source,
                    range,
                    &format!("duplicate variable '{name}'"),
                )
                .with_code("E0104"),
            );
        } else {
            let previous = self.live.insert(name.clone(), id);
            if let Some((scope, bindings)) = self.blocks.last_mut() {
                bindings.push((name, previous));
                self.binding_visibility
                    .push((id, visible_from.max(scope.start)..scope.end));
            }
        }
        id
    }

    pub(super) fn occurrence(
        &mut self,
        name: &str,
        range: Range<usize>,
        role: Role,
        mode: Lookup,
    ) -> Option<DefId> {
        let target = match mode {
            Lookup::Normal => self
                .live
                .get(name)
                .copied()
                .or_else(|| self.items.get(name).copied()),
            Lookup::LocalOnly => self.live.get(name).copied(),
            Lookup::ItemsOnly => self.items.get(name).copied(),
        };
        if target.is_none() && mode == Lookup::LocalOnly {
            self.diagnostics.push(
                ae_syntax::diagnostic_range(
                    &self.module.file,
                    &self.module.source,
                    range.clone(),
                    &format!("unknown variable '{name}'"),
                )
                .with_code("E0101"),
            );
        }
        self.occurrences.push(Occurrence {
            range,
            name: name.to_owned(),
            role,
            target,
        });
        target
    }

    /// A local's def entry; items have no mutability to check.
    pub(super) fn defs_local(&self, id: DefId) -> Option<&DefEntry> {
        let offset = id.0 as usize;
        if offset >= self.base as usize {
            self.locals.get(offset - self.base as usize)
        } else {
            None
        }
    }

    pub(super) fn close_scope(&mut self) {
        let Some((_, bindings)) = self.blocks.pop() else {
            return;
        };
        for (name, previous) in bindings.into_iter().rev() {
            if let Some(previous) = previous {
                self.live.insert(name, previous);
            } else {
                self.live.remove(&name);
            }
        }
    }

    pub(super) fn block_range(&self, header_end: usize, body: &[Statement]) -> Range<usize> {
        let next = self
            .tokens
            .partition_point(|token| token.offset < header_end);
        let Some(rel_open) = self.tokens[next..]
            .iter()
            .position(|token| token.kind == Kind::LBrace)
        else {
            let end = body.last().map_or(header_end, |last| last.range.end);
            return header_end..end.max(header_end);
        };
        let open = next + rel_open;
        let close = body.last().map_or(open + 1, |last| {
            self.tokens
                .partition_point(|token| token.offset < last.range.end)
        });
        let end = self
            .tokens
            .get(close)
            .or_else(|| self.tokens.get(open))
            .map_or(header_end, |token| token.end);
        self.tokens[open].end..end.max(self.tokens[open].end)
    }

    pub(super) fn block(&mut self, body: &[Statement], range: Range<usize>) {
        self.blocks.push((range, Vec::new()));
        for statement in body {
            self.statement(statement);
        }
        self.close_scope();
    }

    /// A loop binding lives exactly for its body: declared into the body's
    /// own block, gone when the block ends (the compiler inserts before the
    /// body and removes after the loop).
    pub(super) fn scoped_binding(
        &mut self,
        binding: &str,
        binding_range: Range<usize>,
        body: &[Statement],
        scope: Range<usize>,
        inferred: Option<TypeSpelling>,
    ) {
        let visible_from = scope.start;
        self.blocks.push((scope, Vec::new()));
        self.declare(
            binding.to_owned(),
            DefKind::ForBinding,
            binding_range,
            false,
            false,
            inferred,
            visible_from,
        );
        for statement in body {
            self.statement(statement);
        }
        self.close_scope();
    }
}
