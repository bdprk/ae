use std::{fs, path::Path};

/// Build edits from token offsets, leaving comments, string contents, line
/// endings and import spelling outside the selected edition untouched.
fn rewrite_tokens(text: &str, structured: bool) -> Result<(String, bool), String> {
    let tokens = ae_syntax::lex_diagnostic(text).map_err(|d| d.to_string())?;
    let headers = ae_syntax::module::parse_use_headers("<migration>", text, &tokens)
        .map_err(|d| d.to_string())?;
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut replace = |token: &ae_syntax::Token, replacement: &str| {
        out.push_str(&text[cursor..token.offset]);
        out.push_str(replacement);
        cursor = token.end;
    };
    if structured {
        for token in &tokens[..headers.body_start] {
            if let ae_syntax::Kind::Text(path) = &token.kind {
                let normalized = ae_hir::Edition::E2026.normalize_import_path(path);
                if normalized != *path && normalized.starts_with("std::") {
                    replace(token, &normalized);
                }
            }
        }
    }
    for (token, canonical) in ae_syntax::module::legacy_containers(&tokens[headers.body_start..]) {
        replace(token, canonical);
    }
    out.push_str(&text[cursor..]);
    Ok((out, cursor != 0))
}

/// `ae fix --migrate <package>`: rewrite every `.ae` file under `src/` and
/// pin the manifest to edition 2026. Idempotent; returns the number of files
/// whose contents changed.
pub(crate) fn migrate_package(directory: &Path) -> Result<(usize, usize), String> {
    migrate_tree(directory, "2026", migrate_source)
}

/// Prepare every edit before writing. In particular, a lexer error in a late
/// source file must not leave the package pinned to an incompatible edition.
fn migrate_tree(
    directory: &Path,
    edition: &str,
    rewrite: impl Fn(&str, &Path) -> Result<(String, bool), String>,
) -> Result<(usize, usize), String> {
    let manifest = if directory.is_dir() {
        directory.join("ae.toml")
    } else {
        directory.to_owned()
    };
    if !manifest.is_file() {
        return Err(format!(
            "{}: not a package directory or ae.toml",
            directory.display()
        ));
    }
    let source =
        fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let updated =
        pin_edition(&source, edition).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let mut files = Vec::new();
    crate::collect_ae_files(&manifest.with_file_name("src"), &mut files).map_err(|f| f.message)?;
    files.sort();
    let mut pending = Vec::new();
    for file in &files {
        let text = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let (result, changed) =
            rewrite(&text, file).map_err(|e| format!("{}: {e}", file.display()))?;
        if changed {
            pending.push((file, result));
        }
    }
    for (file, text) in &pending {
        fs::write(file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    if updated != source {
        fs::write(&manifest, updated).map_err(|e| format!("{}: {e}", manifest.display()))?;
    }
    Ok((pending.len(), files.len()))
}

fn pin_edition(source: &str, edition: &str) -> Result<String, String> {
    let table = source.parse::<toml::Table>().map_err(|e| e.to_string())?;
    let package = table
        .get("package")
        .and_then(toml::Value::as_table)
        .ok_or("missing [package] table")?;
    let newline = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut result = String::new();
    let mut in_package = false;
    for line in source.split_inclusive('\n') {
        let code = line.split('#').next().unwrap().trim();
        if code.starts_with('[') {
            in_package = code == "[package]";
            result.push_str(line);
            if in_package && !package.contains_key("edition") {
                if !line.ends_with('\n') {
                    result.push_str(newline);
                }
                result.push_str(&format!("edition = \"{edition}\"{newline}"));
            }
        } else if in_package
            && code
                .split_once('=')
                .is_some_and(|(key, _)| key.trim() == "edition")
        {
            result.push_str(&line.replacen(code, &format!("edition = \"{edition}\""), 1));
        } else {
            result.push_str(line);
        }
    }
    let mut expected = table;
    expected
        .get_mut("package")
        .unwrap()
        .as_table_mut()
        .unwrap()
        .insert("edition".into(), toml::Value::String(edition.into()));
    if result.parse::<toml::Table>().map_err(|e| e.to_string())? != expected {
        return Err("cannot safely edit the package edition in this manifest".into());
    }
    Ok(result)
}

pub(crate) fn migrate_source(text: &str, file: &Path) -> Result<(String, bool), String> {
    let (rewritten, container_changed) = rewrite_tokens(text, false)?;
    use ae_syntax::Kind;
    let tokens = ae_syntax::lex_diagnostic(&rewritten).map_err(|d| d.to_string())?;
    let imports = ae_syntax::module::parse_use_headers("<migration>", &rewritten, &tokens)
        .map_err(|d| d.to_string())?;
    let body = &tokens[imports.body_start..];
    let mut needed = Vec::new();
    for (name, module) in ae_compiler::MOVED_BUILTINS {
        let mut called = false;
        let mut declared = false;
        for (i, pair) in body.windows(2).enumerate() {
            if !matches!(&pair[0].kind, Kind::Ident(id) if id == name)
                || pair[1].kind != Kind::LParen
            {
                continue;
            }
            match i.checked_sub(1).map(|j| &body[j].kind) {
                Some(Kind::Fn) => declared = true,
                Some(Kind::Dot | Kind::ColonColon) => {}
                _ => called = true,
            }
        }
        if called && !declared && !needed.contains(module) {
            needed.push(module);
        }
    }
    // Resolve aliases for comparison, but emit a portable library import.
    // The build machine's CARGO_MANIFEST_DIR need not exist on the user's host.
    let base = file.parent().unwrap_or(Path::new("."));
    let resolve = |path: &str| {
        let path = ae_hir::paths::resolve_import_path(base, path);
        path.canonicalize().unwrap_or(path)
    };
    let mut present: Vec<_> = imports.paths.iter().map(|p| resolve(p)).collect();
    let newline = if rewritten.contains("\r\n") { "\r\n" } else { "\n" };
    let mut headers = String::new();
    for module in needed {
        let target = resolve(module);
        if !present.contains(&target) {
            headers.push_str(&format!("use \"{module}\";{newline}"));
            present.push(target);
        }
    }
    if headers.is_empty() {
        return Ok((rewritten, container_changed));
    }
    let mut migrated = rewritten;
    let offset = tokens[imports.body_start].offset;
    migrated.insert_str(offset, &headers);
    Ok((migrated, true))
}

/// Rewrite Edition 2026 string `use "std/..."` imports and container spellings
/// into Edition 2027 structured imports. Idempotent: running twice produces no diff.
pub(crate) fn migrate_source_to_2027(text: &str) -> Result<(String, bool), String> {
    rewrite_tokens(text, true)
}

/// `ae fix --edition 2027 <package>`: rewrite every `.ae` file under `src/`
/// and pin `ae.toml` to `edition = "2027"`. Idempotent.
pub(crate) fn migrate_package_to_2027(directory: &Path) -> Result<(usize, usize), String> {
    migrate_tree(directory, "2027", |text, _| migrate_source_to_2027(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_edits_preserve_comments_and_nested_paths() {
        let original = "use   \"std/std/sync/cancel.ae\"; // keep\r\nuse \"std/std/vec.ae\";\r\nfn main() { let xs = vec[1]; }";
        let expected = "use   std::os::sync::cancel; // keep\r\nuse std::os::vec;\r\nfn main() { let xs = Vec[1]; }";
        let (new, changed) = migrate_source_to_2027(original).unwrap();
        assert!(changed);
        assert_eq!(new, expected);
        assert_eq!(migrate_source_to_2027(&new).unwrap(), (new, false));
    }

    #[test]
    fn builtin_imports_follow_tokens_and_preserve_line_endings() {
        let file = Path::new("main.ae");
        let source = "// timer_new()\r\nfn main() { print(\"timer_ready()\"); let c = cancel_new (); }\r\n";
        let (first, changed) = migrate_source(source, file).unwrap();
        assert!(changed);
        assert_eq!(first, format!("// timer_new()\r\nuse \"std/std/sync/cancel.ae\";\r\n{}", source.split_once('\n').unwrap().1));
        assert_eq!(migrate_source(&first, file).unwrap(), (first, false));
    }

    #[test]
    fn builtin_imports_respect_existing_modules_and_local_functions() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/main.ae");
        let source = "use \"std/os/sync.ae\";\nfn timer_new() {}\nfn main() { timer_new(); let c = cancel_new(); }";
        assert_eq!(migrate_source(source, &file).unwrap(), (source.to_owned(), false));
    }

    #[test]
    fn edition_edits_preserve_other_tables_and_comments() {
        let manifest = "[package] # demo\r\nedition = '2026' # keep\r\nedition_hint = 1\r\n[other]\r\nedition = 'old'";
        let updated = pin_edition(manifest, "2027").unwrap();
        assert_eq!(updated, manifest.replace("'2026'", "\"2027\""));
        assert_eq!(
            pin_edition("[package]", "2027").unwrap(),
            "[package]\nedition = \"2027\"\n"
        );
    }
}
