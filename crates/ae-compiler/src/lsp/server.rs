//! LSP server wiring: request and notification dispatch, plus the JSON-RPC
//! response builders.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{Document, JsonValue, Location, Position, Range};

pub struct LspServer {
    pub(super) documents: HashMap<String, Document>,
    cancelled_requests: HashSet<i64>,
}

impl Default for LspServer {
    fn default() -> Self {
        Self::new()
    }
}

impl LspServer {
    pub fn new() -> Self {
        Self {
            documents: HashMap::new(),
            cancelled_requests: HashSet::new(),
        }
    }

    pub fn handle_message(&mut self, raw: &str) -> Vec<String> {
        let Some(json) = JsonValue::parse(raw) else {
            return vec![Self::make_error_response(None, -32700, "Parse error")];
        };

        let method = json.get("method").and_then(|m| m.as_str());
        let id = json.get("id").and_then(|v| v.as_i64());

        if let Some(method) = method {
            if let Some(id) = id {
                if self.cancelled_requests.remove(&id) {
                    return vec![Self::make_error_response(Some(id), -32800, "Request cancelled")];
                }
                vec![self.dispatch_request(id, method, json.get("params"))]
            } else {
                self.dispatch_notification(method, json.get("params"))
            }
        } else {
            Vec::new()
        }
    }

    fn dispatch_request(&mut self, id: i64, method: &str, params: Option<&JsonValue>) -> String {
        match method {
            "initialize" => {
                let mut caps = BTreeMap::new();
                caps.insert("textDocumentSync".to_owned(), JsonValue::Number(1.0));
                caps.insert("positionEncoding".to_owned(), JsonValue::String("utf-16".to_owned()));
                caps.insert("hoverProvider".to_owned(), JsonValue::Bool(true));
                caps.insert("definitionProvider".to_owned(), JsonValue::Bool(true));

                let mut comp = BTreeMap::new();
                let triggers = vec![JsonValue::String(".".to_owned()), JsonValue::String(":".to_owned())];
                comp.insert("triggerCharacters".to_owned(), JsonValue::Array(triggers));
                caps.insert("completionProvider".to_owned(), JsonValue::Object(comp));
                caps.insert("renameProvider".to_owned(), JsonValue::Bool(true));
                caps.insert("documentSymbolProvider".to_owned(), JsonValue::Bool(true));
                caps.insert("documentFormattingProvider".to_owned(), JsonValue::Bool(true));
                caps.insert("signatureHelpProvider".to_owned(), JsonValue::Bool(true));
                caps.insert("foldingRangeProvider".to_owned(), JsonValue::Bool(true));
                caps.insert("codeActionProvider".to_owned(), JsonValue::Bool(true));
                caps.insert("inlayHintProvider".to_owned(), JsonValue::Bool(true));
                let token_types = ["variable", "parameter", "function", "struct", "enum", "property"];
                caps.insert("documentHighlightProvider".to_owned(), JsonValue::Bool(true));
                caps.insert("selectionRangeProvider".to_owned(), JsonValue::Bool(true));
                caps.insert("semanticTokensProvider".to_owned(), {
                    let mut legend = BTreeMap::new();
                    legend.insert("tokenTypes".to_owned(), JsonValue::Array(
                        token_types.iter().map(|t| JsonValue::String((*t).to_owned())).collect()));
                    legend.insert("tokenModifiers".to_owned(), JsonValue::Array(Vec::new()));
                    let mut provider = BTreeMap::new();
                    provider.insert("legend".to_owned(), JsonValue::Object(legend));
                    provider.insert("full".to_owned(), JsonValue::Bool(true));
                    JsonValue::Object(provider)
                });

                let mut res = BTreeMap::new();
                res.insert("capabilities".to_owned(), JsonValue::Object(caps));
                Self::make_response(id, JsonValue::Object(res))
            }
            "shutdown" => Self::make_response(id, JsonValue::Null),
            "textDocument/hover" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Null);
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                let line = params.get("position").and_then(|p| p.get("line")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let character = params.get("position").and_then(|p| p.get("character")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let hover_info = self.hover(uri, Position { line, character });
                match hover_info {
                    Some(info) => {
                        let mut contents = BTreeMap::new();
                        contents.insert("kind".to_owned(), JsonValue::String("markdown".to_owned()));
                        contents.insert("value".to_owned(), JsonValue::String(info));
                        let mut res = BTreeMap::new();
                        res.insert("contents".to_owned(), JsonValue::Object(contents));
                        Self::make_response(id, JsonValue::Object(res))
                    }
                    None => Self::make_response(id, JsonValue::Null),
                }
            }
            "textDocument/documentSymbol" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Null);
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("").to_owned();
                let symbols = self.document_symbols(&uri);
                let items: Vec<JsonValue> = symbols.into_iter().map(|(name, kind, range)| {
                    let mut location = BTreeMap::new();
                    location.insert("uri".to_owned(), JsonValue::String(uri.clone()));
                    location.insert("range".to_owned(), Self::range_to_json(&range));
                    let mut symbol = BTreeMap::new();
                    symbol.insert("name".to_owned(), JsonValue::String(name));
                    symbol.insert("kind".to_owned(), JsonValue::Number(kind as f64));
                    symbol.insert("location".to_owned(), JsonValue::Object(location));
                    JsonValue::Object(symbol)
                }).collect();
                Self::make_response(id, JsonValue::Array(items))
            }
            // The formatter is the one `ae fmt` writes: one whole-document
            // edit when the text would change, an empty list otherwise. A
            // lexically unformattable document answers null (the client keeps
            // the text and the diagnostics already explain why).
            "textDocument/formatting" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Array(Vec::new()));
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                let Some(doc) = self.documents.get(uri) else {
                    return Self::make_response(id, JsonValue::Array(Vec::new()));
                };
                let Ok(formatted) = crate::fmt::format_source(&doc.text) else {
                    return Self::make_response(id, JsonValue::Null);
                };
                if formatted == doc.text {
                    return Self::make_response(id, JsonValue::Array(Vec::new()));
                }
                // LSP positions are UTF-16 units; the last line's length is
                // its text measured on that scale.
                let last_line = doc.text.bytes().filter(|b| *b == b'\n').count() as u32;
                let last_start = doc.text.rfind('\n').map(|i| i + 1).unwrap_or(0);
                let last_length: usize = doc.text[last_start..].chars().map(|c| c.len_utf16()).sum();
                let range = Range {
                    start: Position { line: 0, character: 0 },
                    end: Position { line: last_line, character: last_length as u32 },
                };
                let mut edit = BTreeMap::new();
                edit.insert("range".to_owned(), Self::range_to_json(&range));
                edit.insert("newText".to_owned(), JsonValue::String(formatted));
                Self::make_response(id, JsonValue::Array(vec![JsonValue::Object(edit)]))
            }
            "textDocument/references" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Null);
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("").to_owned();
                let line = params.get("position").and_then(|p| p.get("line")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let character = params.get("position").and_then(|p| p.get("character")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let include_declaration = matches!(
                    params.get("context").and_then(|c| c.get("includeDeclaration")),
                    Some(JsonValue::Bool(true)) | None
                );
                let refs = self.references(&uri, Position { line, character }, include_declaration);
                let items: Vec<JsonValue> = refs.into_iter().map(|location| {
                    let mut map = BTreeMap::new();
                    map.insert("uri".to_owned(), JsonValue::String(location.uri));
                    map.insert("range".to_owned(), Self::range_to_json(&location.range));
                    JsonValue::Object(map)
                }).collect();
                Self::make_response(id, JsonValue::Array(items))
            }
            "workspace/symbol" => {
                let query = params.and_then(|p| p.get("query")).and_then(|q| q.as_str()).unwrap_or("").to_lowercase();
                let items: Vec<JsonValue> = self.workspace_symbols(&query).into_iter().map(|(uri, name, kind, range)| {
                    let mut location = BTreeMap::new();
                    location.insert("uri".to_owned(), JsonValue::String(uri));
                    location.insert("range".to_owned(), Self::range_to_json(&range));
                    let mut symbol = BTreeMap::new();
                    symbol.insert("name".to_owned(), JsonValue::String(name));
                    symbol.insert("kind".to_owned(), JsonValue::Number(kind as f64));
                    symbol.insert("location".to_owned(), JsonValue::Object(location));
                    JsonValue::Object(symbol)
                }).collect();
                Self::make_response(id, JsonValue::Array(items))
            }
            "textDocument/signatureHelp" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Null);
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                let line = params.get("position").and_then(|p| p.get("line")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let character = params.get("position").and_then(|p| p.get("character")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                match self.signature_help(uri, Position { line, character }) {
                    Some(signature) => Self::make_response(id, signature),
                    None => Self::make_response(id, JsonValue::Null),
                }
            }
            "textDocument/selectionRange" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Null);
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                let positions: Vec<Position> = params.get("positions").and_then(|p| p.as_array()).unwrap_or(&[])
                    .iter().filter_map(|p| Some(Position {
                        line: p.get("line")?.as_i64()? as u32,
                        character: p.get("character")?.as_i64()? as u32,
                    })).collect();
                let ranges: Vec<JsonValue> = self.selection_ranges(uri, &positions).into_iter().map(|chain| {
                    // Chain outermost-first so each inner entry can name the
                    // next one as its parent by index.
                    let mut value = JsonValue::Null;
                    for range in chain.into_iter().rev() {
                        let mut entry = BTreeMap::new();
                        entry.insert("range".to_owned(), Self::range_to_json(&range));
                        if !matches!(value, JsonValue::Null) {
                            entry.insert("parent".to_owned(), value);
                        }
                        value = JsonValue::Object(entry);
                    }
                    value
                }).collect();
                Self::make_response(id, JsonValue::Array(ranges))
            }
            "textDocument/documentHighlight" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Null);
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                let line = params.get("position").and_then(|p| p.get("line")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let character = params.get("position").and_then(|p| p.get("character")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let highlights: Vec<JsonValue> = self.document_highlights(uri, Position { line, character })
                    .into_iter().map(|(range, kind)| {
                        let mut map = BTreeMap::new();
                        map.insert("range".to_owned(), Self::range_to_json(&range));
                        map.insert("kind".to_owned(), JsonValue::Number(kind as f64));
                        JsonValue::Object(map)
                    }).collect();
                Self::make_response(id, JsonValue::Array(highlights))
            }
            "textDocument/semanticTokens/full" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Null);
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                let tokens = self.semantic_tokens(uri);
                let mut result = BTreeMap::new();
                result.insert("data".to_owned(), JsonValue::Array(
                    tokens.into_iter().map(|value| JsonValue::Number(value as f64)).collect()));
                Self::make_response(id, JsonValue::Object(result))
            }
            "textDocument/inlayHint" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Null);
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                let hints: Vec<JsonValue> = self.inlay_hints(uri).into_iter().map(|(position, label)| {
                    let mut hint = BTreeMap::new();
                    hint.insert("position".to_owned(), {
                        let mut p = BTreeMap::new();
                        p.insert("line".to_owned(), JsonValue::Number(position.line as f64));
                        p.insert("character".to_owned(), JsonValue::Number(position.character as f64));
                        JsonValue::Object(p)
                    });
                    hint.insert("label".to_owned(), JsonValue::String(label));
                    hint.insert("kind".to_owned(), JsonValue::Number(1.0));
                    JsonValue::Object(hint)
                }).collect();
                Self::make_response(id, JsonValue::Array(hints))
            }
            "textDocument/codeAction" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Null);
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                let fixes = self.quick_fixes(uri);
                let actions: Vec<JsonValue> = fixes.into_iter().map(|(title, diagnostic)| {
                    let mut action = BTreeMap::new();
                    action.insert("title".to_owned(), JsonValue::String(title));
                    action.insert("kind".to_owned(), JsonValue::String("quickfix".to_owned()));
                    let mut diag = BTreeMap::new();
                    diag.insert("range".to_owned(), Self::range_to_json(&diagnostic.range));
                    diag.insert("message".to_owned(), JsonValue::String(diagnostic.message.clone()));
                    if let Some(code) = &diagnostic.code {
                        diag.insert("code".to_owned(), JsonValue::String(code.clone()));
                    }
                    action.insert("diagnostics".to_owned(), JsonValue::Array(vec![JsonValue::Object(diag)]));
                    JsonValue::Object(action)
                }).collect();
                Self::make_response(id, JsonValue::Array(actions))
            }
            "textDocument/foldingRange" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Null);
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                let ranges: Vec<JsonValue> = self.folding_ranges(uri).into_iter().map(|(start, end, kind)| {
                    let mut range = BTreeMap::new();
                    range.insert("startLine".to_owned(), JsonValue::Number(start as f64));
                    range.insert("endLine".to_owned(), JsonValue::Number(end as f64));
                    if !kind.is_empty() {
                        range.insert("kind".to_owned(), JsonValue::String(kind.to_owned()));
                    }
                    JsonValue::Object(range)
                }).collect();
                Self::make_response(id, JsonValue::Array(ranges))
            }
            "textDocument/definition" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Null);
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                let line = params.get("position").and_then(|p| p.get("line")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let character = params.get("position").and_then(|p| p.get("character")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let def = self.definition(uri, Position { line, character });
                match def {
                    Some(loc) => Self::make_response(id, Self::location_to_json(&loc)),
                    None => Self::make_response(id, JsonValue::Null),
                }
            }
            "textDocument/completion" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Array(Vec::new()));
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                let line = params.get("position").and_then(|p| p.get("line")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let character = params.get("position").and_then(|p| p.get("character")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let items = self.completion(uri, Position { line, character });
                let json_items = items
                    .into_iter()
                    .map(|(label, kind, detail)| {
                        let mut m = BTreeMap::new();
                        m.insert("label".to_owned(), JsonValue::String(label));
                        m.insert("kind".to_owned(), JsonValue::Number(kind as f64));
                        if let Some(detail) = detail {
                            m.insert("detail".to_owned(), JsonValue::String(detail));
                        }
                        JsonValue::Object(m)
                    })
                    .collect::<Vec<_>>();
                Self::make_response(id, JsonValue::Array(json_items))
            }
            "textDocument/rename" => {
                let Some(params) = params else {
                    return Self::make_response(id, JsonValue::Null);
                };
                let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                let line = params.get("position").and_then(|p| p.get("line")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let character = params.get("position").and_then(|p| p.get("character")).and_then(|v| v.as_i64()).unwrap_or(0) as u32;
                let new_name = params.get("newName").and_then(|n| n.as_str()).unwrap_or("");
                let edit = self.rename(uri, Position { line, character }, new_name);
                match edit {
                    Some(edit) => Self::make_response(id, edit),
                    None => Self::make_response(id, JsonValue::Null),
                }
            }
            _ => Self::make_error_response(Some(id), -32601, "Method not found"),
        }
    }

    fn dispatch_notification(&mut self, method: &str, params: Option<&JsonValue>) -> Vec<String> {
        match method {
            "textDocument/didOpen" => {
                let Some(params) = params else { return Vec::new(); };
                let doc = params.get("textDocument");
                let uri = doc.and_then(|d| d.get("uri")).and_then(|u| u.as_str()).unwrap_or("").to_owned();
                let version = doc.and_then(|d| d.get("version")).and_then(|v| v.as_i64()).unwrap_or(0);
                let text = doc.and_then(|d| d.get("text")).and_then(|t| t.as_str()).unwrap_or("").to_owned();
                self.documents.insert(uri.clone(), Document::new(uri.clone(), version, text));
                vec![self.publish_diagnostics(&uri)]
            }
            "textDocument/didChange" => {
                let Some(params) = params else { return Vec::new(); };
                let uri = params.get("textDocument").and_then(|d| d.get("uri")).and_then(|u| u.as_str()).unwrap_or("").to_owned();
                let version = params.get("textDocument").and_then(|d| d.get("version")).and_then(|v| v.as_i64()).unwrap_or(0);
                let Some(doc) = self.documents.get_mut(&uri) else { return Vec::new(); };
                if version <= doc.version {
                    return Vec::new();
                }
                let change = params.get("contentChanges").and_then(JsonValue::as_array)
                    .and_then(|changes| changes.last());
                let Some(change) = change.filter(|change| change.get("range").is_none()) else {
                    return Vec::new();
                };
                let Some(text) = change.get("text").and_then(JsonValue::as_str) else {
                    return Vec::new();
                };
                doc.update(version, text.to_owned());
                vec![self.publish_diagnostics(&uri)]
            }
            "textDocument/didClose" => {
                let Some(params) = params else { return Vec::new(); };
                let uri = params.get("textDocument").and_then(|d| d.get("uri")).and_then(|u| u.as_str()).unwrap_or("");
                self.documents.remove(uri)
                    .map(|_| self.publish_diagnostics(uri))
                    .into_iter()
                    .collect()
            }
            "$/cancelRequest" => {
                if let Some(id) = params.and_then(|p| p.get("id")).and_then(|v| v.as_i64()) {
                    self.cancelled_requests.insert(id);
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn make_response(id: i64, result: JsonValue) -> String {
        let mut map = BTreeMap::new();
        map.insert("jsonrpc".to_owned(), JsonValue::String("2.0".to_owned()));
        map.insert("id".to_owned(), JsonValue::Number(id as f64));
        map.insert("result".to_owned(), result);
        JsonValue::Object(map).serialize()
    }

    fn make_error_response(id: Option<i64>, code: i64, message: &str) -> String {
        let mut err = BTreeMap::new();
        err.insert("code".to_owned(), JsonValue::Number(code as f64));
        err.insert("message".to_owned(), JsonValue::String(message.to_owned()));

        let mut map = BTreeMap::new();
        map.insert("jsonrpc".to_owned(), JsonValue::String("2.0".to_owned()));
        map.insert("id".to_owned(), id.map_or(JsonValue::Null, |i| JsonValue::Number(i as f64)));
        map.insert("error".to_owned(), JsonValue::Object(err));
        JsonValue::Object(map).serialize()
    }

    pub(super) fn range_to_json(range: &Range) -> JsonValue {
        let mut start = BTreeMap::new();
        start.insert("line".to_owned(), JsonValue::Number(range.start.line as f64));
        start.insert("character".to_owned(), JsonValue::Number(range.start.character as f64));

        let mut end = BTreeMap::new();
        end.insert("line".to_owned(), JsonValue::Number(range.end.line as f64));
        end.insert("character".to_owned(), JsonValue::Number(range.end.character as f64));

        let mut map = BTreeMap::new();
        map.insert("start".to_owned(), JsonValue::Object(start));
        map.insert("end".to_owned(), JsonValue::Object(end));
        JsonValue::Object(map)
    }

    fn location_to_json(loc: &Location) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("uri".to_owned(), JsonValue::String(loc.uri.clone()));
        map.insert("range".to_owned(), Self::range_to_json(&loc.range));
        JsonValue::Object(map)
    }
}
