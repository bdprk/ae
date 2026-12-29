//! Package and declaration lowering for owned bodies.
use super::{OwnedFunction, OwnedStruct, block};
use crate::{DefId, Edition, OwnedHirModule, lower_owned_module};
use ae_syntax::{Kind, declaration::DeclarationKind};
use std::ops::Range;

/// Standalone files accept structured paths, as does the package loader.
pub fn lower_package_source(
    file: &str,
    source: &str,
    edition: Option<&str>,
) -> Result<OwnedHirModule, String> {
    let edition = edition
        .map(|s| Edition::parse(s).ok_or_else(|| format!("unsupported edition {s}")))
        .transpose()?;
    lower_input(file, source, edition)
}

pub fn lower_source(file: &str, source: &str, edition: Edition) -> Result<OwnedHirModule, String> {
    lower_input(file, source, Some(edition))
}

fn lower_input(
    file: &str,
    source: &str,
    edition: Option<Edition>,
) -> Result<OwnedHirModule, String> {
    let tokens = ae_syntax::lex_diagnostic(source).map_err(|e| e.to_string())?;
    let headers = ae_syntax::module::parse_module_imports(
        file,
        source,
        &tokens,
        matches!(edition, None | Some(Edition::E2027)),
    )
    .map_err(|e| e.to_string())?;
    let body_start = headers.body_start;
    let parsed = crate::resolver::module::parse_with_headers(file, source, &tokens, headers)
        .map_err(|e| e.to_string())?;
    let resolved = crate::resolver::resolve::resolve_with_tokens(&parsed, &[], &tokens);
    lower_parsed(parsed, edition, &tokens[..body_start], resolved, 0)
}

pub(crate) fn lower_parsed(
    parsed: crate::resolver::Module,
    edition: Option<Edition>,
    tokens: &[ae_syntax::Token],
    resolved: crate::resolver::Resolution,
    base: u32,
) -> Result<OwnedHirModule, String> {
    let source = parsed.source.as_str();
    let file = parsed.file.as_str();
    let mut starts = tokens.iter().filter(|t| t.kind == Kind::Use);
    let mut ends = tokens.iter().filter(|t| t.kind == Kind::Semi);
    let imports: Vec<_> = parsed
        .use_paths
        .iter()
        .cloned()
        .map(|path| {
            (
                path,
                starts.next().unwrap().offset..ends.next().unwrap().end,
            )
        })
        .collect();
    if let Some(err) = resolved.diagnostics.first() {
        return Err(err.to_string());
    }
    let mut hir = lower_owned_module(
        file,
        edition.unwrap_or(Edition::E2027),
        &imports,
        &parsed.declarations,
    );
    // A standalone file has no manifest. Keep both import spellings and
    // compatibility aliases available while an explicit 2027 package opts out.
    if edition.is_none() {
        hir.result_aliases = crate::owned::RESULT_ALIASES;
    }
    hir.definition_count =
        u32::try_from(resolved.defs.len()).map_err(|_| "too many definitions")?;
    // The high bit is reserved for synthesized runtime calls.
    if base
        .checked_add(hir.definition_count)
        .is_none_or(|end| end >= 0x8000_0000)
    {
        return Err("package definition limit exceeded".into());
    }
    let nominal: std::collections::HashMap<_, _> = resolved
        .defs
        .iter()
        .filter(|d| {
            !d.imported
                && matches!(
                    d.kind,
                    crate::resolver::DefKind::Struct | crate::resolver::DefKind::Enum
                )
        })
        .map(|d| (d.name.as_str(), DefId(base + d.id.0)))
        .collect();
    let arities: std::collections::HashMap<_, _> = parsed
        .declarations
        .iter()
        .filter(|d| {
            matches!(
                d.kind,
                DeclarationKind::Struct { .. } | DeclarationKind::Enum { .. }
            )
        })
        .map(|d| (d.name.as_str(), d.type_parameters.len()))
        .collect();
    let mut trait_blocks = std::collections::HashMap::new();
    let mut generic_impls = std::collections::HashSet::new();
    for (decl, item) in parsed.declarations.iter().zip(&mut hir.items) {
        if let DeclarationKind::Enum { variants } = &decl.kind {
            let &def = nominal.get(decl.name.as_str()).ok_or("unresolved enum")?;
            item.def = Some(def);
            hir.enums.push(super::OwnedEnum {
                def,
                name: decl.name.clone(),
                type_params: decl
                    .type_parameters
                    .iter()
                    .map(|p| p.name.clone())
                    .collect(),
                variants: variants
                    .iter()
                    .map(|v| super::Variant {
                        name: v.name.clone(),
                        payload: v
                            .payload
                            .iter()
                            .map(|r| source[r.clone()].trim().to_owned())
                            .collect(),
                        span: v.range.clone(),
                    })
                    .collect(),
            });
            continue;
        }
        if let DeclarationKind::Trait { methods } = &decl.kind {
            let id = resolved
                .defs
                .iter()
                .find(|d| {
                    !d.imported && d.kind == crate::resolver::DefKind::Trait && d.name == decl.name
                })
                .ok_or("missing trait definition")?
                .id;
            let def = DefId(base + id.0);
            item.def = Some(def);
            let mut signatures = Vec::new();
            for method in methods {
                let mut params = Vec::new();
                for param in &method.parameters {
                    params.push(if param.borrowed_receiver {
                        if param.mutable {
                            "&mut T".into()
                        } else {
                            "&T".into()
                        }
                    } else if param.ty.is_empty() {
                        "T".into()
                    } else {
                        source[param.ty.clone()].trim().to_owned()
                    });
                }
                signatures.push(crate::owned::TraitSignature {
                    name: method.name.clone(),
                    params,
                    result: source[method.returns.clone()].trim().to_owned(),
                });
            }
            hir.traits.push(crate::owned::OwnedTrait {
                def,
                name: decl.name.clone(),
                methods: signatures,
            });
            continue;
        }
        if let DeclarationKind::Impl { target } = &decl.kind {
            if let Some(range) = target {
                if !decl.type_parameters.is_empty() {
                    return Err("generic trait impl is unsupported".into());
                }
                trait_blocks.insert(decl.range.start, hir.implementations.len());
                hir.implementations.push(crate::owned::TraitImpl {
                    name: decl.name.clone(),
                    target: source[range.clone()].trim().to_owned(),
                    methods: vec![],
                });
                continue;
            }
            if decl.type_parameters.iter().any(|p| !p.bounds.is_empty()) {
                return Err(format!("unsupported trait or bounded impl {}", decl.name));
            }
            let Some(&arity) = arities.get(decl.name.as_str()) else {
                return Err(format!(
                    "impl requires a local struct or enum {}",
                    decl.name
                ));
            };
            if arity != decl.type_parameters.len() {
                return Err(format!("wrong impl parameter count for {}", decl.name));
            }
            if arity != 0 && !generic_impls.insert(&decl.name) {
                return Err(format!("duplicate generic impl for {}", decl.name));
            }
        }
        let DeclarationKind::Struct { fields } = &decl.kind else {
            continue;
        };
        if decl.type_parameters.iter().any(|p| !p.bounds.is_empty()) {
            return Err(format!("unsupported bounds on {}", decl.name));
        }
        let &def = nominal.get(decl.name.as_str()).ok_or("unresolved struct")?;
        item.def = Some(def);
        hir.structs.push(OwnedStruct {
            def,
            name: decl.name.clone(),
            type_params: decl
                .type_parameters
                .iter()
                .map(|t| t.name.clone())
                .collect(),
            fields: fields
                .iter()
                .map(|f| (f.name.clone(), source[f.ty.clone()].to_owned()))
                .collect(),
            copy: decl
                .attributes
                .contains(&ae_syntax::declaration::DeclarationAttribute::DeriveCopy),
        });
    }
    let headers: std::collections::HashMap<_, _> = hir
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| (item.span.clone(), i))
        .collect();
    for occurrence in resolved.functions {
        let f = &parsed.functions[occurrence.function];
        let d = &f.declaration;
        let DeclarationKind::Function {
            parameters,
            returns,
            unsafe_fn: false,
            abi: None,
        } = &d.kind
        else {
            return Err(format!("unsupported signature: {}", d.name));
        };
        let bounds = d
            .type_parameters
            .iter()
            .flat_map(|p| p.bounds.iter().map(|b| (p.name.clone(), b.clone())))
            .collect();
        let def = DefId(base + occurrence.function_def.0);
        let implementation = f.impl_owner.map(|i| &parsed.declarations[i]);
        let trait_block = implementation.and_then(|d| trait_blocks.get(&d.range.start).copied());
        if let Some(i) = trait_block {
            hir.implementations[i].methods.push(def);
        }
        let target = trait_block
            .map(|i| hir.implementations[i].target.as_str())
            .or_else(|| implementation.map(|d| d.name.as_str()));
        let type_params: Vec<_> = implementation
            .unwrap_or(d)
            .type_parameters
            .iter()
            .map(|p| p.name.clone())
            .collect();
        let self_ty = target.map(|name| {
            if type_params.is_empty() {
                name.to_owned()
            } else {
                format!("{name}[{}]", type_params.join(","))
            }
        });
        let owner = if let Some(name) = target {
            if matches!(d.name.as_str(), "main" | "drop") || !d.type_parameters.is_empty() {
                return Err(format!("unsupported inherent method {name}::{}", d.name));
            }
            if trait_block.is_some() {
                None
            } else {
                Some(nominal[name])
            }
        } else {
            let &index = headers.get(&d.range).ok_or("missing function header")?;
            hir.items[index].def = Some(def);
            None
        };
        let spelling = |r: Range<usize>| {
            let text = source[r].trim();
            if text == "Self" {
                self_ty.as_deref().unwrap_or(text).to_owned()
            } else {
                text.to_owned()
            }
        };
        let mut params = Vec::new();
        for (i, p) in parameters.iter().enumerate() {
            let ty = if p.name == "self" {
                if i != 0 || !p.ty.is_empty() {
                    return Err("expected leading untyped self receiver".into());
                }
                let ty = self_ty.as_ref().ok_or("self requires an impl")?;
                match (p.borrowed_receiver, p.mutable) {
                    (true, true) => format!("&mut {ty}"),
                    (true, false) => format!("&{ty}"),
                    _ => ty.clone(),
                }
            } else {
                spelling(p.ty.clone())
            };
            params.push((p.name.clone(), ty, p.mutable && !p.borrowed_receiver));
        }
        hir.functions.push(OwnedFunction {
            owner,
            trait_method: trait_block.is_some(),
            bounds,
            name: d.name.clone(),
            def,
            type_params,
            span: d.range.clone(),
            params,
            result: returns
                .clone()
                .map(spelling)
                .unwrap_or_else(|| "()".to_owned()),
            body: block(source, f.body.as_deref().ok_or("missing function body")?)?,
        });
    }
    hir.visible.extend(
        hir.items
            .iter()
            .filter_map(|item| Some((item.name.clone(), item.def?))),
    );
    hir.source = parsed.source;
    Ok(hir)
}
