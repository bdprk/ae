//! Phase 1 (item registration, import seeding) and Phase 1.5 (declaration type
//! spelling classification).

use std::collections::HashMap;
use std::ops::Range;

use ae_syntax::declaration::{Declaration, DeclarationKind};
use ae_syntax::{Kind, Token};

use crate::module::Module;
use crate::types::{classify, SpellingEntry, SpellingRole};
use crate::{DefEntry, DefId, DefKind};

use super::Pass;

impl<'m> Pass<'m> {
    pub(super) fn register(
        &mut self,
        name: &str,
        kind: DefKind,
        range: Range<usize>,
        owner: Option<DefId>,
    ) -> DefId {
        self.register_imported(name, kind, range, owner, false)
    }

    fn register_imported(
        &mut self,
        name: &str,
        kind: DefKind,
        range: Range<usize>,
        owner: Option<DefId>,
        imported: bool,
    ) -> DefId {
        let id = DefId(self.defs.len() as u32);
        self.defs.push(DefEntry {
            id,
            name: name.to_owned(),
            kind,
            range,
            owner,
            mutable: false,
            writable_through: false,
            inferred: None,
            imported,
        });
        id
    }

    /// Byte range of the identifier that spells `name` inside `window`.
    /// Declaration ranges start at `pub`/attribute markers, so the name is
    /// the first matching identifier inside the range.
    pub(super) fn name_range(&self, name: &str, window: Range<usize>) -> Range<usize> {
        for token in self.tokens {
            if token.offset < window.start {
                continue;
            }
            if token.end > window.end {
                break;
            }
            if let Kind::Ident(spelled) = &token.kind
                && spelled == name
            {
                return token.offset..token.end;
            }
        }
        window
    }

    /// Phase 1: one def per item, in declaration order — variants after
    /// their enum, methods after their impl. Bodies walk in phase 2, so a
    /// function may use an item declared later in the file.
    pub(super) fn items(&mut self) {
        // Top-level functions keep source order in `module.functions`, so
        // walking declarations in order and consuming the next unit without
        // an impl owner pairs every `fn` declaration with its unit.
        let mut top_level: Vec<usize> = self
            .module
            .functions
            .iter()
            .enumerate()
            .filter(|(_, unit)| unit.impl_owner.is_none())
            .map(|(index, _)| index)
            .collect();
        let mut methods_of: HashMap<usize, Vec<usize>> = HashMap::new();
        for (unit_index, unit) in self.module.functions.iter().enumerate() {
            if let Some(owner) = unit.impl_owner {
                methods_of.entry(owner).or_default().push(unit_index);
            }
        }
        let mut pending: Vec<Option<DefId>> = vec![None; self.module.functions.len()];
        type InherentMethods = (String, DefId, Vec<(String, DefId)>);
        let mut inherent: Vec<InherentMethods> = Vec::new();
        for declaration_index in 0..self.module.declarations.len() {
            let declaration = &self.module.declarations[declaration_index];
            match &declaration.kind {
                DeclarationKind::Function { .. } => {
                    let id = self.register(
                        &declaration.name,
                        DefKind::Function,
                        self.name_range(&declaration.name, declaration.range.clone()),
                        None,
                    );
                    self.claim_item(&declaration.name, id);
                    let unit_index = top_level.remove(0);
                    pending[unit_index] = Some(id);
                }
                DeclarationKind::Struct { .. } => {
                    let id = self.register(
                        &declaration.name,
                        DefKind::Struct,
                        self.name_range(&declaration.name, declaration.range.clone()),
                        None,
                    );
                    self.claim_item(&declaration.name, id);
                }
                DeclarationKind::Enum { variants } => {
                    let id = self.register(
                        &declaration.name,
                        DefKind::Enum,
                        self.name_range(&declaration.name, declaration.range.clone()),
                        None,
                    );
                    self.claim_item(&declaration.name, id);
                    let mut table = HashMap::new();
                    for variant in variants {
                        let vid = self.register(
                            &variant.name,
                            DefKind::Variant,
                            variant.range.clone(),
                            Some(id),
                        );
                        table.insert(variant.name.clone(), vid);
                    }
                    self.variants.insert(id, table);
                }
                DeclarationKind::Trait { .. } => {
                    let id = self.register(
                        &declaration.name,
                        DefKind::Trait,
                        self.name_range(&declaration.name, declaration.range.clone()),
                        None,
                    );
                    self.claim_item(&declaration.name, id);
                }
                DeclarationKind::Impl { target } => {
                    let impl_id = self.register(
                        &declaration.name,
                        DefKind::Impl,
                        self.name_range(&declaration.name, declaration.range.clone()),
                        None,
                    );
                    let mut inherent_methods: Vec<(String, DefId)> = Vec::new();
                    for &method_index in methods_of.get(&declaration_index).into_iter().flatten() {
                        let method = &self.module.functions[method_index].declaration;
                        let id = self.register(
                            &method.name,
                            DefKind::Function,
                            self.name_range(&method.name, method.range.clone()),
                            Some(impl_id),
                        );
                        pending[method_index] = Some(id);
                        inherent_methods.push((method.name.clone(), id));
                    }
                    // An inherent impl is named by its target type, so its
                    // methods answer `Type::method`; a trait impl is named
                    // by the trait and dispatches through types, which the
                    // resolver does not own. The item table is complete only
                    // after the walk, so the pairing happens below.
                    if target.is_none() {
                        inherent.push((declaration.name.clone(), impl_id, inherent_methods));
                    }
                }
            }
        }
        self.function_defs = pending
            .into_iter()
            .enumerate()
            .map(|(index, slot)| {
                slot.unwrap_or_else(|| {
                    let decl = &self.module.functions[index].declaration;
                    self.register(
                        &decl.name,
                        DefKind::Function,
                        self.name_range(&decl.name, decl.range.clone()),
                        None,
                    )
                })
            })
            .collect();
        // Pair every inherent impl's methods with its target type's item def.
        for (type_name, _, method_defs) in inherent {
            if let Some(&type_def) = self.items.get(&type_name) {
                self.methods.insert(type_def, method_defs);
            }
        }
    }

    /// Make the imports' `pub` items visible under free names. Ranges come
    /// from the imported module's own source, so each import is lexed once.
    pub(super) fn seed_imports(&mut self, imports: &[(String, Module)]) {
        for (_, imported) in imports {
            let Ok(tokens) = ae_syntax::lex_diagnostic(&imported.source) else {
                continue;
            };
            for declaration in &imported.declarations {
                if !declaration.public {
                    continue;
                }
                let visible = match &declaration.kind {
                    DeclarationKind::Function { .. } => DefKind::Function,
                    DeclarationKind::Struct { .. } => DefKind::Struct,
                    DeclarationKind::Enum { variants } => {
                        let id = self.register_imported(
                            &declaration.name,
                            DefKind::Enum,
                            self.import_name_range(&tokens, declaration),
                            None,
                            true,
                        );
                        let mut table = HashMap::new();
                        for variant in variants {
                            let vid = self.register_imported(
                                &variant.name,
                                DefKind::Variant,
                                variant.range.clone(),
                                Some(id),
                                true,
                            );
                            table.insert(variant.name.clone(), vid);
                        }
                        self.variants.insert(id, table);
                        self.claim_free(&declaration.name, id);
                        continue;
                    }
                    DeclarationKind::Trait { .. } => DefKind::Trait,
                    DeclarationKind::Impl { .. } => continue,
                };
                let id = self.register_imported(
                    &declaration.name,
                    visible,
                    self.import_name_range(&tokens, declaration),
                    None,
                    true,
                );
                self.claim_free(&declaration.name, id);
            }
        }
    }

    /// Imported items claim only free names: the entry module's own items
    /// always win, and two imports colliding is one diagnostic.
    fn claim_free(&mut self, name: &str, id: DefId) {
        if !self.items.contains_key(name) {
            self.items.insert(name.to_owned(), id);
        } else {
            self.diagnostics.push(ae_syntax::diagnostic_range(
                &self.module.file,
                &self.module.source,
                self.defs[id.0 as usize].range.clone(),
                &format!("'{name}' is also defined in an imported file"),
            ));
        }
    }

    /// The name token's range inside an imported module's own source.
    fn import_name_range(&self, tokens: &[Token], declaration: &Declaration) -> Range<usize> {
        for token in tokens {
            if token.offset < declaration.range.start {
                continue;
            }
            if token.end > declaration.range.end {
                break;
            }
            if let Kind::Ident(spelled) = &token.kind
                && *spelled == declaration.name
            {
                return token.offset..token.end;
            }
        }
        declaration.range.clone()
    }

    fn claim_item(&mut self, name: &str, id: DefId) {
        // The compiler words this per kind ("duplicate function", "duplicate
        // trait", …); the resolver keeps one neutral message and no code,
        // because assigning the compiler's codes here would claim parity the
        // pass does not have on broken programs.
        if self.items.insert(name.to_owned(), id).is_some() {
            self.diagnostics.push(ae_syntax::diagnostic_range(
                &self.module.file,
                &self.module.source,
                self.defs[id.0 as usize].range.clone(),
                &format!("duplicate top-level name '{name}'"),
            ));
        }
    }

    /// The type-parameter names a function's spellings see, plus the impl
    /// target when the function sits inside an impl (`Self`).
    pub(super) fn spelling_context(&self, unit: &crate::module::FnUnit) -> (Vec<String>, Option<String>) {
        let mut params: Vec<String> = unit
            .declaration
            .type_parameters
            .iter()
            .map(|p| p.name.clone())
            .collect();
        let mut self_name = None;
        if let Some(owner) = unit.impl_owner
            && let Some(impl_declaration) = self.module.declarations.get(owner)
        {
            params.extend(
                impl_declaration
                    .type_parameters
                    .iter()
                    .map(|p| p.name.clone()),
            );
            self_name = match &impl_declaration.kind {
                DeclarationKind::Impl { target } => match target {
                    Some(range) => self.first_ident_in(range.clone()),
                    None => Some(impl_declaration.name.clone()),
                },
                _ => None,
            };
        }
        (params, self_name)
    }

    /// Phase 1.5: classify every type spelling on declarations. Runs after
    /// the item walk (named spellings resolve through the complete item
    /// map) and before the body walk. Struct fields and variant payloads
    /// first, then functions in module order; a function sees its own type
    /// parameters plus the ones its impl declares, and `Self` resolves to
    /// the impl's target where one is spelled. Closure parameter spellings
    /// stay unclassified for now - they live in statement trees, not on
    /// declarations (ADR-0228 records the gap).
    pub(super) fn spellings(&mut self) {
        let items = |name: &str| self.items.get(name).copied();
        let mut spellings = Vec::new();
        let mut impl_params: HashMap<usize, Vec<String>> = HashMap::new();
        let mut impl_self: HashMap<usize, Option<String>> = HashMap::new();
        for (declaration_index, declaration) in self.module.declarations.iter().enumerate() {
            match &declaration.kind {
                DeclarationKind::Struct { fields } => {
                    let Some(owner) = self.items.get(&declaration.name).copied() else {
                        continue;
                    };
                    let params: Vec<String> = declaration
                        .type_parameters
                        .iter()
                        .map(|p| p.name.clone())
                        .collect();
                    for field in fields {
                        spellings.push(SpellingEntry {
                            owner,
                            role: SpellingRole::Field,
                            name: field.name.clone(),
                            spelled: classify(
                                self.tokens,
                                &items,
                                &params,
                                None,
                                field.ty.clone(),
                            ),
                        });
                    }
                }
                DeclarationKind::Enum { variants } => {
                    let Some(owner) = self.items.get(&declaration.name).copied() else {
                        continue;
                    };
                    let params: Vec<String> = declaration
                        .type_parameters
                        .iter()
                        .map(|p| p.name.clone())
                        .collect();
                    for variant in variants {
                        for payload in &variant.payload {
                            spellings.push(SpellingEntry {
                                owner,
                                role: SpellingRole::VariantPayload,
                                name: variant.name.clone(),
                                spelled: classify(
                                    self.tokens,
                                    &items,
                                    &params,
                                    None,
                                    payload.clone(),
                                ),
                            });
                        }
                    }
                }
                DeclarationKind::Impl { target } => {
                    impl_params.insert(
                        declaration_index,
                        declaration
                            .type_parameters
                            .iter()
                            .map(|p| p.name.clone())
                            .collect(),
                    );
                    // An inherent impl is named by its target; a trait impl
                    // spells the target after `for` - the first identifier
                    // of that range stands for it.
                    let self_name = match target {
                        Some(range) => self.first_ident_in(range.clone()),
                        None => Some(declaration.name.clone()),
                    };
                    impl_self.insert(declaration_index, self_name);
                }
                _ => {}
            }
        }
        for (unit_index, unit) in self.module.functions.iter().enumerate() {
            let fn_def = self.function_defs[unit_index];
            let (params, self_name) = self.spelling_context(unit);
            let self_name = self_name.as_deref();
            if let DeclarationKind::Function {
                parameters,
                returns,
                ..
            } = &unit.declaration.kind
            {
                for parameter in parameters {
                    // A bare receiver (`self`, `&self`, `&mut self`) keeps an
                    // empty type range: there is no spelling to classify.
                    if parameter.ty.start == parameter.ty.end {
                        continue;
                    }
                    spellings.push(SpellingEntry {
                        owner: fn_def,
                        role: SpellingRole::Parameter,
                        name: parameter.name.clone(),
                        spelled: classify(
                            self.tokens,
                            &items,
                            &params,
                            self_name,
                            parameter.ty.clone(),
                        ),
                    });
                }
                if let Some(returns) = returns {
                    spellings.push(SpellingEntry {
                        owner: fn_def,
                        role: SpellingRole::Return,
                        name: String::new(),
                        spelled: classify(
                            self.tokens,
                            &items,
                            &params,
                            self_name,
                            returns.clone(),
                        ),
                    });
                }
            }
        }
        self.spellings = spellings;
    }

    fn first_ident_in(&self, window: Range<usize>) -> Option<String> {
        self.tokens
            .iter()
            .filter(|token| token.offset >= window.start && token.end <= window.end)
            .find_map(|token| match &token.kind {
                Kind::Ident(name) => Some(name.clone()),
                _ => None,
            })
    }
}
