//! LSP signature help (`textDocument/signatureHelp`) and code actions
//! (`textDocument/codeAction`).

use std::collections::BTreeMap;

use ae_syntax::declaration::{Declaration, DeclarationKind, recover_declarations};

use crate::complete::AE_KEYWORDS;
use crate::json::JsonValue;
use crate::lifecycle::formatting_edits_json;
use crate::nav::{
    format_fn_signature, format_params, format_single_param, is_ident_continue, is_ident_start,
    shift_range, slice_trimmed,
};
use crate::position::{LineIndex, Position};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallQualifier<'a> {
    Free,
    Method,
    Path(Option<&'a str>),
}

#[derive(Debug, Clone)]
struct EnclosingCall<'a> {
    callee: &'a str,
    qualifier: CallQualifier<'a>,
    commas: usize,
}

#[derive(Debug, Clone)]
struct CallableSignature {
    name: String,
    parent_name: Option<String>,
    priority: u8,
    label: String,
    params: Vec<(String, bool)>,
}

/// Compute an LSP `SignatureHelp` JSON object at `position` in `text`, or
/// `JsonValue::Null` when the cursor is not inside a known call expression.
#[must_use]
pub fn signature_help_at_position(
    text: &str,
    line_index: &LineIndex,
    declarations: &[Declaration],
    position: Position,
) -> JsonValue {
    let offset = line_index.position_to_offset(text, position);
    let Some(call) = find_enclosing_call(text, offset) else {
        return JsonValue::Null;
    };

    let callables = collect_callable_signatures(text, declarations);
    let Some(sig) = resolve_callable(&callables, &call) else {
        return JsonValue::Null;
    };

    let skip_self = matches!(call.qualifier, CallQualifier::Method)
        && sig.params.first().is_some_and(|(_, is_self)| *is_self);
    let params_json: Vec<JsonValue> = sig
        .params
        .iter()
        .skip(usize::from(skip_self))
        .map(|(label, _)| {
            let mut param_obj = BTreeMap::new();
            param_obj.insert("label".to_owned(), JsonValue::String(label.clone()));
            JsonValue::Object(param_obj)
        })
        .collect();

    let mut sig_obj = BTreeMap::new();
    sig_obj.insert("label".to_owned(), JsonValue::String(sig.label.clone()));
    sig_obj.insert("parameters".to_owned(), JsonValue::Array(params_json));

    let active_param = u32::try_from(call.commas).unwrap_or(u32::MAX);
    let mut help = BTreeMap::new();
    help.insert(
        "signatures".to_owned(),
        JsonValue::Array(vec![JsonValue::Object(sig_obj)]),
    );
    help.insert("activeSignature".to_owned(), JsonValue::Number(0.0));
    help.insert(
        "activeParameter".to_owned(),
        JsonValue::Number(f64::from(active_param)),
    );
    JsonValue::Object(help)
}

/// Compute LSP `CodeAction[]` JSON for `uri` and `text`.
///
/// Offers a `"Format document"` (`source.formatDocument`) action with a
/// `WorkspaceEdit` whenever `format_document_text` produces edits, or `[]`
/// when the document is already clean.
#[must_use]
pub fn code_actions_for_document(uri: &str, text: &str, line_index: &LineIndex) -> JsonValue {
    let edits = formatting_edits_json(text, line_index);
    if edits.as_array().is_none_or(<[JsonValue]>::is_empty) {
        return JsonValue::Array(Vec::new());
    }

    let mut changes = BTreeMap::new();
    changes.insert(uri.to_owned(), edits);

    let mut workspace_edit = BTreeMap::new();
    workspace_edit.insert("changes".to_owned(), JsonValue::Object(changes));

    let mut action = BTreeMap::new();
    action.insert(
        "title".to_owned(),
        JsonValue::String("Format document".to_owned()),
    );
    action.insert(
        "kind".to_owned(),
        JsonValue::String("source.formatDocument".to_owned()),
    );
    action.insert("edit".to_owned(), JsonValue::Object(workspace_edit));

    JsonValue::Array(vec![JsonValue::Object(action)])
}

#[derive(Debug, Clone, Copy)]
struct DelimiterFrame {
    kind: char,
    byte_pos: usize,
    commas: usize,
}

fn find_enclosing_call(text: &str, offset: usize) -> Option<EnclosingCall<'_>> {
    let end = text.floor_char_boundary(offset.min(text.len()));
    let prefix = &text[..end];

    let mut stack: Vec<DelimiterFrame> = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    let mut in_line_comment = false;
    let mut in_block_comment = false;

    let mut iter = prefix.char_indices().peekable();
    while let Some((idx, ch)) = iter.next() {
        if in_line_comment {
            if ch == '\n' {
                in_line_comment = false;
            }
            continue;
        }
        if in_block_comment {
            if ch == '*' && iter.peek().is_some_and(|(_, next)| *next == '/') {
                iter.next();
                in_block_comment = false;
            }
            continue;
        }
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }

        match ch {
            '/' if iter.peek().is_some_and(|(_, next)| *next == '/') => {
                iter.next();
                in_line_comment = true;
            }
            '/' if iter.peek().is_some_and(|(_, next)| *next == '*') => {
                iter.next();
                in_block_comment = true;
            }
            '"' => in_string = true,
            '(' | '[' | '{' => stack.push(DelimiterFrame {
                kind: ch,
                byte_pos: idx,
                commas: 0,
            }),
            ')' | ']' | '}' => {
                let expected = match ch {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if let Some(pos) = stack.iter().rposition(|frame| frame.kind == expected) {
                    stack.truncate(pos);
                }
            }
            ',' => {
                if let Some(top) = stack.last_mut() {
                    top.commas += 1;
                }
            }
            _ => {}
        }
    }

    let frame = stack.iter().rev().find(|frame| frame.kind == '(')?;
    let before_paren = text[..frame.byte_pos].trim_end();
    let (callee, ident_start) = trailing_ident_with_start(before_paren)?;
    if AE_KEYWORDS.contains(&callee) {
        return None;
    }

    let before_callee = before_paren[..ident_start].trim_end();
    if trailing_ident_with_start(before_callee).is_some_and(|(kw, _)| kw == "fn") {
        return None;
    }

    let qualifier = if let Some(path_prefix) = before_callee.strip_suffix("::") {
        CallQualifier::Path(trailing_ident_with_start(path_prefix.trim_end()).map(|(q, _)| q))
    } else if before_callee.ends_with('.') {
        CallQualifier::Method
    } else {
        CallQualifier::Free
    };

    Some(EnclosingCall {
        callee,
        qualifier,
        commas: frame.commas,
    })
}

fn trailing_ident_with_start(s: &str) -> Option<(&str, usize)> {
    let mut start = s.len();
    for (idx, ch) in s.char_indices().rev() {
        if is_ident_continue(ch) {
            start = idx;
        } else {
            break;
        }
    }
    let ident = &s[start..];
    let first = ident.chars().next()?;
    is_ident_start(first).then_some((ident, start))
}

fn collect_callable_signatures(text: &str, declarations: &[Declaration]) -> Vec<CallableSignature> {
    let mut out = Vec::new();
    for decl in declarations {
        collect_callable_decl(text, decl, 0, None, &mut out);
    }
    out
}

fn collect_callable_decl(
    text: &str,
    decl: &Declaration,
    base_offset: usize,
    parent_impl_name: Option<&str>,
    out: &mut Vec<CallableSignature>,
) {
    match &decl.kind {
        DeclarationKind::Function {
            parameters,
            returns,
            unsafe_fn,
            abi,
        } => {
            let label = format_fn_signature(
                text,
                base_offset,
                decl,
                parameters,
                returns.as_ref(),
                *unsafe_fn,
                abi.as_deref(),
            );
            let params = parameters
                .iter()
                .map(|p| (format_single_param(text, base_offset, p), p.name == "self"))
                .collect();
            let priority = if parent_impl_name.is_some() { 1 } else { 0 };
            out.push(CallableSignature {
                name: decl.name.clone(),
                parent_name: parent_impl_name.map(str::to_owned),
                priority,
                label,
                params,
            });
        }
        DeclarationKind::Trait { methods } => {
            for method in methods {
                let mut params_str = String::new();
                format_params(text, base_offset, &method.parameters, &mut params_str);
                let ret_bytes = shift_range(&method.returns, base_offset, text.len());
                let ret_str = slice_trimmed(text, ret_bytes).unwrap_or("");
                let ret_part = if ret_str.is_empty() {
                    String::new()
                } else {
                    format!(" -> {ret_str}")
                };
                let label = format!("fn {}({params_str}){ret_part}", method.name);
                let params = method
                    .parameters
                    .iter()
                    .map(|p| (format_single_param(text, base_offset, p), p.name == "self"))
                    .collect();
                out.push(CallableSignature {
                    name: method.name.clone(),
                    parent_name: Some(decl.name.clone()),
                    priority: 2,
                    label,
                    params,
                });
            }
        }
        DeclarationKind::Impl { target } => {
            if let Some(body) = decl.body.as_ref() {
                let body_bytes = shift_range(body, base_offset, text.len());
                if body_bytes.end > body_bytes.start.saturating_add(2) {
                    let inner_start = body_bytes.start + 1;
                    let inner_end = body_bytes.end - 1;
                    if text.is_char_boundary(inner_start) && text.is_char_boundary(inner_end) {
                        let impl_parent = target
                            .as_ref()
                            .and_then(|t| {
                                slice_trimmed(text, shift_range(t, base_offset, text.len()))
                            })
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&decl.name);
                        let recovered = recover_declarations("", &text[inner_start..inner_end]);
                        for method_decl in &recovered.declarations {
                            collect_callable_decl(
                                text,
                                method_decl,
                                inner_start,
                                Some(impl_parent),
                                out,
                            );
                        }
                    }
                }
            }
        }
        DeclarationKind::Struct { .. } | DeclarationKind::Enum { .. } => {}
    }
}

fn resolve_callable<'a>(
    callables: &'a [CallableSignature],
    call: &EnclosingCall<'_>,
) -> Option<&'a CallableSignature> {
    match call.qualifier {
        CallQualifier::Path(Some(parent)) => {
            if let Some(found) = callables
                .iter()
                .filter(|c| c.name == call.callee && c.parent_name.as_deref() == Some(parent))
                .min_by_key(|c| c.priority)
            {
                return Some(found);
            }
        }
        CallQualifier::Method => {
            if let Some(found) = callables
                .iter()
                .filter(|c| c.name == call.callee && c.parent_name.is_some())
                .min_by_key(|c| c.priority)
            {
                return Some(found);
            }
        }
        CallQualifier::Free | CallQualifier::Path(None) => {}
    }

    callables
        .iter()
        .filter(|c| c.name == call.callee)
        .min_by_key(|c| c.priority)
}
