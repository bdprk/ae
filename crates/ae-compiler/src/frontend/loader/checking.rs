use super::*;

pub fn check_path(path: &Path) -> Result<(), String> {
    check_path_with_imports(path, &PackageImports::new())
}

pub fn check_path_with_imports(path: &Path, imports: &PackageImports) -> Result<(), String> {
    let program = load_program_with_imports(path, imports)?;
    super::super::mir_pure::compile_program_pure_mir_bodies(&program)?;
    verify_query_engine(path, imports);
    Ok(())
}

/// Register the compiler's complete import graph. Only queried interfaces
/// are parsed by the database. Canonical paths identify shared dependencies.
pub fn query_inputs(path: &Path, imports: &PackageImports) -> Result<(ae_query::QueryDb, ae_query::FileId), String> {
    use ae_query::{FileId, QueryDb};
    use std::collections::VecDeque;

    let mut edges = HashMap::<std::path::PathBuf, Vec<std::path::PathBuf>>::new();
    let mut sources = HashMap::new();
    walk_module_graph(path, imports, |parent, child| {
        edges.entry(parent.to_owned()).or_default().push(child.to_owned());
    }, |frame| {
        sources.insert(frame.canonical, (frame.file, frame.source));
        Ok(())
    })?;

    // Breadth-first numbering keeps direct import IDs independent of their
    // transitive dependencies. Never use hash iteration to assign IDs.
    let root = canonical_module(path)?;
    let entry = FileId(0);
    let mut ids = HashMap::from([(root.clone(), entry)]);
    let mut pending = VecDeque::from([root]);
    let mut db = QueryDb::new();
    while let Some(module) = pending.pop_front() {
        let id = ids[&module];
        let (file, source) = sources.remove(&module)
            .ok_or_else(|| format!("module changed while loading {}", module.display()))?;
        db.set_source(id, file, source);
        for child in edges.remove(&module).unwrap_or_default() {
            let next = FileId(u32::try_from(ids.len()).map_err(|_| "too many modules")?);
            let imported = *ids.entry(child.clone()).or_insert_with(|| {
                pending.push_back(child);
                next
            });
            db.register_import(id, imported);
        }
    }
    Ok((db, entry))
}

fn verify_query_engine(path: &Path, imports: &PackageImports) {
    if std::env::var("AE_QUERY_VERIFY").as_deref() != Ok("1") {
        return;
    }
    let result = query_inputs(path, imports)
        .and_then(|(mut db, entry)| db.check_file(entry).map_err(|e| e.to_string()));
    if let Err(err) = result {
        eprintln!("ae: internal: query verification failed for {}: {err}", path.display());
    }
}

// A lexically invalid file can still expose imports that precede the first
// error. Only use a complete prefix that independently lexes and whose use
// headers parse successfully. This frame is used solely for diagnostics.
pub(super) fn verified_import_prefix(path: &Path, imports: &PackageImports, errors: &[ae_span::Diagnostic]) -> Option<LoadingFile> {
    let source = std::fs::read_to_string(path).ok()?;
    let file = path.display().to_string();
    let mut current = ae_syntax::lex_with_diagnostics(&source).err()?;
    for diagnostic in &mut current {
        if let Some(label) = &mut diagnostic.primary { label.span.file = Some(file.clone()); }
    }
    if current != errors { return None; }
    let first_offset = errors.first()?.primary.as_ref()?.span.range.start;
    let mut prefix = source.get(..first_offset)?;
    let tokens = match ae_syntax::lex_diagnostic(prefix) {
        Ok(tokens) => tokens,
        Err(diagnostic) if diagnostic.code.as_deref() == Some("E0003") => {
            // The error can be inside a string; its opening quote is the
            // previous complete token boundary, regardless of semicolons.
            let start = diagnostic.primary.as_ref()?.span.range.start;
            prefix = prefix.get(..start)?;
            ae_syntax::lex_diagnostic(prefix).ok()?
        }
        Err(_) => return None,
    };
    let tokens = Rc::new(tokens);
    let uses = imports.parse_headers(path, &file, prefix, &tokens).ok()?;
    if uses.paths.is_empty() { return None; }
    Some(LoadingFile { canonical: std::fs::canonicalize(path).ok()?, path: path.to_owned(), source, file, lex_diagnostics: Vec::new(), tokens, uses: uses.paths, next_import: 0, body_start: uses.body_start })
}

// Read-only supplemental traversal after an initial lexical error. A failed
// file may expose verified imports before its first error; siblings can still be scanned.
pub(in super::super) fn collect_import_lex_errors(entry: &Path, imports: &PackageImports) -> Vec<ae_span::Diagnostic> {
    const LIMIT: usize = 32;
    let mut visited = HashMap::new();
    let mut diagnostics = Vec::new();
    let mut stack = match begin_file(entry, imports, &mut visited, false, &[]) {
        Ok(Some(frame)) => vec![frame],
        Err(FrontendError::LexDiagnostics(errors)) => {
            let frame = verified_import_prefix(entry, imports, &errors);
            diagnostics.extend(errors);
            match frame { Some(frame) if diagnostics.len() < LIMIT => vec![frame], _ => return diagnostics }
        }
        _ => return diagnostics,
    };
    while let Some(frame) = stack.last_mut() {
        if let Some(import) = frame.uses.get(frame.next_import) {
            frame.next_import += 1;
            let Ok(child) = imports.resolve_import(&frame.path, &frame.canonical, import) else { continue; };
            let canonical = std::fs::canonicalize(&child).ok();
            let was_visited = canonical.as_ref().is_some_and(|path| visited.contains_key(path));
            match begin_file(&child, imports, &mut visited, false, &stack) {
                Ok(Some(next)) => stack.push(next),
                Ok(None) => {},
                Err(error) => {
                    let partial = match &error {
                        FrontendError::LexDiagnostics(errors) => verified_import_prefix(&child, imports, errors),
                        _ => None,
                    };
                    let errors = match error {
                        FrontendError::LexDiagnostics(errors) | FrontendError::Diagnostics(errors) => errors,
                        FrontendError::Diagnostic(error) => vec![error],
                        FrontendError::Legacy(message) => vec![ae_span::Diagnostic {
                            code: None, message, primary: None, secondary: Vec::new(), suggestions: Vec::new(),
                        }],
                    };
                    diagnostics.extend(errors.into_iter().take(LIMIT - diagnostics.len()));
                    if diagnostics.len() == LIMIT { break; }
                    if let Some(frame) = partial {
                        stack.push(frame);
                        continue;
                    }
                    // Only mark a newly encountered failed file. A cycle points to
                    // an active frame and must not change that frame's state.
                    if !was_visited
                        && let Some(canonical) = canonical { visited.insert(canonical, ModuleState::Loaded); }
                }
            }
        } else {
            let frame = stack.pop().expect("stack is nonempty");
            visited.insert(frame.canonical, ModuleState::Loaded);
        }
    }
    diagnostics
}

pub fn check_path_diagnostic(path: &Path) -> Result<(), FrontendError> {
    check_path_diagnostic_with_imports(path, &PackageImports::new())
}

pub fn check_path_diagnostic_with_imports(path: &Path, imports: &PackageImports) -> Result<(), FrontendError> {
    match load_program_full(path, true, imports) {
        Err(FrontendError::LexDiagnostics(first)) => {
            let recovered = collect_import_lex_errors(path, imports);
            if recovered.len() > first.len() && recovered.starts_with(&first) {
                Err(FrontendError::LexDiagnostics(recovered))
            } else {
                Err(FrontendError::LexDiagnostics(first))
            }
        }
        other => {
            let loaded = other?;
            super::super::mir_pure::checked_program_bodies(
                &loaded.program,
                ae_mir::OptimizationScope::Program,
            )?;
            Ok(())
        }
    }
}

/// A stable, platform-independent description of the import graph and every
/// module's public interface. Function bodies, comments and local variables
/// are deliberately absent: changing one must not change any interface hash.
/// This is a diagnosis and planning tool for package-level incrementality; it
/// does not yet participate in a cache decision, because the backend still
/// emits one translation unit per program.
pub fn describe_path(entry: &Path) -> Result<String, String> {
    let loaded = load_program_full(entry, false, &PackageImports::new())?;
    let Loaded { program, shared, generics, modules } = loaded;
    let Program { structs, enums, ctx, .. } = program;
    let mut lines = Vec::new();
    let mut all = Vec::new();
    for module in &modules {
        let mut items: Vec<String> = Vec::new();
        for (name, sig) in &shared {
            if sig.file != module.raw || !sig.public { continue; }
            let params = sig.params.iter().map(|t| t.name(&ctx)).collect::<Vec<_>>().join(", ");
            items.push(format!("fn {name}({params}) -> {}", sig.ret.name(&ctx)));
        }
        for def in &structs {
            if def.file != module.raw || !def.public { continue; }
            let fields = def.fields.iter().map(|(n, t)| format!("{n}: {}", t.name(&ctx))).collect::<Vec<_>>().join(", ");
            items.push(format!("struct {} {{ {fields} }}", def.name));
        }
        for def in &enums {
            if def.file != module.raw || !def.public { continue; }
            let variants = def.variants.iter().map(|(name, fields)| {
                let payload = fields.iter().map(|t| t.name(&ctx)).collect::<Vec<_>>().join(", ");
                format!("{name}({payload})")
            }).collect::<Vec<_>>().join(", ");
            items.push(format!("enum {} {{ {variants} }}", def.name));
        }
        for def in &generics.fn_defs {
            if def.file != module.raw || !def.public { continue; }
            let params = def.params.iter().zip(&def.bounds)
                .map(|(n, bounds)| format!("{n}: {}", bounds.iter().map(|b| b.name()).collect::<Vec<_>>().join(" + ")))
                .collect::<Vec<_>>().join(", ");
            items.push(format!("generic fn {}[{params}]", def.name));
        }
        for def in &generics.defs {
            if def.file != module.raw || !def.public { continue; }
            items.push(format!("generic enum {}[{}]", def.name, def.params.join(", ")));
        }
        for def in &generics.struct_defs {
            if def.file != module.raw || !def.public { continue; }
            items.push(format!("generic struct {}[{}]", def.name, def.params.join(", ")));
        }
        items.sort();
        let digest = crate::sha256::hex(items.join("\n").as_bytes());
        let short = digest[..16].to_owned();
        all.push(format!("{} {short}", module.label));
        lines.push(format!("module {}", module.label));
        lines.push(format!("  interface {short}"));
        lines.push(format!("  exports {}", items.len()));
        for used in &module.uses { lines.push(format!("  uses {used}")); }
    }
    all.sort();
    lines.push(format!("fingerprint {}", crate::sha256::hex(all.join("\n").as_bytes())[..16].to_owned()));
    Ok(lines.join("\n") + "\n")
}
