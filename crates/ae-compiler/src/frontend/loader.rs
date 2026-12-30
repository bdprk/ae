use super::*;
use ae_syntax::module::parse_use_headers;

pub use ae_hir::PackageImports;

#[allow(dead_code, clippy::too_many_arguments)] // exercised by in-memory unit tests
pub(super) fn parse_source(file: &str, source: &str, shared: &mut SharedFunctions, structs: &mut Vec<StructDef>, struct_names: &mut HashMap<String, usize>, enums: &mut Vec<EnumDef>, enum_names: &mut HashMap<String, usize>, generics: &mut Generics, ctx: &mut CompileContext, next_id: &mut usize) -> Result<Vec<Function>, FrontendDiagnostic> {
    let tokens = Rc::new(ae_syntax::lex_diagnostic(source)?);
    let uses = parse_use_headers(file, source, tokens.as_ref())?;
    if !uses.paths.is_empty() {
        return Err(ae_syntax::diagnostic(file, source, 0, "'use' is only supported when compiling a source file"));
    }
    let mut p = make_parser(file, source, tokens, shared, structs, struct_names, enums, enum_names, generics, ctx);
    let declarations = p.collect_functions(next_id, uses.body_start)?;
    let functions = p.program(&declarations)?;
    if functions.iter().filter(|f| f.is_main).count() != 1 {
        return Err(ae_syntax::diagnostic(file, source, 0, "missing main function"));
    }
    Ok(functions)
}

/// One source file in the import graph. `raw` matches the `file` field stored
/// on declarations; `label` is a platform-independent name for reports; `path`
/// is where the file was read from and `digest` is the content hash the build
/// cache later re-checks without re-parsing anything.
struct ModuleInfo { raw: String, label: String, path: std::path::PathBuf, digest: String, uses: Vec<String> }

/// Source diagnostics retain structured locations; loader and other errors
/// that have no source location still use the legacy text representation.
pub use ae_span::Diagnostic as FrontendDiagnostic;
#[derive(Debug)]
pub enum FrontendError {
    Diagnostic(ae_span::Diagnostic),
    Diagnostics(Vec<ae_span::Diagnostic>),
    LexDiagnostics(Vec<ae_span::Diagnostic>),
    Legacy(String),
}
impl From<String> for FrontendError {
    fn from(value: String) -> Self { Self::Legacy(value) }
}
impl From<FrontendError> for String {
    fn from(value: FrontendError) -> Self {
        match value {
            FrontendError::Diagnostic(d) => d.to_string(),
            FrontendError::Diagnostics(ds) | FrontendError::LexDiagnostics(ds) => ds.into_iter().next().map_or_else(|| "compilation error".to_owned(), |d| d.to_string()),
            FrontendError::Legacy(s) => s,
        }
    }
}

fn module_label(path: &Path, root: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

#[derive(Clone, Copy)]
enum ModuleState { Loading, Loaded }

pub(super) struct RecoveryState {
    functions: SharedFunctions,
    pub(super) structs: Vec<StructDef>,
    struct_names: HashMap<String, usize>,
    pub(super) enums: Vec<EnumDef>,
    enum_names: HashMap<String, usize>,
    generics: Generics,
    pub(super) ctx: CompileContext,
    ids: Vec<usize>,
}
impl RecoveryState {
    pub(super) fn capture(parser: &Parser<'_>) -> Self {
        Self { functions: parser.tables.functions.clone(), structs: parser.tables.structs.clone(),
            struct_names: parser.tables.struct_names.clone(), enums: parser.tables.enums.clone(),
            enum_names: parser.tables.enum_names.clone(), generics: parser.tables.generics.clone(), ctx: parser.tables.ctx.clone(), ids: parser.tables.id_order.clone() }
    }

    fn check_bodies(&self, file: &str, source: &str, tokens: Rc<Vec<Token>>) -> Vec<ae_span::Diagnostic> {
        let mut result = Vec::new();
        let (mut depth, mut id_index) = (0usize, 0usize);
        let (mut pending_impl, mut impl_depth) = (false, None);
        for (index, token) in tokens.iter().enumerate() {
            match &token.kind {
                Kind::Impl if depth == 0 => pending_impl = true,
                Kind::LBrace => {
                    depth += 1;
                    if pending_impl { impl_depth = Some(depth); pending_impl = false; }
                }
                Kind::RBrace => {
                    if impl_depth == Some(depth) { impl_depth = None; }
                    depth = depth.saturating_sub(1);
                }
                Kind::Fn if depth == 0 || impl_depth == Some(depth) => {
                    let Some(Token { kind: Kind::Ident(name), .. }) = tokens.get(index + 1) else { return Vec::new() };
                    if matches!(tokens.get(index + 2).map(|t| &t.kind), Some(Kind::LBracket)) { continue; }
                    if !matches!(tokens.get(index + 2).map(|t| &t.kind), Some(Kind::LParen)) { return Vec::new(); }
                    let Some(&id) = self.ids.get(id_index) else { return Vec::new() };
                    id_index += 1;
                    let mut replay_tokens = Rc::clone(&tokens);
                    loop {
                        let (mut functions, mut structs, mut struct_names, mut enums, mut enum_names, mut generics, mut ctx) =
                            (self.functions.clone(), self.structs.clone(), self.struct_names.clone(), self.enums.clone(), self.enum_names.clone(), self.generics.clone(), self.ctx.clone());
                        let mut parser = make_parser(file, source, Rc::clone(&replay_tokens), &mut functions, &mut structs, &mut struct_names, &mut enums, &mut enum_names, &mut generics, &mut ctx);
                        parser.cursor.pos = index + 2;
                        let diagnostic = match parser.function_rest(depth == 0 && name == "main", id) {
                            Ok(_) => break,
                            Err(diagnostic) => diagnostic,
                        };
                        let replacement = independent_unknown_expression(&replay_tokens, &diagnostic);
                        if !result.contains(&diagnostic) { result.push(diagnostic); }
                        if result.len() == 32 { break; }
                        let Some((replacement, literal)) = replacement else { break };
                        Rc::make_mut(&mut replay_tokens)[replacement].kind = literal;
                    }
                    if result.len() == 32 { break; }
                }
                _ => {}
            }
        }
        if id_index != self.ids.len() && result.len() < 32 { return Vec::new(); }
        result
    }

    pub(super) fn recover_functions(&self, file: &str, source: &str, tokens: Rc<Vec<Token>>) -> (Vec<ae_span::Diagnostic>, Vec<Function>) {
        let mut diagnostics = Vec::new();
        let mut functions = Vec::new();
        let (mut depth, mut id_index) = (0usize, 0usize);
        let (mut pending_impl, mut impl_depth) = (false, None);
        for (index, token) in tokens.iter().enumerate() {
            match &token.kind {
                Kind::Impl if depth == 0 => pending_impl = true,
                Kind::LBrace => {
                    depth += 1;
                    if pending_impl { impl_depth = Some(depth); pending_impl = false; }
                }
                Kind::RBrace => {
                    if impl_depth == Some(depth) { impl_depth = None; }
                    depth = depth.saturating_sub(1);
                }
                Kind::Fn if depth == 0 || impl_depth == Some(depth) => {
                    let Some(Token { kind: Kind::Ident(name), .. }) = tokens.get(index + 1) else { break };
                    if matches!(tokens.get(index + 2).map(|t| &t.kind), Some(Kind::LBracket)) { continue; }
                    if !matches!(tokens.get(index + 2).map(|t| &t.kind), Some(Kind::LParen)) { break; }
                    let Some(&id) = self.ids.get(id_index) else { break };
                    id_index += 1;
                    let mut replay_tokens = Rc::clone(&tokens);
                    loop {
                        let (mut functions_tbl, mut structs, mut struct_names, mut enums, mut enum_names, mut generics, mut ctx) =
                            (self.functions.clone(), self.structs.clone(), self.struct_names.clone(), self.enums.clone(), self.enum_names.clone(), self.generics.clone(), self.ctx.clone());
                        let mut parser = make_parser(file, source, Rc::clone(&replay_tokens), &mut functions_tbl, &mut structs, &mut struct_names, &mut enums, &mut enum_names, &mut generics, &mut ctx);
                        parser.cursor.pos = index + 2;
                        match parser.function_rest(depth == 0 && name == "main", id) {
                            Ok(function) => {
                                functions.push(function);
                                break;
                            }
                            Err(diagnostic) => {
                                let replacement = independent_unknown_expression(&replay_tokens, &diagnostic);
                                if !diagnostics.contains(&diagnostic) { diagnostics.push(diagnostic); }
                                if diagnostics.len() == 32 { break; }
                                let Some((replacement, literal)) = replacement else { break };
                                Rc::make_mut(&mut replay_tokens)[replacement].kind = literal;
                            }
                        }
                    }
                    if diagnostics.len() == 32 { break; }
                }
                _ => {}
            }
        }
        (diagnostics, functions)
    }
}

// Replaying these bare unknown expressions with a literal adds no bindings,
// moves, or borrows. The parser checks both branches regardless of the literal.
// Complex expressions and diagnostics without exact token spans are not altered.
fn independent_unknown_expression(tokens: &[Token], diagnostic: &ae_span::Diagnostic) -> Option<(usize, Kind)> {
    if diagnostic.code.as_deref() != Some("E0101") { return None; }
    let range = &diagnostic.primary.as_ref()?.span.range;
    let index = tokens.iter().position(|token| token.offset == range.start && token.end == range.end)?;
    if !matches!(tokens[index].kind, Kind::Ident(_)) { return None; }
    if index >= 2 && matches!(tokens[index - 1].kind, Kind::LParen)
        && matches!(tokens.get(index + 1).map(|token| &token.kind), Some(Kind::RParen))
        && matches!(tokens.get(index + 2).map(|token| &token.kind), Some(Kind::Semi)) {
        return match tokens[index - 2].kind {
            Kind::Print => Some((index, Kind::Number(0))),
            Kind::Assert => Some((index, Kind::True)),
            _ => None,
        };
    }
    if index >= 1 && matches!(tokens[index - 1].kind, Kind::If | Kind::While)
        && matches!(tokens.get(index + 1).map(|token| &token.kind), Some(Kind::LBrace)) {
        return Some((index, Kind::True));
    }
    None
}

struct LoadingFile {
    canonical: std::path::PathBuf,
    path: std::path::PathBuf,
    source: String,
    file: String,
    // Lexical diagnostics the lexer repaired before producing its stream:
    // empty for a clean file. Only the entry file parses through them;
    // imports keep the verified-prefix behavior.
    lex_diagnostics: Vec<ae_span::Diagnostic>,
    tokens: Rc<Vec<Token>>,
    uses: Vec<String>,
    next_import: usize,
    body_start: usize,
}

fn begin_file(path: &Path, imports: &PackageImports, visited: &mut HashMap<std::path::PathBuf, ModuleState>, entry: bool, stack: &[LoadingFile]) -> Result<Option<LoadingFile>, FrontendError> {
    begin_canonical_file(path, canonical_module(path)?, imports, visited, entry, stack)
}

fn canonical_module(path: &Path) -> Result<std::path::PathBuf, FrontendError> {
    path.canonicalize().map_err(|e| format!("cannot open {}: {e}", path.display()).into())
}

fn begin_canonical_file(
    path: &Path,
    canonical: std::path::PathBuf,
    imports: &PackageImports,
    visited: &mut HashMap<std::path::PathBuf, ModuleState>,
    entry: bool,
    stack: &[LoadingFile],
) -> Result<Option<LoadingFile>, FrontendError> {
    match visited.get(&canonical) {
        Some(ModuleState::Loading) => {
            let start = stack.iter().position(|frame| frame.canonical == canonical)
                .expect("loading modules are on the active stack");
            let root = stack[0].path.parent().unwrap_or(Path::new(""));
            let cycle = stack[start..].iter().chain(std::iter::once(&stack[start]))
                .map(|frame| module_label(&frame.path, root)).collect::<Vec<_>>().join(" -> ");
            return Err(format!("circular import: {cycle}").into());
        }
        Some(ModuleState::Loaded) => return Ok(None),
        None => { visited.insert(canonical.clone(), ModuleState::Loading); }
    }
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file = path.display().to_string();
    let spell = |mut diagnostics: Vec<ae_span::Diagnostic>| {
        for diagnostic in &mut diagnostics {
            if let Some(label) = &mut diagnostic.primary { label.span.file = Some(file.clone()); }
        }
        diagnostics
    };
    // A lexical error does not end checking: when the lexer *repaired* the
    // stream (skipped characters, capped diagnostics) and the entry file has
    // no imports, it parses through so body errors in other functions are
    // reported beside the lexical ones. An import-bearing file keeps the
    // verified-prefix behavior — sibling modules are still checked even
    // though this file's stream is damaged — and a partial stream, or any
    // lexical error in an imported file, ends the pass here.
    let mut lex_diagnostics = Vec::new();
    let (owned_tokens, recovered_diagnostics) = match ae_syntax::lex_recovered(&source) {
        ae_syntax::LexOutcome::Clean(tokens) => (tokens, None),
        ae_syntax::LexOutcome::Recovered(tokens, diagnostics) => (tokens, Some(diagnostics)),
        ae_syntax::LexOutcome::Fatal(diagnostics) => return Err(FrontendError::LexDiagnostics(spell(diagnostics))),
    };
    imports.check_unsafe_policy(&canonical, &file, &source, &owned_tokens)
        .map_err(FrontendError::Diagnostic)?;
    let tokens = Rc::new(owned_tokens);
    let uses = imports.parse_headers(path, &file, &source, &tokens).map_err(FrontendError::Diagnostic)?;
    if let Some(diagnostics) = recovered_diagnostics {
        if entry && uses.paths.is_empty() {
            lex_diagnostics = spell(diagnostics);
        } else {
            return Err(FrontendError::LexDiagnostics(spell(diagnostics)));
        }
    }
    Ok(Some(LoadingFile { canonical, path: path.to_owned(), source, file, lex_diagnostics, tokens, uses: uses.paths, next_import: 0, body_start: uses.body_start }))
}

mod incremental;
pub use incremental::{CheckReuse, check_incremental};

fn walk_modules(
    path: &Path,
    imports: &PackageImports,
    visit: impl FnMut(LoadingFile) -> Result<(), FrontendError>,
) -> Result<(), FrontendError> {
    walk_module_graph(path, imports, |_, _| {}, visit)
}

/// Observe every resolved edge, including imports of already visited modules.
/// Module bodies are still visited only once, in dependency order.
fn walk_module_graph(
    path: &Path,
    imports: &PackageImports,
    mut edge: impl FnMut(&Path, &Path),
    mut visit: impl FnMut(LoadingFile) -> Result<(), FrontendError>,
) -> Result<(), FrontendError> {
    let mut visited = HashMap::new();
    let Some(first) = begin_file(path, imports, &mut visited, true, &[])? else { return Ok(()) };
    let mut stack = vec![first];
    while let Some(frame) = stack.last_mut() {
        if let Some(import) = frame.uses.get(frame.next_import) {
            frame.next_import += 1;

            let child = imports.resolve_import(&frame.path, &frame.canonical, import)?;
            let canonical = canonical_module(&child)?;
            edge(&frame.canonical, &canonical);
            if let Some(next) = begin_canonical_file(&child, canonical, imports, &mut visited, false, &stack)? {
                stack.push(next);
            }
            continue;
        }
        let frame = stack.pop().expect("stack is nonempty");
        visited.insert(frame.canonical.clone(), ModuleState::Loaded);
        visit(frame)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn load_file(path: &Path, root: &Path, imports: &PackageImports, mut snapshot: Option<&mut incremental::Snapshot>, shared: &mut SharedFunctions, structs: &mut Vec<StructDef>, struct_names: &mut HashMap<String, usize>, enums: &mut Vec<EnumDef>, enum_names: &mut HashMap<String, usize>, generics: &mut Generics, ctx: &mut CompileContext, next_id: &mut usize, out: &mut Vec<Vec<Function>>, mains: &mut usize, modules: &mut Vec<ModuleInfo>, recover: bool) -> Result<(), FrontendError> {
    walk_modules(path, imports, |frame| {
        let package_edition = ctx.package_imports().edition_for(&frame.path);
        let edition = ctx.edition_for(&frame.path);
        ctx.set_current_edition(edition);
        if package_edition.is_some() || edition.requires_canonical_containers() {
            let body = &frame.tokens[frame.body_start..];
            if let Some((token, replacement)) = ae_syntax::module::legacy_containers(body).next() {
                if edition.requires_canonical_containers() {
                    let spelling = &frame.source[token.offset..token.end];
                    let hint = if replacement == "Vec" { "Vec[T] / Vec[...]" } else { "Map[K, V]" };
                    let fix = if edition == Edition::E2027 { "--edition 2027" } else { "--migrate" };
                    return Err(FrontendError::Diagnostic(ae_syntax::diagnostic(
                        &frame.file, &frame.source, token.offset,
                        &format!("the lowercase '{spelling}' spelling is not available in edition {}; write {hint} (run `ae fix {fix}` to rewrite old sources)", edition.name()),
                    )));
                }
                ctx.emitted_warning = true;
                eprintln!("ae: warning: {}: lowercase container spellings are deprecated; use Vec[T]/Map[K, V] and edition 2026", frame.file);
            }
        }
        let mut parser = make_parser(&frame.file, &frame.source, Rc::clone(&frame.tokens), shared, structs, struct_names, enums, enum_names, generics, ctx);
        let declarations = match parser.collect_functions(next_id, frame.body_start) {
            Ok(declarations) => declarations,
            Err(first) if recover => {
                let syntax = ae_syntax::declaration::recover_declaration_tokens(
                    &frame.file, &frame.source, &frame.tokens, frame.body_start,
                );
                let mut diagnostics = frame.lex_diagnostics.clone();
                let first_matches_syntax = syntax.diagnostics.first() == Some(&first);
                diagnostics.push(first);
                if first_matches_syntax {
                    let remaining = 32usize.saturating_sub(diagnostics.len());
                    diagnostics.extend(syntax.diagnostics.into_iter().skip(1).take(remaining));
                }
                if diagnostics.len() == 1 {
                    return Err(FrontendError::Diagnostic(diagnostics.pop().unwrap()));
                }
                return Err(FrontendError::Diagnostics(diagnostics));
            }
            Err(first) => return Err(FrontendError::Diagnostic(first)),
        };
        let digest = crate::sha256::hex(frame.source.as_bytes());
        if let Some(cache) = snapshot.as_deref_mut() {
            cache.record(&frame, &digest, &declarations);
        }
        let snapshot = recover.then(|| RecoveryState::capture(&parser));
        let functions = match parser.program(&declarations) {
            Ok(functions) => functions,
            Err(first) => {
                let mut diagnostics = Vec::new();
                diagnostics.extend(frame.lex_diagnostics.clone());
                if let Some(snapshot) = snapshot {
                    let bodies = snapshot.check_bodies(&frame.file, &frame.source, Rc::clone(&frame.tokens));
                    if bodies.first() == Some(&first) && bodies.len() > 1 {
                        diagnostics.extend(bodies);
                        return Err(FrontendError::Diagnostics(diagnostics));
                    }
                }
                if !diagnostics.is_empty() {
                    diagnostics.push(first);
                    return Err(FrontendError::Diagnostics(diagnostics));
                }
                return Err(FrontendError::Diagnostic(first));
            }
        };
        // A repaired lexical error is still an error: the program never
        // checks clean while a character was skipped.
        if !frame.lex_diagnostics.is_empty() {
            return Err(FrontendError::Diagnostics(frame.lex_diagnostics.clone()));
        }
        *mains += functions.iter().filter(|f| f.is_main).count();
        out.push(functions);
        modules.push(ModuleInfo {
            raw: frame.file,
            label: module_label(&frame.path, root),
            path: frame.path.clone(),
            digest,
            uses: frame.uses.iter().map(|u| u.replace('\\', "/")).collect(),
        });
        Ok(())
    })
}

pub(super) struct Loaded {
    pub(super) program: Program,
    shared: SharedFunctions,
    generics: Generics,
    modules: Vec<ModuleInfo>,
}

pub(super) fn load_program_full(entry: &Path, recover: bool, imports: &PackageImports) -> Result<Loaded, FrontendError> {
    load_program_recording(entry, recover, imports, None)
}

fn load_program_recording(entry: &Path, recover: bool, imports: &PackageImports, snapshot: Option<&mut incremental::Snapshot>) -> Result<Loaded, FrontendError> {
    let root = entry.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut shared: SharedFunctions = HashMap::new();
    let mut structs: Vec<StructDef> = prelude_payload_structs();
    let mut struct_names: HashMap<String, usize> = HashMap::new();
    // Prelude result types are registered first, so their ids are stable.
    let (mut enums, mut enum_names) = prelude_enums();
    let mut generics = prelude_generics();
    let mut ctx = CompileContext::with_package_imports(imports.clone());
    // P2.4: the flat-payload preset families are the `Result[p, string]`
    // instantiations; seed the cache so both spellings name one type.
    types::seed_preset_result_instantiations(&mut generics, &enum_names, &ctx);
    let mut next_id = 0usize;
    let mut files = Vec::new();
    let mut mains = 0usize;
    let mut modules = Vec::new();
    load_file(entry, root, imports, snapshot, &mut shared, &mut structs, &mut struct_names, &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id, &mut files, &mut mains, &mut modules, recover)?;
    if mains != 1 { return Err(format!("program must define exactly one main function (found {mains})").into()); }
    let program = Program { files, structs, enums, ctx };
    // The CFG move walk re-derives the parser's move verdicts on the graph.
    // It runs on accepted programs only, so a violation means the parser's
    // single-pass rules and the dataflow disagree — an internal error, never
    // a user-facing diagnostic.
    let _ = (&shared, &generics);
    Ok(Loaded { program, shared, generics, modules })
}

pub(super) fn load_program_with_imports(entry: &Path, imports: &PackageImports) -> Result<Program, String> {
    load_program_full(entry, false, imports).map(|loaded| loaded.program).map_err(Into::into)
}

/// One file of the import graph, identified well enough for a build cache to
/// re-check it without re-parsing: the path it was read from, a stable label,
/// and the hash of the exact bytes that were compiled.
pub struct SourceUnit { pub label: String, pub path: std::path::PathBuf, pub digest: String }

/// The program plus the source units it was built from. The caller gets both in
/// one pass so a cache never has to walk the import graph a second time.
pub(super) fn load_with_units_and_imports(entry: &Path, imports: &PackageImports) -> Result<(Program, Vec<SourceUnit>), FrontendError> {
    let loaded = load_program_full(entry, false, imports)?;
    let units = loaded.modules.iter().map(|module| SourceUnit {
        label: module.label.clone(),
        path: module.path.clone(),
        digest: module.digest.clone(),
    }).collect();
    Ok((loaded.program, units))
}

mod checking;
pub use checking::*;

#[cfg(test)]
mod tests;
