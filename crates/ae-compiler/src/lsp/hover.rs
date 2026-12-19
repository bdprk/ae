//! Hover contents and signature help, rendered from the resolved def table.

use std::collections::BTreeMap;

use super::{
    Document, JsonValue, LspServer, Position, def_at, describe_spelling, extract_ident_at,
    imported_fn_signature, kind_label,
};

impl LspServer {
    /// R3d: hover from the def table. The occurrence under the cursor names
    /// its def; functions render their parameter and return spellings,
    /// structs render their fields, bindings render their inferred type.
    fn hover_from_defs(&self, doc: &Document, offset: usize) -> Option<String> {
        let cached = doc.resolution()?;
        let resolution = &cached.2;
        let def = def_at(resolution, offset)?;
        let describe = |spelling: &ae_resolve::TypeSpelling| describe_spelling(spelling, resolution);
        match def.kind {
            ae_resolve::DefKind::Function => {
                // An imported function's signature comes from its own
                // module's declaration text; the entry-side def table has
                // no parameter spellings for it.
                if def.imported
                    && let Some(signature) = imported_fn_signature(&cached.1, def)
                {
                    return Some(format!("```ae\n{signature}\n```"));
                }
                let mut params = String::new();
                for entry in resolution.defs.iter().filter(|entry| {
                    entry.owner == Some(def.id) && entry.kind == ae_resolve::DefKind::Parameter
                }) {
                    if !params.is_empty() { params.push_str(", "); }
                    let ty = entry.inferred.as_ref().map(describe).unwrap_or_else(|| "deferred".to_owned());
                    params.push_str(&format!("{}: {}", entry.name, ty));
                }
                let mut returns = String::new();
                if let Some(entry) = resolution.spellings.iter().find(|entry| {
                    entry.owner == def.id && entry.role == ae_resolve::SpellingRole::Return
                }) {
                    returns = format!(" -> {}", describe(&entry.spelled.spelling));
                }
                Some(format!("```ae\nfn {}({params}){returns}\n```", def.name))
            }
            ae_resolve::DefKind::Struct => {
                let mut fields = String::new();
                for entry in resolution.spellings.iter().filter(|entry| {
                    entry.owner == def.id && !entry.name.is_empty()
                }) {
                    if !fields.is_empty() { fields.push_str(", "); }
                    fields.push_str(&format!("{}: {}", entry.name, describe(&entry.spelled.spelling)));
                }
                Some(format!("```ae\nstruct {} {{ {fields} }}\n```", def.name))
            }
            ae_resolve::DefKind::Binding | ae_resolve::DefKind::Parameter
            | ae_resolve::DefKind::ForBinding | ae_resolve::DefKind::PatternBinding => {
                let ty = def.inferred.as_ref().map(describe).unwrap_or_else(|| "deferred".to_owned());
                Some(format!("{} {}\ntype: {ty}", kind_label(def.kind), def.name))
            }
            _ => Some(format!("```ae\n{} {}\n```", kind_label(def.kind), def.name)),
        }
    }

    /// R3d: signature help — when the cursor sits inside a call's argument
    /// list, the enclosing call's callee name is found by walking back over
    /// the balanced parentheses, and the def table renders its declared
    /// signature with the active parameter index.
    pub(super) fn signature_help(&self, uri: &str, pos: Position) -> Option<JsonValue> {
        let doc = self.documents.get(uri)?;
        let offset = doc.line_index.position_to_offset(&doc.text, pos);
        let cached = doc.resolution()?;
        let resolution = &cached.2;
        // Walk back from the cursor over the current argument list.
        let mut depth = 0usize;
        let mut index = offset;
        let bytes = doc.text.as_bytes();
        while index > 0 {
            index -= 1;
            match bytes[index] {
                b')' => depth += 1,
                b'(' => {
                    if depth == 0 { break; }
                    depth -= 1;
                }
                _ => {}
            }
        }
        if index == 0 { return None; }
        // The '(' at `index`; its callee name sits just before the spaces.
        let mut name_end = index;
        while name_end > 0 && bytes[name_end - 1].is_ascii_whitespace() { name_end -= 1; }
        let mut name_start = name_end;
        while name_start > 0 && (bytes[name_start - 1].is_ascii_alphanumeric() || bytes[name_start - 1] == b'_') {
            name_start -= 1;
        }
        if name_start == name_end { return None; }
        let callee = &doc.text[name_start..name_end];
        // The active parameter: count commas since the '(' at depth zero.
        let mut active = 0usize;
        let mut depth = 0usize;
        for &byte in &bytes[index + 1..offset] {
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b',' if depth == 0 => active += 1,
                _ => {}
            }
        }
        let def = resolution.defs.iter().find(|def| def.name == callee
            && (def.kind == ae_resolve::DefKind::Function))?;
        let signature = if def.imported {
            imported_fn_signature(&cached.1, def)?
        } else {
            let mut params = String::new();
            for entry in resolution.defs.iter().filter(|entry| {
                entry.owner == Some(def.id) && entry.kind == ae_resolve::DefKind::Parameter
            }) {
                if !params.is_empty() { params.push_str(", "); }
                let ty = entry.inferred.as_ref()
                    .map(|shape| describe_spelling(shape, resolution))
                    .unwrap_or_else(|| "deferred".to_owned());
                params.push_str(&format!("{}: {}", entry.name, ty));
            }
            let mut returns = String::new();
            if let Some(entry) = resolution.spellings.iter().find(|entry| {
                entry.owner == def.id && entry.role == ae_resolve::SpellingRole::Return
            }) {
                returns = format!(" -> {}", describe_spelling(&entry.spelled.spelling, resolution));
            }
            format!("fn {}({params}){returns}", def.name)
        };
        let mut label = BTreeMap::new();
        label.insert("label".to_owned(), JsonValue::String(signature));
        let mut res = BTreeMap::new();
        res.insert("signatures".to_owned(), JsonValue::Array(vec![JsonValue::Object(label)]));
        res.insert("activeSignature".to_owned(), JsonValue::Number(0.0));
        res.insert("activeParameter".to_owned(), JsonValue::Number(active as f64));
        Some(JsonValue::Object(res))
    }

    pub fn hover(&self, uri: &str, pos: Position) -> Option<String> {
        let doc = self.documents.get(uri)?;
        let offset = doc.line_index.position_to_offset(&doc.text, pos);
        // R3d: the def table answers first; the text heuristics below stay
        // as the fallback for builtins, prelude items and unresolved names.
        if let Some(markup) = self.hover_from_defs(doc, offset) {
            return Some(markup);
        }
        let ident = extract_ident_at(&doc.text, offset)?;

        match ident {
            "exec_new" => Some("fn exec_new() -> exec".to_owned()),
            "exec_run" => Some("fn exec_run(ex: exec) -> i64".to_owned()),
            "task_spawn" => Some("fn task_spawn(ex: exec, task: || -> i64)".to_owned()),
            "task_yield" => Some("fn task_yield()".to_owned()),
            "scope_new" => Some("fn scope_new() -> task_scope".to_owned()),
            "pool_new" => Some("fn pool_new(workers: i64) -> pool".to_owned()),
            "pool_join" => Some("fn pool_join(p: pool) -> i64".to_owned()),
            "print" => Some("fn print(val: any)\nOutputs formatted representation to stdout.".to_owned()),
            "write_stdout" => Some("fn write_stdout(text: string) -> i64\nWrites text to stdout without a trailing newline; returns bytes written.".to_owned()),
            "write_stderr" => Some("fn write_stderr(text: string) -> i64\nWrites text to stderr without a trailing newline; returns bytes written.".to_owned()),
            "read_stdin_line" => Some("fn read_stdin_line() -> ReadResult\nReads one line without its terminator; EOF is Err(\"end of input\").".to_owned()),
            "len" => Some("fn len(v: any) -> i64\nReturns number of elements in vector or bytes in string.".to_owned()),
            _ => {
                for line in doc.text.lines() {
                    let trimmed = line.trim();
                    if trimmed.starts_with("fn ") && trimmed.contains(ident) {
                        return Some(format!("```ae\n{trimmed}\n```"));
                    }
                    if trimmed.starts_with("struct ") && trimmed.contains(ident) {
                        return Some(format!("```ae\n{trimmed}\n```"));
                    }
                }
                Some(format!("`{ident}`"))
            }
        }
    }
}
