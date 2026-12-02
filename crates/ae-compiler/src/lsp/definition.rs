//! Go-to-definition and the symbol listings that share its def-table lookup.

use super::{
    CachedResolution, Document, LineIndex, Location, LspServer, Position, Range, def_at,
    extract_ident_at, symbol_kind_number,
};

impl LspServer {
    /// R3d: the document outline from the def table — every file-local
    /// function, struct, enum and trait with its declared name range.
    pub(super) fn document_symbols(&self, uri: &str) -> Vec<(String, u32, Range)> {
        let Some(doc) = self.documents.get(uri) else {
            return Vec::new();
        };
        let Some(resolution) = doc.resolution() else {
            return Vec::new();
        };
        let resolution = &resolution.2;
        resolution.defs.iter().filter(|def| {
            !def.imported && !def.kind.is_local()
        }).map(|def| {
            let start = doc.line_index.offset_to_position(&doc.text, def.range.start);
            let end = doc.line_index.offset_to_position(&doc.text, def.range.end);
            (def.name.clone(), symbol_kind_number(def.kind), Range { start, end })
        }).collect()
    }

    /// R3d: workspace-wide symbol search over every open document's def
    /// table — file-local items whose name contains the query
    /// (case-insensitive), each with its own document's URI and name range.
    pub(super) fn workspace_symbols(&self, query: &str) -> Vec<(String, String, u32, Range)> {
        let mut out = Vec::new();
        for (uri, doc) in &self.documents {
            let Some(resolution) = doc.resolution() else { continue };
            let resolution = &resolution.2;
            for def in &resolution.defs {
                if def.imported || def.kind.is_local() {
                    continue;
                }
                if def.name.to_lowercase().contains(query) {
                    let start = doc.line_index.offset_to_position(&doc.text, def.range.start);
                    let end = doc.line_index.offset_to_position(&doc.text, def.range.end);
                    out.push((uri.clone(), def.name.clone(), symbol_kind_number(def.kind), Range { start, end }));
                }
            }
        }
        out
    }

    /// R3d: the def's own range is the definition site. Imported defs carry
    /// ranges absolute to their own file, which this slice does not map to
    /// document URIs yet — they fall back to the text scan.
    fn definition_from_defs(&self, doc: &Document, offset: usize) -> Option<Location> {
        let cached = doc.resolution()?;
        let resolution = &cached.2;
        let def = def_at(resolution, offset)?;
        if def.imported {
            return self.imported_definition(doc, cached, def);
        }
        let start = doc.line_index.offset_to_position(&doc.text, def.range.start);
        let end = doc.line_index.offset_to_position(&doc.text, def.range.end);
        Some(Location { uri: doc.uri.clone(), range: Range { start, end } })
    }

    /// R3d: an imported def's definition site — the owning import module's
    /// file on disk, found by matching the def's name and its own file's
    /// name span against each import's declarations.
    fn imported_definition(
        &self,
        doc: &Document,
        cached: &std::sync::Arc<CachedResolution>,
        def: &ae_resolve::DefEntry,
    ) -> Option<Location> {
        let (_, imports, _) = &**cached;
        // An imported declaration's range spans its whole text, while the
        // def's range is the name token (the resolver's import_name_range),
        // so the match is by name — top-level names are unique per module.
        let (file_name, declaration) = imports.iter().find_map(|(file, import_module)| {
            import_module.declarations.iter()
                .find(|declaration| declaration.name == def.name)
                .map(|declaration| (file, declaration))
        })?;
        let disk_dir = doc.disk_path()?.parent()?.to_path_buf();
        let import_path = disk_dir.join(file_name);
        let source = std::fs::read_to_string(&import_path).ok()?;
        let index = LineIndex::new(&source);
        let start = index.offset_to_position(&source, declaration.range.start);
        let end = index.offset_to_position(&source, declaration.range.end);
        let dir = disk_dir.to_string_lossy().replace('\\', "/");
        let uri = format!("file:///{dir}/{file_name}");
        Some(Location { uri, range: Range { start, end } })
    }

    pub fn definition(&self, uri: &str, pos: Position) -> Option<Location> {
        let doc = self.documents.get(uri)?;
        let offset = doc.line_index.position_to_offset(&doc.text, pos);
        // R3d: the def table's def range is the definition; the text scan
        // below stays as the fallback for names the single-file pass does
        // not own (builtins, prelude, imports).
        if let Some(location) = self.definition_from_defs(doc, offset) {
            return Some(location);
        }
        let ident = extract_ident_at(&doc.text, offset)?;

        for (line_idx, line) in doc.text.lines().enumerate() {
            let trimmed = line.trim();
            if (trimmed.starts_with("fn ") || trimmed.starts_with("struct ") || trimmed.starts_with("let ") || trimmed.starts_with("var "))
                && let Some(col) = line.find(ident)
            {
                let start = Position {
                    line: line_idx as u32,
                    character: line[..col].encode_utf16().count() as u32,
                };
                let end = Position {
                    line: line_idx as u32,
                    character: line[..col + ident.len()].encode_utf16().count() as u32,
                };
                return Some(Location {
                    uri: uri.to_owned(),
                    range: Range { start, end },
                });
            }
        }
        None
    }
}
