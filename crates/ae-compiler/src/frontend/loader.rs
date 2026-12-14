use super::*;
use ae_syntax::module::parse_use_headers;
use std::path::PathBuf;

// Leading `use "path";` headers. Parsed from tokens before the Parser owns
// the shared function table, so imports can be loaded depth-first.
//
// Besides the alias maps, each package source root records its language
// edition (roadmap D3): a 2026 package parses with the canonical container
// grammar while a 0.x dependency keeps its legacy spelling.
#[derive(Debug, Clone, Default)]
pub struct PackageImports {
    aliases: std::collections::BTreeMap<PathBuf, std::collections::BTreeMap<String, PathBuf>>,
    editions: std::collections::BTreeMap<PathBuf, Edition>,
}

impl PackageImports {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_package(&mut self, root: PathBuf, aliases: std::collections::BTreeMap<String, PathBuf>, edition: Edition) {
        self.editions.insert(root.clone(), edition);
        self.aliases.insert(root, aliases);
    }

    fn is_empty(&self) -> bool {
        self.aliases.is_empty() && self.editions.is_empty()
    }

    /// The edition of the package whose source root contains `path`; the
    /// longest matching root wins so nested package directories behave.
    pub fn edition_for(&self, path: &Path) -> Option<Edition> {
        // Only the canonical path decides: an import written as
        // `src/../../../../std/...` lexically starts with the package root but
        // is not inside it, and must keep the imported module's own edition.
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.editions.iter()
            .filter(|(root, _)| canonical.starts_with(root))
            .max_by_key(|(root, _)| root.components().count())
            .map(|(_, edition)| *edition)
    }

    fn resolve(&self, canonical: &Path, alias: &str) -> Option<PathBuf> {
        self.aliases.iter()
            .filter(|(root, _)| canonical.starts_with(root))
            .max_by_key(|(root, _)| root.components().count())
            .and_then(|(_, aliases)| aliases.get(alias))
            .cloned()
    }
}

fn resolve_import(file: &Path, canonical: &Path, import: &str, imports: &PackageImports) -> Result<PathBuf, FrontendError> {
    let Some(alias) = import.strip_prefix('@') else {
        let relative = file.parent().unwrap_or(Path::new(".")).join(import);
        // `use "std/..."` may name the standard library from any project: a
        // file-relative import wins when it exists, then AE_STD or the
        // installation layout (a `std/core` directory beside or above the
        // compiler binary) supplies the root. Everything else stays
        // file-relative, exactly as before.
        if !relative.exists()
            && let Some(rest) = import.strip_prefix("std/")
        {
            for root in standard_library_roots() {
                let candidate = root.join(rest);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
        return Ok(relative);
    };
    if imports.is_empty() {
        return Ok(file.parent().unwrap_or(Path::new(".")).join(import));
    }
    imports.resolve(canonical, alias)
        .ok_or_else(|| FrontendError::Legacy(format!("{}: unknown package dependency '{alias}'", file.display())))
}

/// Standard-library roots, in lookup order: `AE_STD` (the directory that
/// contains `core/`), then the install/repository layout discovered from the
/// running compiler binary. A compiler shipped as `<prefix>/bin/ae` finds
/// `<prefix>/std/core`; a checkout build under `_cache/...` finds `ae/std/core`.
fn standard_library_roots() -> Vec<PathBuf> {
    static EXE_STD_ROOT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let mut roots = Vec::with_capacity(2);
    if let Some(dir) = std::env::var_os("AE_STD") {
        let root = PathBuf::from(dir);
        if root.join("core").is_dir() {
            roots.push(root);
        }
    }
    let exe_root = EXE_STD_ROOT.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        let mut current = exe.parent().map(Path::to_path_buf);
        for _ in 0..8 {
            let dir = current?;
            if dir.join("std/core").is_dir() {
                return Some(dir.join("std"));
            }
            if dir.join("ae/std/core").is_dir() {
                return Some(dir.join("ae/std"));
            }
            current = dir.parent().map(Path::to_path_buf);
        }
        None
    });
    if let Some(root) = exe_root {
        roots.push(root.clone());
    }
    roots
}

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

struct RecoveryState {
    functions: SharedFunctions,
    structs: Vec<StructDef>,
    struct_names: HashMap<String, usize>,
    enums: Vec<EnumDef>,
    enum_names: HashMap<String, usize>,
    generics: Generics,
    ctx: CompileContext,
    ids: Vec<usize>,
}
impl RecoveryState {
    fn capture(parser: &Parser<'_>) -> Self {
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

fn begin_file(path: &Path, visited: &mut HashMap<std::path::PathBuf, ModuleState>, entry: bool, stack: &[LoadingFile]) -> Result<Option<LoadingFile>, FrontendError> {
    let canonical = std::fs::canonicalize(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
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
    let tokens = Rc::new(owned_tokens);
    let uses = parse_use_headers(&file, &source, tokens.as_ref()).map_err(FrontendError::Diagnostic)?;
    if let Some(diagnostics) = recovered_diagnostics {
        if entry && uses.paths.is_empty() {
            lex_diagnostics = spell(diagnostics);
        } else {
            return Err(FrontendError::LexDiagnostics(spell(diagnostics)));
        }
    }
    Ok(Some(LoadingFile { canonical, path: path.to_owned(), source, file, lex_diagnostics, tokens, uses: uses.paths, next_import: 0, body_start: uses.body_start }))
}

#[allow(clippy::too_many_arguments)]
fn load_file(path: &Path, root: &Path, visited: &mut HashMap<std::path::PathBuf, ModuleState>, shared: &mut SharedFunctions, structs: &mut Vec<StructDef>, struct_names: &mut HashMap<String, usize>, enums: &mut Vec<EnumDef>, enum_names: &mut HashMap<String, usize>, generics: &mut Generics, ctx: &mut CompileContext, next_id: &mut usize, out: &mut Vec<Vec<Function>>, mains: &mut usize, modules: &mut Vec<ModuleInfo>, recover: bool) -> Result<(), FrontendError> {
    let Some(first) = begin_file(path, visited, true, &[])? else { return Ok(()) };
    let mut stack = vec![first];
    while let Some(frame) = stack.last_mut() {
        if let Some(import) = frame.uses.get(frame.next_import) {
            frame.next_import += 1;

            let child = resolve_import(&frame.path, &frame.canonical, import, ctx.package_imports())?;
            if let Some(next) = begin_file(&child, visited, false, &stack)? { stack.push(next); }
            continue;
        }
        let frame = stack.pop().expect("stack is nonempty");
        let package_edition = ctx.package_imports().edition_for(&frame.path);
        let edition = ctx.edition_for(&frame.path);
        ctx.set_current_edition(edition);
        // D3: a 0.x package keeps the lowercase spellings but is told once
        // per source file that the 1.0 spelling exists.
        if package_edition == Some(Edition::Legacy) {
            let lower = frame.tokens.iter().enumerate().find(|(index, token)| match &token.kind {
                Kind::Ident(name) if name == "vec" => true,
                Kind::Ident(name) if name == "map" => frame.tokens.get(index + 1).is_some_and(|next| next.kind == Kind::LBracket),
                _ => false,
            });
            if lower.is_some() {
                eprintln!("ae: warning: {}: lowercase container spellings are deprecated; use Vec[T]/Map[K, V] and edition 2026", frame.file);
            }
        }
        if edition.requires_canonical_containers() {
            // One grammar rule covers both type spellings and vector literals:
            // in edition 2026 the token `vec` (and `map[`) must be written in
            // its canonical form. Comments and strings never produce Ident
            // tokens, so this is exact for source text.
            let bad = frame.tokens.iter().enumerate().find(|(index, token)| match &token.kind {
                Kind::Ident(name) if name == "vec" => true,
                Kind::Ident(name) if name == "map" => frame.tokens.get(index + 1).is_some_and(|next| next.kind == Kind::LBracket)
                    && {
                        // A type argument list has a top-level comma; an index
                        // expression on a variable named `map` does not.
                        let mut depth = 0usize;
                        let mut comma = false;
                        for candidate in &frame.tokens[index + 1..] {
                            match candidate.kind {
                                Kind::LBracket => depth += 1,
                                Kind::RBracket => {
                                    depth = depth.saturating_sub(1);
                                    if depth == 0 { break; }
                                }
                                Kind::Comma if depth == 1 => comma = true,
                                _ => {}
                            }
                        }
                        comma
                    },
                _ => false,
            });
            if let Some((_, token)) = bad {
                let spelling = match &token.kind { Kind::Ident(name) => name.as_str(), _ => "container" };
                let hint = if spelling == "vec" { "Vec[T] / Vec[...]" } else { "Map[K, V]" };
                return Err(FrontendError::Diagnostic(ae_syntax::diagnostic(&frame.file, &frame.source, token.offset,
                    &format!("the lowercase '{spelling}' spelling is not available in edition 2026; write {hint} (run `ae fix --migrate` to rewrite old sources)"))));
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
            digest: crate::sha256::hex(frame.source.as_bytes()),
            uses: frame.uses.iter().map(|u| u.replace('\\', "/")).collect(),
        });
        visited.insert(frame.canonical, ModuleState::Loaded);
    }
    Ok(())
}

struct Loaded {
    program: Program,
    shared: SharedFunctions,
    generics: Generics,
    modules: Vec<ModuleInfo>,
}

fn load_program_full(entry: &Path, recover: bool, imports: &PackageImports) -> Result<Loaded, FrontendError> {
    let root = entry.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut visited = HashMap::new();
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
    load_file(entry, root, &mut visited, &mut shared, &mut structs, &mut struct_names, &mut enums, &mut enum_names, &mut generics, &mut ctx, &mut next_id, &mut files, &mut mains, &mut modules, recover)?;
    if mains != 1 { return Err(format!("program must define exactly one main function (found {mains})").into()); }
    let program = Program { files, structs, enums, ctx };
    // The CFG move walk re-derives the parser's move verdicts on the graph.
    // It runs on accepted programs only, so a violation means the parser's
    // single-pass rules and the dataflow disagree — an internal error, never
    // a user-facing diagnostic.
    if let Err(disagreement) = movewalk::verify_program_moves(&program) {
        return Err(disagreement.into());
    }
    // The borrow-region walk computes persistent-borrow liveness per block
    // and verifies no write occurs while a borrow region is live (ADR-0193);
    // the mut lending calls the parser deferred are part of the same rule.
    if let Err(disagreement) = borrowscope::verify_program_borrows(&program, &borrowscope::mut_borrow_positions(&shared, &generics)) {
        return Err(disagreement.into());
    }
    Ok(Loaded { program, shared, generics, modules })
}

pub(super) fn load_program(entry: &Path) -> Result<Program, String> {
    load_program_full(entry, false, &PackageImports::new()).map(|loaded| loaded.program).map_err(Into::into)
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

pub fn check_path(path: &Path) -> Result<(), String> {
    check_path_with_imports(path, &PackageImports::new())
}

pub fn check_path_with_imports(path: &Path, imports: &PackageImports) -> Result<(), String> {
    load_program_with_imports(path, imports).map(|_| ())?;
    verify_pure_route(path, imports);
    verify_query_engine(path);
    Ok(())
}

/// M5.3 rehearsal (AE_QUERY_VERIFY=1): the incremental query engine runs its
/// parse/interface/check queries over the entry file and its direct imports,
/// so the engine's dependency recording and fingerprints are exercised on the
/// same sources the compiler accepts. A failure is reported as an internal
/// note naming the file, like the pure-route rehearsal; the default route
/// never pays the cost (an environment variable).
fn verify_query_engine(path: &Path) {
    if std::env::var("AE_QUERY_VERIFY").as_deref() != Ok("1") {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let mut db = ae_query::QueryDb::new();
    let entry = ae_query::FileId(0);
    db.set_source(entry, path.display().to_string(), text);
    let Ok(first) = db.parse_file(entry) else {
        eprintln!("ae: internal: the query engine cannot parse {}", path.display());
        return;
    };
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    for (index, import) in first.imports.iter().enumerate() {
        let resolved = base.join(import);
        let Ok(imported_text) = std::fs::read_to_string(&resolved) else { continue };
        let imported = ae_query::FileId((index + 1) as u32);
        db.set_source(imported, resolved.display().to_string(), imported_text);
        db.register_import(entry, imported);
    }
    if let Err(err) = db.check_file(entry) {
        eprintln!(
            "ae: internal: the query engine disagrees with the accepted program {}: {err}",
            path.display()
        );
    }
}

/// ADR-0243 stage 3 rehearsal: with `AE_PURE_VERIFY=1`, every accepted program
/// must also lower, validate and borrow-check through the pure MIR pipeline.
/// The check is opt-in (an environment variable) so the default route keeps
/// its current cost; a mismatch is reported as an internal error naming the
/// fixture, because at this stage the legacy pass has already accepted the
/// program and the divergence is the pipeline's bug, not the user's.
fn verify_pure_route(path: &Path, imports: &PackageImports) {
    if std::env::var("AE_PURE_VERIFY").as_deref() != Ok("1") {
        return;
    }
    if let Err(err) = super::mir_pure::compile_path_pure_mir_bodies_with_imports(path, imports) {
        eprintln!(
            "ae: internal: the pure MIR checker disagrees with the accepted program {}: {err}",
            path.display()
        );
    }
}

// A lexically invalid file can still expose imports that precede the first
// error. Only use a complete prefix that independently lexes and whose use
// headers parse successfully. This frame is used solely for diagnostics.
fn verified_import_prefix(path: &Path, errors: &[ae_span::Diagnostic]) -> Option<LoadingFile> {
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
    let uses = parse_use_headers(&file, prefix, tokens.as_ref()).ok()?;
    if uses.paths.is_empty() { return None; }
    Some(LoadingFile { canonical: std::fs::canonicalize(path).ok()?, path: path.to_owned(), source, file, lex_diagnostics: Vec::new(), tokens, uses: uses.paths, next_import: 0, body_start: uses.body_start })
}

// Read-only supplemental traversal after an initial lexical error. A failed
// file may expose verified imports before its first error; siblings can still be scanned.
fn collect_import_lex_errors(entry: &Path, imports: &PackageImports) -> Vec<ae_span::Diagnostic> {
    const LIMIT: usize = 32;
    let mut visited = HashMap::new();
    let mut diagnostics = Vec::new();
    let mut stack = match begin_file(entry, &mut visited, false, &[]) {
        Ok(Some(frame)) => vec![frame],
        Err(FrontendError::LexDiagnostics(errors)) => {
            let frame = verified_import_prefix(entry, &errors);
            diagnostics.extend(errors);
            match frame { Some(frame) if diagnostics.len() < LIMIT => vec![frame], _ => return diagnostics }
        }
        _ => return diagnostics,
    };
    while let Some(frame) = stack.last_mut() {
        if let Some(import) = frame.uses.get(frame.next_import) {
            frame.next_import += 1;
            let Ok(child) = resolve_import(&frame.path, &frame.canonical, import, imports) else { continue; };
            let canonical = std::fs::canonicalize(&child).ok();
            let was_visited = canonical.as_ref().is_some_and(|path| visited.contains_key(path));
            match begin_file(&child, &mut visited, false, &stack) {
                Ok(Some(next)) => stack.push(next),
                Ok(None) => {},
                Err(error) => {
                    let partial = match &error {
                        FrontendError::LexDiagnostics(errors) => verified_import_prefix(&child, errors),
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
        other => other.map(|_| ()),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// An import written with `..` may lexically start with the package root
    /// while resolving outside it (the std library is imported this way from a
    /// test package). Only the canonical path may choose the edition.
    #[test]
    fn edition_for_ignores_lexical_dotdot_paths() {
        let base = std::env::temp_dir().join(format!("ae-edition-for-{}", std::process::id()));
        let package_src = base.join("package").join("src");
        let outside = base.join("outside");
        std::fs::create_dir_all(&package_src).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let imported = outside.join("module.ae");
        std::fs::write(&imported, "").unwrap();
        let mut imports = PackageImports::new();
        imports.insert_package(package_src.clone(), Default::default(), Edition::E2026);

        let lexical = package_src.join("../../outside/module.ae");
        assert_eq!(imports.edition_for(&lexical), None);
        assert_eq!(imports.edition_for(&imported), None);
        assert_eq!(imports.edition_for(&package_src.join("main.ae")), Some(Edition::E2026));

        let _ = std::fs::remove_dir_all(base);
    }
}
