use super::*;
use ae_syntax::module::parse_use_headers;
use std::path::PathBuf;

mod std_roots;
use std_roots::{local_std_root, standard_library_roots};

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

/// Plan §5.1 compatibility: a std module merged into a higher-cohesion module
/// keeps its historical import path resolving through this map, so frozen
/// Edition 2026 sources (which may not be modified) never break. Embedded at
/// build time from `spec/std-path-map.txt`; an empty map is a no-op.
fn parse_std_path_map(text: &str) -> std::collections::HashMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let (old, new) = line.split_once("->")?;
            Some((old.trim().to_owned(), new.trim().to_owned()))
        })
        .collect()
}

fn std_path_map() -> &'static std::collections::HashMap<String, String> {
    static MAP: std::sync::OnceLock<std::collections::HashMap<String, String>> = std::sync::OnceLock::new();
    MAP.get_or_init(|| parse_std_path_map(include_str!("../../../../spec/std-path-map.txt")))
}

fn resolve_import(file: &Path, canonical: &Path, import: &str, imports: &PackageImports) -> Result<PathBuf, FrontendError> {
    let Some(alias) = import.strip_prefix('@') else {
        let relative = file.parent().unwrap_or(Path::new(".")).join(import);
        // `use "std/..."` may name the standard library from any project: a
        // file-relative import wins when it exists. A working tree with a
        // package manifest supplies its own std tree next, so a build placed
        // in a shared cache cannot mix two checkouts in one module graph.
        // AE_STD and the installation layout remain the final fallbacks.
        if !relative.exists()
            && let Some(rest) = import.strip_prefix("std/")
        {
            if let Some(root) = local_std_root(file.parent().unwrap_or(Path::new(".")))
                && root.join(rest).is_file()
            {
                return Ok(root.join(rest));
            }
            for root in standard_library_roots() {
                let candidate = root.join(rest);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
            // Plan §5.1: the historical path may have been merged away; the
            // compatibility map redirects it to the merged module. This only
            // fires once the physical path is gone, so it never shadows a real
            // file and an empty map changes nothing.
            if let Some(mapped) = std_path_map().get(import) {
                if let Some(root) = local_std_root(file.parent().unwrap_or(Path::new(".")))
                    && root.join(mapped).is_file()
                {
                    return Ok(root.join(mapped));
                }
                for root in standard_library_roots() {
                    let candidate = root.join(mapped);
                    if candidate.is_file() {
                        return Ok(candidate);
                    }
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

pub(super) struct Loaded {
    pub(super) program: Program,
    shared: SharedFunctions,
    generics: Generics,
    modules: Vec<ModuleInfo>,
}

pub(super) fn load_program_full(entry: &Path, recover: bool, imports: &PackageImports) -> Result<Loaded, FrontendError> {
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
