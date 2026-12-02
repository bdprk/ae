//! Shared LSP value types: positions, ranges, documents and line indexing.

use std::cell::OnceCell;
use std::rc::Rc;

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

pub(super) type CachedResolution = (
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
    pub(super) fn disk_path(&self) -> Option<std::path::PathBuf> {
        let rest = self.uri.strip_prefix("file:///")?;
        Some(std::path::PathBuf::from(rest))
    }
}
