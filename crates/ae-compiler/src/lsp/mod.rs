use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, BufRead, Write};
use std::rc::Rc;

mod completion;
mod definition;
mod diagnostics;
mod hover;
mod rename;

#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Object(map) => map.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            JsonValue::Number(n) => Some(*n as i64),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(arr) => Some(arr),
            _ => None,
        }
    }

    pub fn parse(s: &str) -> Option<JsonValue> {
        let mut chars = s.trim().char_indices().peekable();
        Self::parse_value(&mut chars, s)
    }

    fn parse_value(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        s: &str,
    ) -> Option<JsonValue> {
        Self::skip_whitespace(chars);
        let (_, ch) = *chars.peek()?;
        match ch {
            'n' => {
                Self::consume_str(chars, "null")?;
                Some(JsonValue::Null)
            }
            't' => {
                Self::consume_str(chars, "true")?;
                Some(JsonValue::Bool(true))
            }
            'f' => {
                Self::consume_str(chars, "false")?;
                Some(JsonValue::Bool(false))
            }
            '"' => Self::parse_string(chars, s).map(JsonValue::String),
            '[' => Self::parse_array(chars, s).map(JsonValue::Array),
            '{' => Self::parse_object(chars, s).map(JsonValue::Object),
            '-' | '0'..='9' => Self::parse_number(chars, s).map(JsonValue::Number),
            _ => None,
        }
    }

    fn skip_whitespace(chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>) {
        while let Some((_, ch)) = chars.peek() {
            if ch.is_whitespace() {
                chars.next();
            } else {
                break;
            }
        }
    }

    fn consume_str(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        expected: &str,
    ) -> Option<()> {
        for exp in expected.chars() {
            let (_, ch) = chars.next()?;
            if ch != exp {
                return None;
            }
        }
        Some(())
    }

    fn parse_string(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        _s: &str,
    ) -> Option<String> {
        chars.next();
        let mut out = String::new();
        while let Some((_, ch)) = chars.next() {
            match ch {
                '"' => return Some(out),
                '\\' => {
                    let (_, esc) = chars.next()?;
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\x08'),
                        'f' => out.push('\x0c'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let mut hex = String::new();
                            for _ in 0..4 {
                                hex.push(chars.next()?.1);
                            }
                            let codepoint = u32::from_str_radix(&hex, 16).ok()?;
                            out.push(char::from_u32(codepoint)?);
                        }
                        _ => return None,
                    }
                }
                c => out.push(c),
            }
        }
        None
    }

    fn parse_number(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        s: &str,
    ) -> Option<f64> {
        let (start, _) = *chars.peek()?;
        let mut end = start;
        while let Some((idx, ch)) = chars.peek() {
            if matches!(ch, '0'..='9' | '-' | '+' | '.' | 'e' | 'E') {
                end = *idx + ch.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        s[start..end].parse::<f64>().ok()
    }

    fn parse_array(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        s: &str,
    ) -> Option<Vec<JsonValue>> {
        chars.next();
        let mut elements = Vec::new();
        Self::skip_whitespace(chars);
        if let Some((_, ']')) = chars.peek() {
            chars.next();
            return Some(elements);
        }
        loop {
            let val = Self::parse_value(chars, s)?;
            elements.push(val);
            Self::skip_whitespace(chars);
            match chars.next() {
                Some((_, ']')) => break,
                Some((_, ',')) => Self::skip_whitespace(chars),
                _ => return None,
            }
        }
        Some(elements)
    }

    fn parse_object(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        s: &str,
    ) -> Option<BTreeMap<String, JsonValue>> {
        chars.next();
        let mut map = BTreeMap::new();
        Self::skip_whitespace(chars);
        if let Some((_, '}')) = chars.peek() {
            chars.next();
            return Some(map);
        }
        loop {
            Self::skip_whitespace(chars);
            let key = Self::parse_string(chars, s)?;
            Self::skip_whitespace(chars);
            if chars.next()?.1 != ':' {
                return None;
            }
            let val = Self::parse_value(chars, s)?;
            map.insert(key, val);
            Self::skip_whitespace(chars);
            match chars.next() {
                Some((_, '}')) => break,
                Some((_, ',')) => Self::skip_whitespace(chars),
                _ => return None,
            }
        }
        Some(map)
    }

    pub fn serialize(&self) -> String {
        match self {
            JsonValue::Null => "null".to_owned(),
            JsonValue::Bool(b) => if *b { "true".to_owned() } else { "false".to_owned() },
            JsonValue::Number(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n}")
                }
            }
            JsonValue::String(s) => format!("\"{}\"", escape_json_str(s)),
            JsonValue::Array(arr) => {
                let items = arr.iter().map(|item| item.serialize()).collect::<Vec<_>>().join(",");
                format!("[{items}]")
            }
            JsonValue::Object(map) => {
                let kvs = map
                    .iter()
                    .map(|(k, v)| format!("\"{}\":{}", escape_json_str(k), v.serialize()))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("{{{kvs}}}")
            }
        }
    }
}

fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub uri: String,
    pub range: Range,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub range: Range,
    pub severity: u32,
    pub code: Option<String>,
    pub message: String,
}

pub struct LineIndex {
    line_starts: Vec<usize>,
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let mut line_starts = vec![0];
        for (idx, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(idx + 1);
            }
        }
        Self { line_starts }
    }

    pub fn offset_to_position(&self, text: &str, offset: usize) -> Position {
        let offset = text.floor_char_boundary(offset.min(text.len()));
        let line = match self.line_starts.binary_search(&offset) {
            Ok(l) => l,
            Err(l) => l.saturating_sub(1),
        };
        let col_start = self.line_starts[line];
        let character = text[col_start..offset.min(self.line_end(text, line))].encode_utf16().count() as u32;
        Position {
            line: line as u32,
            character,
        }
    }

    pub fn position_to_offset(&self, text: &str, pos: Position) -> usize {
        let line = pos.line as usize;
        if line >= self.line_starts.len() {
            return text.len();
        }
        let start = self.line_starts[line];
        let end = self.line_end(text, line);
        let mut units = 0;
        for (idx, ch) in text[start..end].char_indices() {
            units += ch.len_utf16();
            if units > pos.character as usize {
                return start + idx;
            }
        }
        end
    }

    fn line_end(&self, text: &str, line: usize) -> usize {
        let Some(&next_start) = self.line_starts.get(line + 1) else {
            return text.len();
        };
        let newline = next_start - 1;
        newline - usize::from(newline > 0 && text.as_bytes()[newline - 1] == b'\r')
    }
}

pub struct Document {
    pub uri: String,
    pub version: i64,
    pub text: String,
    pub line_index: LineIndex,
    /// The resolver's name resolution for this document's text, computed
    /// lazily and invalidated on every update (R3d: hover and definition
    /// read the def table instead of matching text). The imports resolve
    /// from disk next to the document, so imported defs carry their own
    /// file's name for cross-file definition.
    pub resolution: OnceCell<Option<std::sync::Arc<CachedResolution>>>,
}

type CachedResolution = (
    ae_resolve::module::Module,
    Vec<(String, ae_resolve::module::Module)>,
    ae_resolve::resolve::Resolution,
);

impl Document {
    pub fn new(uri: String, version: i64, text: String) -> Self {
        let line_index = LineIndex::new(&text);
        Self {
            uri,
            version,
            text,
            line_index,
            resolution: OnceCell::new(),
        }
    }

    pub fn update(&mut self, version: i64, text: String) {
        self.version = version;
        self.line_index = LineIndex::new(&text);
        self.resolution = OnceCell::new();
        self.text = text;
    }

    /// The document's module, disk-loaded imports and name resolution,
    /// computed on first use from its text. The imports come from disk next
    /// to the document (the use headers' modules), so imported defs carry
    /// their own file's name. Documents the shared module parse rejects
    /// (lex or declaration diagnostics) have none: their features fall
    /// back to the text heuristics.
    pub fn resolution(&self) -> Option<&std::sync::Arc<CachedResolution>> {
        // A failed parse caches its failure: an unparseable buffer (a
        // half-typed `p.`, say) must not re-lex and re-parse on every
        // request — that cost 160 ms per completion on a 100k-line file.
        self.resolution.get_or_init(|| {
            let tokens = Rc::new(ae_syntax::lex_diagnostic(&self.text).ok()?);
            let module = ae_resolve::module::parse_module_tokens(&self.uri, &self.text, tokens.as_slice()).ok()?;
            let imports = self.disk_imports();
            let resolution = ae_resolve::resolve::resolve_with_tokens(&module, &imports, tokens.as_slice());
            Some(std::sync::Arc::new((module, imports, resolution)))
        }).as_ref()
    }

    /// The use headers' modules, loaded from disk next to this document.
    /// A document that is not a disk file (unsaved buffer) resolves
    /// single-file.
    fn disk_imports(&self) -> Vec<(String, ae_resolve::module::Module)> {
        let Some(path) = self.disk_path() else { return Vec::new() };
        match ae_resolve::imports::load_module_transitive(&path) {
            Ok((_, imports)) => imports,
            Err(_) => Vec::new(),
        }
    }

    /// The disk path behind a `file:///` document URI, if any.
    fn disk_path(&self) -> Option<std::path::PathBuf> {
        let rest = self.uri.strip_prefix("file:///")?;
        Some(std::path::PathBuf::from(rest))
    }
}

pub struct LspServer {
    documents: HashMap<String, Document>,
    cancelled_requests: HashSet<i64>,
}

/// The occurrence covering `offset`, with its resolved def. Occurrences in
/// closure bodies are included (the resolver walked them), so cursors inside
/// closures resolve too.
fn occurrence_at(
    resolution: &ae_resolve::resolve::Resolution,
    offset: usize,
) -> Option<(&ae_resolve::Occurrence, &ae_resolve::DefEntry)> {
    let occurrence = resolution.functions.iter().flat_map(|function| &function.occurrences)
        .find(|occurrence| occurrence.range.start <= offset && offset < occurrence.range.end)?;
    let def = resolution.defs.get(occurrence.target?.0 as usize)?;
    Some((occurrence, def))
}

/// The def under `offset`: an occurrence's target when the cursor reads or
/// writes a name, otherwise the def whose own declaration name the cursor
/// sits on (declarations have no occurrence of their own). An occurrence
/// wins, because it disambiguates shadowed names.
fn def_at(
    resolution: &ae_resolve::resolve::Resolution,
    offset: usize,
) -> Option<&ae_resolve::DefEntry> {
    if let Some((_, def)) = occurrence_at(resolution, offset) {
        return Some(def);
    }
    resolution.defs.iter().find(|def| {
        !def.imported && def.range.start <= offset && offset < def.range.end
    })
}

/// The display form of a spelling, with named defs rendered as their item
/// names (the bare `describe()` prints def ids, which are table internals).
fn describe_spelling(
    spelling: &ae_resolve::TypeSpelling,
    resolution: &ae_resolve::resolve::Resolution,
) -> String {
    match spelling {
        ae_resolve::TypeSpelling::Named { def } => {
            resolution.defs.get(def.0 as usize).map(|entry| entry.name.clone()).unwrap_or_else(|| "unknown".to_owned())
        }
        ae_resolve::TypeSpelling::Borrow { mutable, inner } => {
            format!("&{}{}", if *mutable { "mut " } else { "" }, describe_spelling(inner, resolution))
        }
        ae_resolve::TypeSpelling::Pointer { mutable, pointee } => {
            format!("*{}{}", if *mutable { "mut " } else { "" }, describe_spelling(pointee, resolution))
        }
        other => other.describe(),
    }
}

/// The LSP SymbolKind number for a def kind (12 function, 23 struct,
/// 10 enum, 11 trait, 2 module-ish impl, 13 variable fallback).
fn symbol_kind_number(kind: ae_resolve::DefKind) -> u32 {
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
fn imported_fn_signature(
    imports: &[(String, ae_resolve::module::Module)],
    def: &ae_resolve::DefEntry,
) -> Option<String> {
    let (_, import_module) = imports.iter()
        .find(|(_, module)| module.declarations.iter().any(|declaration| declaration.name == def.name))?;
    let declaration = import_module.declarations.iter().find(|declaration| declaration.name == def.name)?;
    let body_start = declaration.body.as_ref().map(|body| body.start)?;
    let signature = import_module.source.get(declaration.range.start..body_start)?.trim().to_owned();
    Some(format!("fn {}", signature))
}

fn kind_label(kind: ae_resolve::DefKind) -> &'static str {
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

    /// R3d: selection ranges — innermost to outermost: the identifier under
/// the cursor, its line, the enclosing brace block, then the whole file.
    fn selection_ranges(&self, uri: &str, positions: &[Position]) -> Vec<Vec<Range>> {
        let Some(doc) = self.documents.get(uri) else {
            return positions.iter().map(|_| Vec::new()).collect();
        };
        let bytes = doc.text.as_bytes();
        positions.iter().map(|&pos| {
            let offset = doc.line_index.position_to_offset(&doc.text, pos);
            let mut chain = Vec::new();
            // 1. The identifier under the cursor.
            let mut start = offset.min(bytes.len());
            while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') { start -= 1; }
            let mut end = offset.min(bytes.len());
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') { end += 1; }
            chain.push(Range {
                start: doc.line_index.offset_to_position(&doc.text, start),
                end: doc.line_index.offset_to_position(&doc.text, end),
            });
            // 2. The line.
            let line_start = doc.text[..offset.min(bytes.len())].rfind('\n').map_or(0, |index| index + 1);
            let line_end = doc.text[offset.min(bytes.len())..].find('\n').map_or(bytes.len(), |index| offset.min(bytes.len()) + index);
            chain.push(Range {
                start: doc.line_index.offset_to_position(&doc.text, line_start),
                end: doc.line_index.offset_to_position(&doc.text, line_end),
            });
            // 3. The enclosing brace block, walking outwards.
            let mut depth = 0usize;
            let mut open = None;
            let mut index = offset.min(bytes.len());
            while index > 0 {
                index -= 1;
                match bytes[index] {
                    b'}' => depth += 1,
                    b'{' => {
                        if depth == 0 { open = Some(index); break; }
                        depth -= 1;
                    }
                    _ => {}
                }
            }
            if let Some(open) = open {
                let mut depth = 0usize;
                let mut index = open;
                let mut close = None;
                while index < bytes.len() {
                    match bytes[index] {
                        b'{' => depth += 1,
                        b'}' => {
                            depth -= 1;
                            if depth == 0 { close = Some(index + 1); break; }
                        }
                        _ => {}
                    }
                    index += 1;
                }
                if let Some(close) = close {
                    chain.push(Range {
                        start: doc.line_index.offset_to_position(&doc.text, open),
                        end: doc.line_index.offset_to_position(&doc.text, close),
                    });
                }
            }
            // 4. The whole file.
            chain.push(Range {
                start: Position { line: 0, character: 0 },
                end: doc.line_index.offset_to_position(&doc.text, bytes.len()),
            });
            chain
        }).collect()
    }

    /// R3d: semantic tokens — each resolved occurrence becomes a token whose
/// type follows the def it names (variable/parameter/function/struct/
/// enum/property for a field read). The LSP wire form is the delta-encoded
/// quintuple array: [deltaLine, deltaStartChar, length, tokenType, mods].
    fn semantic_tokens(&self, uri: &str) -> Vec<u32> {
        let Some(doc) = self.documents.get(uri) else {
            return Vec::new();
        };
        let Some(cached) = doc.resolution() else {
            return Vec::new();
        };
        let resolution = &cached.2;
        let mut located: Vec<(u32, u32, u32, u32)> = Vec::new();
        for function in &resolution.functions {
            for occurrence in &function.occurrences {
                let Some(target) = occurrence.target else { continue };
                let Some(def) = resolution.defs.get(target.0 as usize) else { continue };
                if def.imported && def.kind == ae_resolve::DefKind::Variant {
                    continue;
                }
                let token_type = match def.kind {
                    ae_resolve::DefKind::Function => 2,
                    ae_resolve::DefKind::Struct => 3,
                    ae_resolve::DefKind::Enum => 4,
                    ae_resolve::DefKind::Parameter | ae_resolve::DefKind::ClosureParameter => 1,
                    ae_resolve::DefKind::Binding
                    | ae_resolve::DefKind::ForBinding
                    | ae_resolve::DefKind::PatternBinding => 0,
                    _ => continue,
                };
                let start = doc.line_index.offset_to_position(&doc.text, occurrence.range.start);
                let end = doc.line_index.offset_to_position(&doc.text, occurrence.range.end);
                if start.line != end.line {
                    continue;
                }
                located.push((start.line, start.character, end.character.saturating_sub(start.character), token_type));
            }
        }
        located.sort_unstable();
        located.dedup();
        let mut data = Vec::with_capacity(located.len() * 5);
        let mut previous_line = 0u32;
        let mut previous_character = 0u32;
        for (line, character, length, token_type) in located {
            let delta_line = line - previous_line;
            let delta_start = if delta_line == 0 { character.saturating_sub(previous_character) } else { character };
            data.extend([delta_line, delta_start, length, token_type, 0]);
            previous_line = line;
            previous_character = character;
        }
        data
    }

    /// R3d: inlay hints — every file-local binding with a resolved type gets
/// a `: type` hint right after its name, so the editor shows the inferred
/// shape the def table carries. Deferred shapes stay silent.
    fn inlay_hints(&self, uri: &str) -> Vec<(Position, String)> {
        let Some(doc) = self.documents.get(uri) else {
            return Vec::new();
        };
        let Some(cached) = doc.resolution() else {
            return Vec::new();
        };
        let resolution = &cached.2;
        resolution.defs.iter()
            .filter(|def| !def.imported && def.kind == ae_resolve::DefKind::Binding)
            .filter_map(|def| {
                let shape = def.inferred.as_ref()?;
                let label = format!(": {}", describe_spelling(shape, resolution));
                Some((doc.line_index.offset_to_position(&doc.text, def.range.end), label))
            })
            .collect()
    }

    /// R3d: folding ranges — a brace-balanced brace pair folds from its line
/// to the line of its closing brace; a run of `//` comment lines folds as
/// one comment region. Purely lexical, no resolution needed.
    fn folding_ranges(&self, uri: &str) -> Vec<(u32, u32, &'static str)> {
        let Some(doc) = self.documents.get(uri) else {
            return Vec::new();
        };
        let mut ranges = Vec::new();
        let mut line_start = 0usize;
        let mut line = 0u32;
        let mut open: Vec<u32> = Vec::new();
        let mut comment_block: Option<u32> = None;
        let mut in_block_comment = false;
        let bytes = doc.text.as_bytes();
        let mut index = 0usize;
        while index < bytes.len() {
            match bytes[index] {
                b'\n' => {
                    let text = &doc.text[line_start..index];
                    let trimmed = text.trim_start().starts_with("//");
                    match (trimmed, comment_block) {
                        (true, None) => comment_block = Some(line),
                        (false, Some(start)) => {
                            let end = line.saturating_sub(1);
                            if end > start { ranges.push((start, end, "comment")); }
                            comment_block = None;
                        }
                        _ => {}
                    }
                    line += 1;
                    line_start = index + 1;
                }
                b'{' if !in_block_comment => open.push(line),
                b'}' if !in_block_comment => {
                    if let Some(start) = open.pop() && line > start {
                        ranges.push((start, line, ""));
                    }
                }
                b'/' if index + 1 < bytes.len() && bytes[index + 1] == b'*' => { in_block_comment = true; index += 1; }
                b'*' if in_block_comment && index + 1 < bytes.len() && bytes[index + 1] == b'/' => { in_block_comment = false; index += 1; }
                _ => {}
            }
            index += 1;
        }
        if let Some(start) = comment_block {
            let end = line.saturating_sub(1);
            if end > start { ranges.push((start, end, "comment")); }
        }
        ranges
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

    fn range_to_json(range: &Range) -> JsonValue {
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

fn extract_ident_at(text: &str, offset: usize) -> Option<&str> {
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

fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_') && chars.all(|c| c.is_alphanumeric() || c == '_')
}

const MAX_LSP_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

pub fn read_lsp_message(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut size: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let bytes_read = reader.read_line(&mut line)?;
        if bytes_read == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            size = rest.trim().parse::<usize>().ok();
        }
    }

    let Some(content_length) = size else {
        return Ok(None);
    };
    if content_length > MAX_LSP_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Content-Length exceeds maximum message size",
        ));
    }

    let mut buf = vec![0u8; content_length];
    reader.read_exact(&mut buf)?;
    String::from_utf8(buf)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn write_lsp_message(writer: &mut impl Write, payload: &str) -> io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n{}", payload.len(), payload)?;
    writer.flush()
}

pub fn run_lsp_loop(mut reader: impl BufRead, mut writer: impl Write) -> io::Result<()> {
    let mut server = LspServer::new();
    while let Some(msg) = read_lsp_message(&mut reader)? {
        let responses = server.handle_message(&msg);
        for resp in responses {
            write_lsp_message(&mut writer, &resp)?;
        }
    }
    Ok(())
}
