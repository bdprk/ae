//! Completion: builtins, visible locals, module items, member fields and
//! keywords.

use super::{Document, LspServer, Position, describe_spelling, imported_fn_signature, is_ident};

impl LspServer {
/// M6.2.05: the fields of the receiver before a `.` — the identifier ending
/// at the dot resolves through the def table, its inferred spelling names a
/// file-local struct, and that struct's declared fields come back with
/// their shapes. `None` when the receiver has no resolved struct type.
    fn member_fields(&self, doc: &Document, offset: usize) -> Option<Vec<(String, String)>> {
        let mut dot = offset;
        while dot > 0 && doc.text.as_bytes()[dot - 1].is_ascii_whitespace() { dot -= 1; }
        if dot == 0 || doc.text.as_bytes()[dot - 1] != b'.' { return None; }
        let mut end = dot - 1;
        while end > 0 && doc.text.as_bytes()[end - 1].is_ascii_whitespace() { end -= 1; }
        let mut start = end;
        while start > 0 && (doc.text.as_bytes()[start - 1].is_ascii_alphanumeric()
            || doc.text.as_bytes()[start - 1] == b'_') { start -= 1; }
        if start == end { return None; }
        let receiver = &doc.text[start..end];
        // A document with an incomplete `p.` does not parse, so the def
        // table is unavailable: fall back to the receiver's own declaration
        // (its `= Name {` initializer names the struct) and read that
        // struct's fields from the text. Still type-driven — never a sweep
        // over every field in the file.
        let Some(cached) = doc.resolution() else {
            return textual_member_fields(&doc.text, receiver, offset);
        };
        let resolution = &cached.2;
        // The receiver's occurrence resolves by offset when the statement is
        // complete; an incomplete `p.` has no occurrence yet, so the def
        // table's bindings answer by name instead (the most recent one
        // wins, which matches shadowing).
        let by_occurrence = resolution.functions.iter().flat_map(|function| &function.occurrences)
            .find(|occurrence| occurrence.range.start == start && occurrence.range.end == end)
            .and_then(|occurrence| occurrence.target)
            .and_then(|target| resolution.defs.get(target.0 as usize));
        let def = match by_occurrence {
            Some(def) => def,
            None => resolution.defs.iter().rev().find(|def| {
                !def.imported && def.name == receiver && def.kind == ae_resolve::DefKind::Binding
            })?,
        };
        if def.name != receiver { return None; }
        let spelling = def.inferred.as_ref()?;
        let struct_def = match spelling {
            ae_resolve::TypeSpelling::Named { def } => *def,
            ae_resolve::TypeSpelling::Borrow { inner, .. } => match inner.as_ref() {
                ae_resolve::TypeSpelling::Named { def } => *def,
                _ => return None,
            },
            _ => return None,
        };
        let struct_entry = resolution.defs.get(struct_def.0 as usize)?;
        if struct_entry.kind != ae_resolve::DefKind::Struct { return None; }
        let fields: Vec<(String, String)> = resolution.spellings.iter()
            .filter(|entry| entry.owner == struct_def
                && entry.role == ae_resolve::SpellingRole::Field)
            .map(|entry| (entry.name.clone(), describe_spelling(&entry.spelled.spelling, resolution)))
            .collect();
        Some(fields)
    }

    pub fn completion(&self, uri: &str, pos: Position) -> Vec<(String, u32, Option<String>)> {
        let mut out = Vec::new();
        let Some(doc) = self.documents.get(uri) else {
            return out;
        };

        let offset = doc.line_index.position_to_offset(&doc.text, pos);
        let prefix_bytes = &doc.text.as_bytes()[..offset];

        let is_dot = prefix_bytes.iter().rev().find(|&&b| !b.is_ascii_whitespace()) == Some(&b'.');
        if is_dot {
            // M6.2.05: member completion reads the receiver's inferred type
            // from the def table. A receiver without a resolved struct type
            // offers nothing — the old text scan advertised every field in
            // the file, which was wrong more often than right.
            if let Some(fields) = self.member_fields(doc, offset) {
                for (name, ty) in fields {
                    out.push((name.clone(), 5, Some(ty)));
                }
            }
            return out;
        }

        let builtins = [
            ("print", 3, "fn print(val: any)"),
            ("write_stdout", 3, "fn write_stdout(text: string) -> i64"),
            ("write_stderr", 3, "fn write_stderr(text: string) -> i64"),
            ("read_stdin_line", 3, "fn read_stdin_line() -> ReadResult"),
            ("len", 3, "fn len(val: any) -> i64"),
            ("push", 3, "fn push(v: &mut vec, val: any)"),
            ("pop", 3, "fn pop(v: &mut vec) -> any"),
            ("exec_new", 3, "fn exec_new() -> exec"),
            ("exec_run", 3, "fn exec_run(ex: exec) -> i64"),
            ("task_spawn", 3, "fn task_spawn(ex: exec, task: || -> i64)"),
            ("task_yield", 3, "fn task_yield()"),
            ("pool_new", 3, "fn pool_new(workers: i64) -> pool"),
            ("pool_join", 3, "fn pool_join(p: pool) -> i64"),
        ];
        for (name, kind, detail) in builtins {
            out.push((name.to_owned(), kind, Some(detail.to_owned())));
        }

        // Locals use the resolver's visibility ranges. Module items retain
        // their declared signatures.
        if let Some(cached) = doc.resolution() {
            let resolution = &cached.2;
            // The identifier prefix being typed (empty right after a space).
            // Bulk items answer prefix matches only, and a cap keeps the
            // candidate list bounded on very large files: a 100k-line file
            // holds tens of thousands of structs, and rendering every one
            // blew the completion latency target.
            let prefix_start = {
                let bytes = doc.text.as_bytes();
                let mut start = offset.min(bytes.len());
                while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
                    start -= 1;
                }
                start
            };
            let prefix = &doc.text[prefix_start..offset.min(doc.text.len())];
            let mut structs_seen = 0usize;
            let mut seen = std::collections::HashSet::new();
            let visible: Vec<_> = resolution.functions.iter().flat_map(|function| &function.binding_visibility)
                .rev().filter(|(_, range)| range.contains(&offset))
                .map(|(id, _)| &resolution.defs[id.0 as usize])
                .filter(|def| seen.insert(&def.name)).collect();
            for def in visible.into_iter().rev() {
                let ty = def.inferred.as_ref()
                    .map(|shape| describe_spelling(shape, resolution))
                    .unwrap_or_else(|| "deferred".to_owned());
                out.push((def.name.clone(), 6, Some(format!("{}: {ty}", def.name))));
            }
            for def in &resolution.defs {
                if def.imported {
                    // An imported function's declared shape comes from its
                    // own module's declaration text.
                    if def.kind == ae_resolve::DefKind::Function
                        && let Some(signature) = imported_fn_signature(&cached.1, def)
                    {
                        out.push((def.name.clone(), 3, Some(signature)));
                    }
                    continue;
                }
                let (kind, detail) = match def.kind {
                    ae_resolve::DefKind::Function => {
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
                        (3, format!("fn {}({params}){returns}", def.name))
                    }
                    ae_resolve::DefKind::Struct => {
                        if (!prefix.is_empty() && !def.name.starts_with(prefix)) || structs_seen >= 200 {
                            continue;
                        }
                        structs_seen += 1;
                        (7, format!("struct {}", def.name))
                    }
                    _ => continue,
                };
                out.push((def.name.clone(), kind, Some(detail)));
            }
        }

        let keywords = ["fn", "let", "var", "if", "else", "while", "return", "struct", "enum", "impl", "use", "pub", "true", "false"];
        for kw in keywords {
            out.push((kw.to_owned(), 14, None));
        }

        out
    }
}

fn textual_member_fields(text: &str, receiver: &str, cursor: usize) -> Option<Vec<(String, String)>> {
    // String searches (memchr-backed) instead of a line walk: a 100k-line
    // document was scanned line-by-line several times per completion, which
    // blew the M6.2.05 latency target.
    let before = &text[..cursor.min(text.len())];
    let let_marker = format!("let {receiver}");
    let var_marker = format!("var {receiver}");
    let decl_at = before.rfind(&let_marker).or_else(|| before.rfind(&var_marker))?;
    let decl = &text[decl_at..];
    let equal = decl.find('=')?;
    let after_equal = decl[equal + 1..].trim_start();
    let name_end = after_equal.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(after_equal.len());
    if name_end == 0 || !after_equal[name_end..].trim_start().starts_with('{') {
        return None;
    }
    let struct_name = &after_equal[..name_end];
    let marker = format!("struct {struct_name}");
    let mut search_from = 0usize;
    let body = loop {
        let at = text[search_from..].find(&marker)? + search_from;
let boundary_ok = text[at..].get(marker.len()..).is_some_and(|rest| {
            rest.starts_with(|c: char| c == ' ' || c == '{' || c == char::from(10) || c == char::from(13))
        });
        if boundary_ok {
            break &text[at..];
        }
        search_from = at + marker.len();
    };
    let open = body.find('{')?;
    let inline = &body[open + 1..];
    let mut fields = Vec::new();
    let mut remaining = inline;
    loop {
        let trimmed = remaining.trim_start();
        if trimmed.starts_with('}') {
            break;
        }
        let Some((field, rest)) = trimmed.split_once(':') else { break };
        let field = field.trim();
        if !is_ident(field) {
            return None;
        }
        let rest_trimmed = rest.trim_start();
let ty_end = rest_trimmed.find(|c: char| c == ',' || c == '}' || c == char::from(10) || c == char::from(13))
            .unwrap_or(rest_trimmed.len());
        fields.push((field.to_owned(), rest_trimmed[..ty_end].trim().to_owned()));
        if rest_trimmed[ty_end..].trim_start().starts_with('}') {
            break;
        }
        remaining = rest_trimmed.get(ty_end + 1..).unwrap_or("");
        if remaining.trim_start().starts_with('}') {
            break;
        }
    }
    (!fields.is_empty()).then_some(fields)
}
