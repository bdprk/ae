//! Rename and find-references edits, including the cross-file imported rename
//! and document highlights.

use std::collections::BTreeMap;
use std::rc::Rc;

use super::{
    CachedResolution, Document, JsonValue, LineIndex, Location, LspServer, Position, Range,
    def_at, extract_ident_at, is_ident,
};

impl LspServer {
    /// R3d: document highlights — every occurrence of the resolved def in this
/// document, kind 2 (read) or 3 (write).
    pub(super) fn document_highlights(&self, uri: &str, pos: Position) -> Vec<(Range, u32)> {
        let Some(doc) = self.documents.get(uri) else {
            return Vec::new();
        };
        let offset = doc.line_index.position_to_offset(&doc.text, pos);
        let Some(cached) = doc.resolution() else {
            return Vec::new();
        };
        let resolution = &cached.2;
        let Some(def) = def_at(resolution, offset) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for function in &resolution.functions {
            for occurrence in &function.occurrences {
                if occurrence.target != Some(def.id) {
                    continue;
                }
                let kind = match occurrence.role {
                    ae_resolve::Role::Write | ae_resolve::Role::DerefWrite => 3,
                    _ => 2,
                };
                let start = doc.line_index.offset_to_position(&doc.text, occurrence.range.start);
                let end = doc.line_index.offset_to_position(&doc.text, occurrence.range.end);
                out.push((Range { start, end }, kind));
            }
        }
        out
    }

    /// R3d: find all references — every occurrence targeting the resolved
    /// def, plus the def's own declaration when asked. Imported defs
    /// resolve within their own file's occurrences only (the single-file
    /// occurrence walk does not reach other files).
    pub(super) fn references(&self, uri: &str, pos: Position, include_declaration: bool) -> Vec<Location> {
        let Some(doc) = self.documents.get(uri) else {
            return Vec::new();
        };
        let offset = doc.line_index.position_to_offset(&doc.text, pos);
        let Some(resolution) = doc.resolution() else {
            return Vec::new();
        };
        let resolution = &resolution.2;
        let Some(def) = def_at(resolution, offset) else {
            return Vec::new();
        };
        let mut locations = Vec::new();
        if include_declaration && !def.imported {
            let start = doc.line_index.offset_to_position(&doc.text, def.range.start);
            let end = doc.line_index.offset_to_position(&doc.text, def.range.end);
            locations.push(Location { uri: doc.uri.clone(), range: Range { start, end } });
        }
        for function in &resolution.functions {
            for occurrence in &function.occurrences {
                if occurrence.target != Some(def.id) {
                    continue;
                }
                // An occurrence's range belongs to the file the resolution
                // was computed for — the entry document here.
                let start = doc.line_index.offset_to_position(&doc.text, occurrence.range.start);
                let end = doc.line_index.offset_to_position(&doc.text, occurrence.range.end);
                locations.push(Location { uri: doc.uri.clone(), range: Range { start, end } });
            }
        }
        locations
    }

    /// R3d: rename an imported def across files — the import module's own
    /// declaration and internal uses (from a fresh resolution of that
    /// module's source) plus the entry document's occurrences, keyed per
    /// file URI in the WorkspaceEdit.
    fn imported_rename(
        &self,
        doc: &Document,
        cached: &std::sync::Arc<CachedResolution>,
        def: &ae_resolve::DefEntry,
        new_name: &str,
    ) -> Option<JsonValue> {
        let (_, imports, resolution) = &**cached;
        let (file_name, import_module) = imports.iter().find(|(_, import_module)| {
            import_module.declarations.iter().any(|declaration| declaration.name == def.name)
        })?;
        // Resolve the import module itself so its internal uses join the
        // edit set.
        let tokens = Rc::new(ae_syntax::lex_diagnostic(&import_module.source).ok()?);
        let import_resolution = ae_resolve::resolve::resolve_with_tokens(import_module, &[], tokens.as_slice());
        let import_def = import_resolution.defs.iter()
            .find(|entry| entry.name == def.name && entry.kind == def.kind)?;

        let disk_dir = doc.disk_path()?.parent()?.to_path_buf();
        let import_path = disk_dir.join(file_name);
        let import_source = std::fs::read_to_string(&import_path).ok()?;
        let import_index = LineIndex::new(&import_source);
        let import_uri = format!("file:///{}/{}", disk_dir.to_string_lossy().replace('\\', "/"), file_name);

        let mut edits: Vec<JsonValue> = Vec::new();
        let mut push_edit = |source: &str, index: &LineIndex, range: std::ops::Range<usize>| {
            let start = index.offset_to_position(source, range.start);
            let end = index.offset_to_position(source, range.end);
            let mut text_edit = BTreeMap::new();
            text_edit.insert("range".to_owned(), Self::range_to_json(&Range { start, end }));
            text_edit.insert("newText".to_owned(), JsonValue::String(new_name.to_owned()));
            edits.push(JsonValue::Object(text_edit));
        };
        push_edit(&import_source, &import_index, import_def.range.clone());
        for function in &import_resolution.functions {
            for occurrence in &function.occurrences {
                if occurrence.target == Some(import_def.id) {
                    push_edit(&import_source, &import_index, occurrence.range.clone());
                }
            }
        }

        let mut entry_edits: Vec<(usize, JsonValue)> = Vec::new();
        let mut push_entry_edit = |range: std::ops::Range<usize>| {
            let start = doc.line_index.offset_to_position(&doc.text, range.start);
            let end = doc.line_index.offset_to_position(&doc.text, range.end);
            let mut text_edit = BTreeMap::new();
            text_edit.insert("range".to_owned(), Self::range_to_json(&Range { start, end }));
            text_edit.insert("newText".to_owned(), JsonValue::String(new_name.to_owned()));
            entry_edits.push((range.start, JsonValue::Object(text_edit)));
        };
        for function in resolution.functions.iter() {
            for occurrence in &function.occurrences {
                if occurrence.target == Some(def.id) {
                    push_entry_edit(occurrence.range.clone());
                }
            }
        }
        entry_edits.sort_by_key(|(start, _)| *start);

        let mut changes = BTreeMap::new();
        changes.insert(doc.uri.clone(), JsonValue::Array(entry_edits.into_iter().map(|(_, edit)| edit).collect()));
        changes.insert(import_uri, JsonValue::Array(edits));
        let mut res = BTreeMap::new();
        res.insert("changes".to_owned(), JsonValue::Object(changes));
        Some(JsonValue::Object(res))
    }

    /// R3d: rename the resolved def only — every occurrence whose target is
    /// the same def, plus the def's own declaration range, ordered by
    /// offset. Scope-exact, unlike the text fallback which renames every
    /// same-named token in the file.
    fn rename_from_defs(&self, doc: &Document, offset: usize, new_name: &str) -> Option<JsonValue> {
        let cached = doc.resolution()?;
        let resolution = &cached.2;
        let def = def_at(resolution, offset)?;
        if def.imported {
            return self.imported_rename(doc, cached, def, new_name);
        }
        let mut edits: Vec<(usize, JsonValue)> = Vec::new();
        let mut push_edit = |range: std::ops::Range<usize>| {
            let start = doc.line_index.offset_to_position(&doc.text, range.start);
            let end = doc.line_index.offset_to_position(&doc.text, range.end);
            let mut text_edit = BTreeMap::new();
            text_edit.insert("range".to_owned(), Self::range_to_json(&Range { start, end }));
            text_edit.insert("newText".to_owned(), JsonValue::String(new_name.to_owned()));
            edits.push((range.start, JsonValue::Object(text_edit)));
        };
        push_edit(def.range.clone());
        for function in &resolution.functions {
            for occurrence in &function.occurrences {
                if occurrence.target == Some(def.id) {
                    push_edit(occurrence.range.clone());
                }
            }
        }
        edits.sort_by_key(|(start, _)| *start);
        let ordered: Vec<JsonValue> = edits.into_iter().map(|(_, edit)| edit).collect();
        let mut changes = BTreeMap::new();
        changes.insert(doc.uri.clone(), JsonValue::Array(ordered));
        let mut res = BTreeMap::new();
        res.insert("changes".to_owned(), JsonValue::Object(changes));
        Some(JsonValue::Object(res))
    }

    pub fn rename(&self, uri: &str, pos: Position, new_name: &str) -> Option<JsonValue> {
        let doc = self.documents.get(uri)?;
        let offset = doc.line_index.position_to_offset(&doc.text, pos);
        let ident = extract_ident_at(&doc.text, offset)?;
        if !is_ident(new_name) {
            return None;
        }
        // R3d: the def table answers first — scope-exact edits for the
        // resolved def only; the text scan below stays as the fallback for
        // names the single-file pass does not own.
        if let Some(result) = self.rename_from_defs(doc, offset, new_name) {
            return Some(result);
        }

        let mut edits = Vec::new();
        for (line_idx, line) in doc.text.lines().enumerate() {
            let mut search_start = 0;
            while let Some(rel_pos) = line[search_start..].find(ident) {
                let col = search_start + rel_pos;
                let before_ok = line[..col].chars().next_back().is_none_or(|c| !c.is_alphanumeric() && c != '_');
                let after_idx = col + ident.len();
                let after_ok = line[after_idx..].chars().next().is_none_or(|c| !c.is_alphanumeric() && c != '_');

                if before_ok && after_ok {
                    let range = Range {
                        start: Position {
                            line: line_idx as u32,
                            character: line[..col].encode_utf16().count() as u32,
                        },
                        end: Position {
                            line: line_idx as u32,
                            character: line[..col + ident.len()].encode_utf16().count() as u32,
                        },
                    };
                    let mut text_edit = BTreeMap::new();
                    text_edit.insert("range".to_owned(), Self::range_to_json(&range));
                    text_edit.insert("newText".to_owned(), JsonValue::String(new_name.to_owned()));
                    edits.push(JsonValue::Object(text_edit));
                }
                search_start = col + ident.len();
            }
        }

        let mut changes = BTreeMap::new();
        changes.insert(uri.to_owned(), JsonValue::Array(edits));
        let mut res = BTreeMap::new();
        res.insert("changes".to_owned(), JsonValue::Object(changes));
        Some(JsonValue::Object(res))
    }
}
