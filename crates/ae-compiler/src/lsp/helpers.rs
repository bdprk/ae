/// The occurrence covering `offset`, with its resolved def. Occurrences in
/// closure bodies are included (the resolver walked them), so cursors inside
/// closures resolve too.
pub(super) fn occurrence_at(
    resolution: &ae_resolve::resolve::Resolution,
    offset: usize,
) -> Option<(&ae_resolve::Occurrence, &ae_resolve::DefEntry)> {
    let occurrence = resolution
        .functions
        .iter()
        .flat_map(|function| &function.occurrences)
        .find(|occurrence| occurrence.range.start <= offset && offset < occurrence.range.end)?;
    let def = resolution.defs.get(occurrence.target?.0 as usize)?;
    Some((occurrence, def))
}

/// The def under `offset`: an occurrence's target when the cursor reads or
/// writes a name, otherwise the def whose own declaration name the cursor
/// sits on (declarations have no occurrence of their own). An occurrence
/// wins, because it disambiguates shadowed names.
pub(super) fn def_at(
    resolution: &ae_resolve::resolve::Resolution,
    offset: usize,
) -> Option<&ae_resolve::DefEntry> {
    if let Some((_, def)) = occurrence_at(resolution, offset) {
        return Some(def);
    }
    resolution
        .defs
        .iter()
        .find(|def| !def.imported && def.range.start <= offset && offset < def.range.end)
}

/// The display form of a spelling, with named defs rendered as their item
/// names (the bare `describe()` prints def ids, which are table internals).
pub(super) fn describe_spelling(
    spelling: &ae_resolve::TypeSpelling,
    resolution: &ae_resolve::resolve::Resolution,
) -> String {
    match spelling {
        ae_resolve::TypeSpelling::Named { def } => resolution
            .defs
            .get(def.0 as usize)
            .map(|entry| entry.name.clone())
            .unwrap_or_else(|| "unknown".to_owned()),
        ae_resolve::TypeSpelling::Borrow { mutable, inner } => {
            format!(
                "&{}{}",
                if *mutable { "mut " } else { "" },
                describe_spelling(inner, resolution)
            )
        }
        ae_resolve::TypeSpelling::Pointer { mutable, pointee } => {
            format!(
                "*{}{}",
                if *mutable { "mut " } else { "" },
                describe_spelling(pointee, resolution)
            )
        }
        other => other.describe(),
    }
}

/// The LSP SymbolKind number for a def kind (12 function, 23 struct,
/// 10 enum, 11 trait, 2 module-ish impl, 13 variable fallback).
pub(super) fn symbol_kind_number(kind: ae_resolve::DefKind) -> u32 {
    match kind {
        ae_resolve::DefKind::Function => 12,
        ae_resolve::DefKind::Struct => 23,
        ae_resolve::DefKind::Enum => 10,
        ae_resolve::DefKind::Trait => 11,
        ae_resolve::DefKind::Impl => 2,
        _ => 13,
    }
}

/// An imported function's declared signature, sliced from its own module's
/// source (`fn name(params) -> ret`) — the entry-side def table has no
/// parameter spellings for imported items.
pub(super) fn imported_fn_signature(
    imports: &[(String, ae_resolve::module::Module)],
    def: &ae_resolve::DefEntry,
) -> Option<String> {
    let (_, import_module) = imports.iter().find(|(_, module)| {
        module
            .declarations
            .iter()
            .any(|declaration| declaration.name == def.name)
    })?;
    let declaration = import_module
        .declarations
        .iter()
        .find(|declaration| declaration.name == def.name)?;
    let body_start = declaration.body.as_ref().map(|body| body.start)?;
    let signature = import_module
        .source
        .get(declaration.range.start..body_start)?
        .trim()
        .to_owned();
    Some(format!("fn {}", signature))
}

pub(super) fn kind_label(kind: ae_resolve::DefKind) -> &'static str {
    match kind {
        ae_resolve::DefKind::Function => "fn",
        ae_resolve::DefKind::Struct => "struct",
        ae_resolve::DefKind::Enum => "enum",
        ae_resolve::DefKind::Variant => "variant",
        ae_resolve::DefKind::Trait => "trait",
        ae_resolve::DefKind::Impl => "impl",
        ae_resolve::DefKind::Parameter => "parameter",
        ae_resolve::DefKind::ClosureParameter => "closure parameter",
        ae_resolve::DefKind::Binding => "let",
        ae_resolve::DefKind::ForBinding => "for binding",
        ae_resolve::DefKind::PatternBinding => "pattern binding",
    }
}

pub(super) fn extract_ident_at(text: &str, offset: usize) -> Option<&str> {
    if text.is_empty() {
        return None;
    }
    let offset = offset.min(text.len());
    let bytes = text.as_bytes();

    let mut start = offset;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }

    let mut end = offset;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }

    if start == end {
        None
    } else {
        Some(&text[start..end])
    }
}

pub(super) fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_') && chars.all(|c| c.is_alphanumeric() || c == '_')
}
