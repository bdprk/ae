//! LSP navigation (`textDocument/hover` and `textDocument/definition`)
//! over parsed AE declarations and UTF-16 document positions.

use std::collections::BTreeMap;

use ae_syntax::declaration::{
    Declaration, DeclarationKind, TypeParameter, TypedName, recover_declarations,
};

use crate::json::JsonValue;
use crate::position::{LineIndex, Position, Range};
use crate::symbols::LspSymbolKind;

#[derive(Debug, Clone)]
pub(crate) struct NavSymbol {
    pub(crate) name: String,
    pub(crate) parent_name: Option<String>,
    pub(crate) kind: LspSymbolKind,
    priority: u8,
    pub(crate) selection_range: Range,
    pub(crate) selection_bytes: std::ops::Range<usize>,
    hover_markdown: String,
}

/// Compute an LSP `Hover` JSON object at `position` in `text`, or `JsonValue::Null`.
#[must_use]
pub fn hover_at_position(
    text: &str,
    line_index: &LineIndex,
    declarations: &[Declaration],
    position: Position,
) -> JsonValue {
    let Some((ident, ident_bytes, ident_range)) = extract_identifier_at(text, line_index, position)
    else {
        return JsonValue::Null;
    };

    let symbols = collect_nav_symbols(text, line_index, declarations);
    let Some(symbol) = resolve_symbol(&symbols, text, ident, &ident_bytes) else {
        return JsonValue::Null;
    };

    let mut contents = BTreeMap::new();
    contents.insert("kind".to_owned(), JsonValue::String("markdown".to_owned()));
    contents.insert(
        "value".to_owned(),
        JsonValue::String(symbol.hover_markdown.clone()),
    );

    let mut hover = BTreeMap::new();
    hover.insert("contents".to_owned(), JsonValue::Object(contents));
    hover.insert("range".to_owned(), ident_range.to_json());
    JsonValue::Object(hover)
}

/// Compute an LSP `Location` JSON object at `position` in `text`, or `JsonValue::Null`.
#[must_use]
pub fn definition_at_position(
    uri: &str,
    text: &str,
    line_index: &LineIndex,
    declarations: &[Declaration],
    position: Position,
) -> JsonValue {
    let Some((ident, ident_bytes, _ident_range)) =
        extract_identifier_at(text, line_index, position)
    else {
        return JsonValue::Null;
    };

    let symbols = collect_nav_symbols(text, line_index, declarations);
    let Some(symbol) = resolve_symbol(&symbols, text, ident, &ident_bytes) else {
        return JsonValue::Null;
    };

    let mut loc = BTreeMap::new();
    loc.insert("uri".to_owned(), JsonValue::String(uri.to_owned()));
    loc.insert("range".to_owned(), symbol.selection_range.to_json());
    JsonValue::Object(loc)
}

/// Extract the identifier token under a UTF-16 `position`, returning `(name, byte_range, lsp_range)`.
#[must_use]
pub fn extract_identifier_at<'a>(
    text: &'a str,
    line_index: &LineIndex,
    position: Position,
) -> Option<(&'a str, std::ops::Range<usize>, Range)> {
    let offset = line_index.position_to_offset(text, position);
    if offset >= text.len() {
        return None;
    }

    let ch = text[offset..].chars().next()?;
    if !is_ident_continue(ch) {
        return None;
    }

    let mut start = offset;
    for (idx, prev) in text[..offset].char_indices().rev() {
        if is_ident_continue(prev) {
            start = idx;
        } else {
            break;
        }
    }

    let mut end = offset;
    for (idx, next) in text[offset..].char_indices() {
        if is_ident_continue(next) {
            end = offset + idx + next.len_utf8();
        } else {
            break;
        }
    }

    let ident = &text[start..end];
    let first = ident.chars().next()?;
    if !is_ident_start(first) {
        return None;
    }

    let range = line_index.offsets_to_range(text, start..end);
    Some((ident, start..end, range))
}

pub(crate) fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_alphabetic()
}

pub(crate) fn is_ident_continue(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

pub(crate) fn resolve_symbol<'a>(
    symbols: &'a [NavSymbol],
    text: &str,
    ident: &str,
    ident_bytes: &std::ops::Range<usize>,
) -> Option<&'a NavSymbol> {
    // 1. Exact cursor-on-definition match (excluding `impl` headers, whose name is a type/trait ref).
    if let Some(exact) = symbols.iter().find(|sym| {
        sym.kind != LspSymbolKind::Impl
            && sym.name == ident
            && ident_bytes.start >= sym.selection_bytes.start
            && ident_bytes.end <= sym.selection_bytes.end
    }) {
        return Some(exact);
    }

    // 2. Context-aware disambiguation for `Type::Variant` or `expr.member`.
    let before = text[..ident_bytes.start].trim_end();
    if let Some(prefix) = before.strip_suffix("::") {
        if let Some(q) = trailing_ident(prefix)
            && let Some(found) = symbols.iter().find(|sym| {
                sym.name == ident && sym.parent_name.as_deref() == Some(q)
            })
        {
            return Some(found);
        }
    } else if before.ends_with('.')
        && let Some(found) = symbols
            .iter()
            .filter(|sym| {
                sym.name == ident
                    && matches!(sym.kind, LspSymbolKind::Method | LspSymbolKind::Field)
            })
            .min_by_key(|sym| sym.priority)
    {
        return Some(found);
    }

    // 3. General lookup: prefer top-level declarations & concrete methods over trait methods/fields/variants/impls.
    symbols
        .iter()
        .filter(|s| s.name == ident)
        .min_by_key(|s| s.priority)
}

fn trailing_ident(s: &str) -> Option<&str> {
    let trimmed = s.trim_end();
    let mut start = trimmed.len();
    for (idx, ch) in trimmed.char_indices().rev() {
        if is_ident_continue(ch) {
            start = idx;
        } else {
            break;
        }
    }
    let ident = &trimmed[start..];
    let first = ident.chars().next()?;
    is_ident_start(first).then_some(ident)
}

pub(crate) fn collect_nav_symbols(
    text: &str,
    line_index: &LineIndex,
    declarations: &[Declaration],
) -> Vec<NavSymbol> {
    let mut out = Vec::new();
    for decl in declarations {
        collect_declaration(text, line_index, decl, 0, None, &mut out);
    }
    out
}

fn collect_declaration(
    text: &str,
    line_index: &LineIndex,
    decl: &Declaration,
    base_offset: usize,
    parent_impl_name: Option<&str>,
    out: &mut Vec<NavSymbol>,
) {
    let full_bytes = shift_range(&decl.range, base_offset, text.len());
    let body_bytes = decl
        .body
        .as_ref()
        .map(|b| shift_range(b, base_offset, text.len()));
    let header_end = body_bytes
        .as_ref()
        .map_or(full_bytes.end, |b| b.start)
        .min(full_bytes.end);
    let header_start = full_bytes.start.min(header_end);
    let sel_bytes = find_subslice_bytes(text, header_start..header_end, &decl.name, full_bytes.clone());
    let sel_range = line_index.offsets_to_range(text, sel_bytes.clone());

    let (kind, hover_markdown) = match &decl.kind {
        DeclarationKind::Function {
            parameters,
            returns,
            unsafe_fn,
            abi,
        } => {
            let sig = format_fn_signature(
                text,
                base_offset,
                decl,
                parameters,
                returns.as_ref(),
                *unsafe_fn,
                abi.as_deref(),
            );
            let sym_kind = if parent_impl_name.is_some() {
                LspSymbolKind::Method
            } else {
                LspSymbolKind::Function
            };
            let md = if let Some(parent) = parent_impl_name {
                format!("```ae\n{sig}\n```\n*(method on `{parent}`)*")
            } else {
                format!("```ae\n{sig}\n```")
            };
            (sym_kind, md)
        }
        DeclarationKind::Struct { .. } => {
            let sig = format_type_header("struct", decl);
            (LspSymbolKind::Struct, format!("```ae\n{sig}\n```"))
        }
        DeclarationKind::Enum { .. } => {
            let sig = format_type_header("enum", decl);
            (LspSymbolKind::Enum, format!("```ae\n{sig}\n```"))
        }
        DeclarationKind::Trait { .. } => {
            let sig = format_type_header("trait", decl);
            (LspSymbolKind::Trait, format!("```ae\n{sig}\n```"))
        }
        DeclarationKind::Impl { target } => {
            let sig = format_impl_header(text, decl, target.as_ref(), base_offset);
            (LspSymbolKind::Impl, format!("```ae\n{sig}\n```"))
        }
    };

    let priority = match kind {
        LspSymbolKind::Function
        | LspSymbolKind::Struct
        | LspSymbolKind::Enum
        | LspSymbolKind::Trait => 0,
        LspSymbolKind::Method => 1,
        LspSymbolKind::Field | LspSymbolKind::EnumMember => 3,
        LspSymbolKind::Impl => 4,
    };

    out.push(NavSymbol {
        name: decl.name.clone(),
        parent_name: parent_impl_name.map(str::to_owned),
        kind,
        priority,
        selection_range: sel_range,
        selection_bytes: sel_bytes,
        hover_markdown,
    });

    match &decl.kind {
        DeclarationKind::Struct { fields } => {
            for field in fields {
                let f_bytes = shift_range(&field.name_range, base_offset, text.len());
                let f_range = line_index.offsets_to_range(text, f_bytes.clone());
                let ty_bytes = shift_range(&field.ty, base_offset, text.len());
                let ty_str = slice_trimmed(text, ty_bytes).unwrap_or("_");
                let md = format!(
                    "```ae\n{}.{}: {ty_str}\n```\n*(struct field)*",
                    decl.name, field.name
                );
                out.push(NavSymbol {
                    name: field.name.clone(),
                    parent_name: Some(decl.name.clone()),
                    kind: LspSymbolKind::Field,
                    priority: 3,
                    selection_range: f_range,
                    selection_bytes: f_bytes,
                    hover_markdown: md,
                });
            }
        }
        DeclarationKind::Enum { variants } => {
            for variant in variants {
                let v_bytes = shift_range(&variant.range, base_offset, text.len());
                let v_sel_bytes =
                    find_subslice_bytes(text, v_bytes.clone(), &variant.name, v_bytes.clone());
                let v_sel_range = line_index.offsets_to_range(text, v_sel_bytes.clone());
                let payload_str = variant
                    .payload
                    .iter()
                    .filter_map(|r| slice_trimmed(text, shift_range(r, base_offset, text.len())))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sig = if payload_str.is_empty() {
                    format!("{}::{}", decl.name, variant.name)
                } else {
                    format!("{}::{}({payload_str})", decl.name, variant.name)
                };
                out.push(NavSymbol {
                    name: variant.name.clone(),
                    parent_name: Some(decl.name.clone()),
                    kind: LspSymbolKind::EnumMember,
                    priority: 3,
                    selection_range: v_sel_range,
                    selection_bytes: v_sel_bytes,
                    hover_markdown: format!("```ae\n{sig}\n```\n*(enum variant)*"),
                });
            }
        }
        DeclarationKind::Trait { methods } => {
            for method in methods {
                let m_bytes = shift_range(&method.name_range, base_offset, text.len());
                let m_range = line_index.offsets_to_range(text, m_bytes.clone());
                let mut params = String::new();
                format_params(text, base_offset, &method.parameters, &mut params);
                let ret_bytes = shift_range(&method.returns, base_offset, text.len());
                let ret_str = slice_trimmed(text, ret_bytes).unwrap_or("");
                let ret_part = if ret_str.is_empty() {
                    String::new()
                } else {
                    format!(" -> {ret_str}")
                };
                let md = format!(
                    "```ae\nfn {}({params}){ret_part}\n```\n*(trait method on `{}`)*",
                    method.name, decl.name
                );
                out.push(NavSymbol {
                    name: method.name.clone(),
                    parent_name: Some(decl.name.clone()),
                    kind: LspSymbolKind::Method,
                    priority: 2,
                    selection_range: m_range,
                    selection_bytes: m_bytes,
                    hover_markdown: md,
                });
            }
        }
        DeclarationKind::Impl { target } => {
            if let Some(body) = body_bytes
                && body.end > body.start.saturating_add(2)
            {
                let inner_start = body.start + 1;
                let inner_end = body.end - 1;
                if text.is_char_boundary(inner_start) && text.is_char_boundary(inner_end) {
                    let impl_parent = target
                        .as_ref()
                        .and_then(|t| slice_trimmed(text, shift_range(t, base_offset, text.len())))
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&decl.name);
                    let recovered =
                        recover_declarations("", &text[inner_start..inner_end]);
                    for method_decl in &recovered.declarations {
                        collect_declaration(
                            text,
                            line_index,
                            method_decl,
                            inner_start,
                            Some(impl_parent),
                            out,
                        );
                    }
                }
            }
        }
        DeclarationKind::Function { .. } => {}
    }
}

pub(crate) fn format_fn_signature(
    text: &str,
    base_offset: usize,
    decl: &Declaration,
    parameters: &[TypedName],
    returns: Option<&std::ops::Range<usize>>,
    unsafe_fn: bool,
    abi: Option<&str>,
) -> String {
    let mut sig = String::new();
    if decl.public {
        sig.push_str("pub ");
    }
    if unsafe_fn {
        sig.push_str("unsafe ");
    }
    if let Some(abi) = abi {
        sig.push_str("extern \"");
        sig.push_str(abi);
        sig.push_str("\" ");
    }
    sig.push_str("fn ");
    sig.push_str(&decl.name);
    format_type_params(&decl.type_parameters, &mut sig);
    sig.push('(');
    format_params(text, base_offset, parameters, &mut sig);
    sig.push(')');
    if let Some(ret) = returns {
        let ret_bytes = shift_range(ret, base_offset, text.len());
        if let Some(ret_str) = slice_trimmed(text, ret_bytes)
            && !ret_str.is_empty()
        {
            sig.push_str(" -> ");
            sig.push_str(ret_str);
        }
    }
    sig
}

fn format_type_header(keyword: &str, decl: &Declaration) -> String {
    let mut sig = String::new();
    if decl.public {
        sig.push_str("pub ");
    }
    sig.push_str(keyword);
    sig.push(' ');
    sig.push_str(&decl.name);
    format_type_params(&decl.type_parameters, &mut sig);
    sig
}

fn format_impl_header(
    text: &str,
    decl: &Declaration,
    target: Option<&std::ops::Range<usize>>,
    base_offset: usize,
) -> String {
    let mut sig = String::from("impl");
    format_type_params(&decl.type_parameters, &mut sig);
    sig.push(' ');
    sig.push_str(&decl.name);
    if let Some(target_range) = target {
        let t_bytes = shift_range(target_range, base_offset, text.len());
        if let Some(t_str) = slice_trimmed(text, t_bytes)
            && !t_str.is_empty()
        {
            sig.push_str(" for ");
            sig.push_str(t_str);
        }
    }
    sig
}

fn format_type_params(params: &[TypeParameter], out: &mut String) {
    if params.is_empty() {
        return;
    }
    out.push('<');
    for (idx, tp) in params.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&tp.name);
        if !tp.bounds.is_empty() {
            out.push_str(": ");
            out.push_str(&tp.bounds.join(" + "));
        }
    }
    out.push('>');
}

pub(crate) fn format_params(
    text: &str,
    base_offset: usize,
    params: &[TypedName],
    out: &mut String,
) {
    for (idx, param) in params.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format_single_param(text, base_offset, param));
    }
}

pub(crate) fn format_single_param(text: &str, base_offset: usize, param: &TypedName) -> String {
    let mut out = String::new();
    let ty_bytes = shift_range(&param.ty, base_offset, text.len());
    let ty_str = slice_trimmed(text, ty_bytes).unwrap_or("");
    if ty_str.is_empty() {
        if param.mutable && param.name != "self" {
            out.push_str("mut ");
        }
        out.push_str(&param.name);
    } else {
        if param.mutable {
            out.push_str("mut ");
        }
        out.push_str(&param.name);
        out.push_str(": ");
        out.push_str(ty_str);
    }
    out
}

pub(crate) fn shift_range(
    range: &std::ops::Range<usize>,
    offset: usize,
    max_len: usize,
) -> std::ops::Range<usize> {
    let start = range.start.saturating_add(offset).min(max_len);
    let end = range.end.saturating_add(offset).min(max_len).max(start);
    start..end
}

pub(crate) fn slice_trimmed(text: &str, range: std::ops::Range<usize>) -> Option<&str> {
    let start = text.floor_char_boundary(range.start.min(text.len()));
    let end = text.floor_char_boundary(range.end.min(text.len())).max(start);
    Some(text[start..end].trim())
}

fn find_subslice_bytes(
    text: &str,
    search_bytes: std::ops::Range<usize>,
    needle: &str,
    fallback: std::ops::Range<usize>,
) -> std::ops::Range<usize> {
    if needle.is_empty() {
        return fallback;
    }
    let start = text.floor_char_boundary(search_bytes.start.min(text.len()));
    let end = text.floor_char_boundary(search_bytes.end.min(text.len())).max(start);
    let slice = &text[start..end];

    let mut offset = 0;
    while let Some(rel) = slice[offset..].find(needle) {
        let abs_start = start + offset + rel;
        let abs_end = abs_start + needle.len();
        let left_ok = abs_start == start
            || !slice[..offset + rel]
                .chars()
                .next_back()
                .is_some_and(is_ident_continue);
        let right_ok = abs_end == end
            || !slice[offset + rel + needle.len()..]
                .chars()
                .next()
                .is_some_and(is_ident_continue);
        if left_ok && right_ok {
            return abs_start..abs_end;
        }
        offset += rel + needle.len();
    }
    fallback
}
