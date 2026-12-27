use std::{env, fs, path::Path};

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
        env::current_dir()
            .map_err(|e| format!("cannot resolve the working directory: {e}"))?
            .join(file)
    };
    let file_dir = absolute_file.parent().unwrap_or(Path::new("."));
    let mut headers = String::new();
    for module in &needed {
        let target = root.join(module);
        let relative = relative_path(file_dir, &target);
        let header = format!(
            "use \"{relative}\";
"
        );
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
