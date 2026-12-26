use std::{env, fs, path::Path};

fn migrate_container_spellings(text: &str) -> Result<(String, bool), String> {
    let tokens = ae_syntax::lex_diagnostic(text).map_err(|diagnostic| diagnostic.to_string())?;
    let mut edits: Vec<(usize, usize, &'static str)> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        match &token.kind {
            ae_syntax::Kind::Ident(name) if name == "vec" => edits.push((token.offset, token.end, "Vec")),
            ae_syntax::Kind::Ident(name) if name == "map"
                && tokens.get(index + 1).is_some_and(|next| next.kind == ae_syntax::Kind::LBracket) =>
            {
                let mut depth = 0usize;
                let mut has_comma = false;
                for candidate in &tokens[index + 1..] {
                    match candidate.kind {
                        ae_syntax::Kind::LBracket => depth += 1,
                        ae_syntax::Kind::RBracket => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 { break; }
                        }
                        ae_syntax::Kind::Comma if depth == 1 => has_comma = true,
                        _ => {}
                    }
                }
                if has_comma {
                    edits.push((token.offset, token.end, "Map"));
                }
            }
            _ => {}
        }
    }
    if edits.is_empty() {
        return Ok((text.to_owned(), false));
    }
    edits.sort_by_key(|(start, _, _)| *start);
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;
    for (start, end, replacement) in edits {
        out.push_str(&text[cursor..start]);
        out.push_str(replacement);
        cursor = end;
    }
    out.push_str(&text[cursor..]);
    Ok((out, true))
}

/// `ae fix --migrate <package>`: rewrite every `.ae` file under `src/` and
/// pin the manifest to edition 2026. Idempotent; returns the number of files
/// whose contents changed.
pub(crate) fn migrate_package(directory: &Path) -> Result<(usize, usize), String> {
    let manifest = if directory.is_dir() { directory.join("ae.toml") } else { directory.to_path_buf() };
    if !manifest.is_file() {
        return Err(format!("{}: not a package directory or ae.toml", directory.display()));
    }
    let source = fs::read_to_string(&manifest).map_err(|error| format!("{}: {error}", manifest.display()))?;
    let mut lines: Vec<String> = source.lines().map(str::to_owned).collect();
    let mut in_package = false;
    let mut replaced = false;
    let mut insert_at = None;
    for (index, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[package]";
            if in_package && insert_at.is_none() { insert_at = Some(index + 1); }
        } else if in_package && trimmed.starts_with("edition") {
            *line = "edition = \"2026\"".to_owned();
            replaced = true;
        }
    }
    if !replaced {
        let at = insert_at.ok_or_else(|| format!("{}: missing [package] table", manifest.display()))?;
        lines.insert(at, "edition = \"2026\"".to_owned());
    }
    let updated = lines.join("
") + "
";
    if updated != source {
        fs::write(&manifest, updated).map_err(|error| format!("{}: {error}", manifest.display()))?;
    }
    let src = manifest.with_file_name("src");
    let mut files = Vec::new();
    crate::collect_ae_files(&src, &mut files).map_err(|failure| failure.message)?;
    let mut changed = 0usize;
    for file in &files {
        let text = fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
        let (migrated, edited) = migrate_source(&text, file)?;
        if edited {
            fs::write(file, migrated).map_err(|error| format!("{}: {error}", file.display()))?;
            changed += 1;
        }
    }
    Ok((changed, files.len()))
}

pub(crate) fn migrate_source(text: &str, file: &Path) -> Result<(String, bool), String> {
    let (rewritten, container_changed) = migrate_container_spellings(text)?;
    let text: &str = &rewritten;
    let mut needed: Vec<&'static str> = Vec::new();
    for (name, module) in ae_compiler::MOVED_BUILTINS {
        // A call spelling: the name followed by `(` after a non-identifier
        // character. A declaration (`fn cancel_new`) does not match because
        // the name is preceded by `fn ` and followed by `(`, so require the
        // preceding token to not be `fn`.
        let mut search_from = 0;
        let mut used = false;
        while let Some(at) = text[search_from..].find(name) {
            let start = search_from + at;
            let before = text[..start].chars().next_back();
            let after = text[start + name.len()..].chars().next();
            let boundary_before = before.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
            let is_call = after == Some('(');
            let declared = text[..start].trim_end().ends_with("fn");
            if boundary_before && is_call && !declared {
                used = true;
                break;
            }
            search_from = start + name.len();
        }
        if used && !needed.contains(module) {
            needed.push(module);
        }
    }
    if needed.is_empty() {
        return Ok((rewritten, container_changed));
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    // Both sides must be absolute for the component diff to mean anything:
    // a relative input path resolves against the current directory.
    let absolute_file = if file.is_absolute() {
        file.to_path_buf()
    } else {
        env::current_dir().map_err(|e| format!("cannot resolve the working directory: {e}"))?.join(file)
    };
    let file_dir = absolute_file.parent().unwrap_or(Path::new("."));
    let mut headers = String::new();
    for module in &needed {
        let target = root.join(module);
        let relative = relative_path(file_dir, &target);
        let header = format!("use \"{relative}\";
");
        if !text.contains(&header) {
            headers.push_str(&header);
        }
    }
    if headers.is_empty() {
        return Ok((text.to_owned(), false));
    }
    // Insert after any existing use headers, so the migration keeps the
    // module header block together; a file without headers gets it at the top.
    let mut insert_at = 0usize;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        let is_use = trimmed.starts_with("use ") && trimmed.ends_with(';');
        let is_gap = trimmed.is_empty() && insert_at > 0;
        if is_use || is_gap {
            insert_at += line.len();
        } else if !trimmed.is_empty() {
            break;
        }
    }
    let mut migrated = String::with_capacity(text.len() + headers.len());
    migrated.push_str(&text[..insert_at]);
    migrated.push_str(&headers);
    migrated.push_str(&text[insert_at..]);
    Ok((migrated, true))
}

/// A POSIX-style relative path from `from` to `to`: the migration headers
/// must be written the way AE imports are.
fn relative_path(from: &Path, to: &Path) -> String {
    let from_components: Vec<std::ffi::OsString> = from
        .components()
        .map(|component| component.as_os_str().to_owned())
        .collect();
    let to_components: Vec<std::ffi::OsString> = to
        .components()
        .map(|component| component.as_os_str().to_owned())
        .collect();
    let mut common = 0;
    while common < from_components.len()
        && common < to_components.len()
        && from_components[common] == to_components[common]
    {
        common += 1;
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in common..from_components.len() {
        parts.push("..".to_owned());
    }
    for component in &to_components[common..] {
        parts.push(component.to_string_lossy().into_owned());
    }
    parts.join("/")
}

/// Rewrite Edition 2026 string `use "std/..."` imports and container spellings
/// into Edition 2027 structured imports. Idempotent: running twice produces no diff.
pub(crate) fn migrate_source_to_2027(text: &str) -> Result<(String, bool), String> {
    let (rewritten, mut changed) = migrate_container_spellings(text)?;
    let edition = ae_hir::Edition::E2026;
    let mut out_lines: Vec<String> = Vec::new();
    for line in rewritten.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("use \"")
            && let Some(raw_path) = rest.strip_suffix("\";")
        {
            let normalized = edition.normalize_import_path(raw_path);
            if normalized != raw_path {
                let indent_len = line.len() - line.trim_start().len();
                let indent = &line[..indent_len];
                out_lines.push(format!("{indent}use {normalized};"));
                changed = true;
                continue;
            }
        }
        out_lines.push(line.to_owned());
    }
    let mut result = out_lines.join("\n");
    if rewritten.ends_with('\n') {
        result.push('\n');
    }
    Ok((result, changed))
}

/// `ae fix --edition 2027 <package>`: rewrite every `.ae` file under `src/`
/// and pin `ae.toml` to `edition = "2027"`. Idempotent.
pub(crate) fn migrate_package_to_2027(directory: &Path) -> Result<(usize, usize), String> {
    let manifest = if directory.is_dir() {
        directory.join("ae.toml")
    } else {
        directory.to_path_buf()
    };
    if !manifest.is_file() {
        return Err(format!("{}: not a package directory or ae.toml", directory.display()));
    }
    let source = fs::read_to_string(&manifest)
        .map_err(|error| format!("{}: {error}", manifest.display()))?;
    let mut lines: Vec<String> = source.lines().map(str::to_owned).collect();
    let mut in_package = false;
    let mut replaced = false;
    let mut insert_at = None;
    for (index, line) in lines.iter_mut().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[package]";
            if in_package && insert_at.is_none() {
                insert_at = Some(index + 1);
            }
        } else if in_package && trimmed.starts_with("edition") {
            *line = "edition = \"2027\"".to_owned();
            replaced = true;
        }
    }
    if !replaced {
        let at = insert_at
            .ok_or_else(|| format!("{}: missing [package] table", manifest.display()))?;
        lines.insert(at, "edition = \"2027\"".to_owned());
    }
    let updated = lines.join("\n") + "\n";
    if updated != source {
        fs::write(&manifest, updated).map_err(|error| format!("{}: {error}", manifest.display()))?;
    }
    let src = manifest.with_file_name("src");
    let mut files = Vec::new();
    crate::collect_ae_files(&src, &mut files).map_err(|failure| failure.message)?;
    let mut changed = 0usize;
    for file in &files {
        let text =
            fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
        let (migrated, edited) = migrate_source_to_2027(&text)?;
        if edited {
            fs::write(file, migrated).map_err(|error| format!("{}: {error}", file.display()))?;
            changed += 1;
        }
    }
    Ok((changed, files.len()))
}
