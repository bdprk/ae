//! The resolver and the compiler use the same package ownership and path rules.
use super::module::{Module, parse_with_headers};
use super::resolve::{Resolution, resolve_tokenized, resolve_with_imports};
use crate::PackageImports;
use ae_syntax::Token;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

struct Loaded {
    module: Module,
    tokens: Vec<Token>,
    body_start: usize,
    edition: Option<crate::Edition>,
}

fn read_module(path: &Path, canonical: &Path, packages: &PackageImports) -> Result<Loaded, String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_else(|| path.to_string_lossy());
    let tokens = ae_syntax::lex_diagnostic(&source).map_err(|e| e.to_string())?;
    packages
        .check_unsafe_policy(canonical, &file, &source, &tokens)
        .map_err(|e| e.to_string())?;
    let headers = packages
        .parse_headers(path, &file, &source, &tokens)
        .map_err(|e| e.to_string())?;
    let body_start = headers.body_start;
    let module = parse_with_headers(&file, &source, &tokens, headers).map_err(|e| e.to_string())?;
    Ok(Loaded {
        module,
        tokens,
        body_start,
        edition: packages.edition_for(canonical),
    })
}

struct Frame {
    path: PathBuf,
    canonical: PathBuf,
    spelling: String,
    loaded: Loaded,
    edges: Vec<PathBuf>,
    next: usize,
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    path.canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Preserve declaration order and post-order import visibility without growing
/// the native stack for deep graphs. A canonical module is visited only once.
fn load_tokenized_module(path: &Path, packages: &PackageImports) -> Result<Vec<Frame>, String> {
    let root = canonical(path)?;
    let loaded = read_module(path, &root, packages)?;
    let mut visited = HashSet::from([root.clone()]);
    let mut imports = Vec::new();
    let mut stack = vec![Frame {
        path: path.to_owned(),
        canonical: root,
        spelling: String::new(),
        loaded,
        edges: vec![],
        next: 0,
    }];
    loop {
        let frame = stack.last_mut().expect("entry frame until return");
        if let Some(spelling) = frame.loaded.module.use_paths.get(frame.next) {
            frame.next += 1;
            let target = packages.resolve_import(&frame.path, &frame.canonical, spelling)?;
            let key = canonical(&target)?;
            frame.edges.push(key.clone());
            if visited.insert(key.clone()) {
                let loaded = read_module(&target, &key, packages)?;
                let spelling = spelling.clone();
                stack.push(Frame {
                    path: target,
                    canonical: key,
                    spelling,
                    loaded,
                    edges: vec![],
                    next: 0,
                });
            }
        } else {
            let frame = stack.pop().unwrap();
            imports.push(frame);
            if stack.is_empty() {
                return Ok(imports);
            }
        }
    }
}

fn resolve_frame<'a>(frame: &Frame, dependencies: impl Iterator<Item = &'a Frame>) -> Resolution {
    resolve_tokenized(
        &frame.loaded.module,
        dependencies.map(|d| (&d.loaded.module, d.loaded.tokens.as_slice())),
        &frame.loaded.tokens,
    )
}

pub fn load_module_transitive(path: &Path) -> Result<(Module, Vec<(String, Module)>), String> {
    let mut graph = load_tokenized_module(path, &PackageImports::new())?;
    let root = graph.pop().unwrap();
    Ok((
        root.loaded.module,
        graph
            .into_iter()
            .map(|f| (f.spelling, f.loaded.module))
            .collect(),
    ))
}

pub fn load_and_resolve(path: &Path) -> Result<(Module, Resolution), String> {
    load_and_resolve_with_imports(path, &PackageImports::new())
}

pub fn load_and_resolve_with_imports(
    path: &Path,
    packages: &PackageImports,
) -> Result<(Module, Resolution), String> {
    let mut graph = load_tokenized_module(path, packages)?;
    let root = graph.pop().unwrap();
    let resolution = resolve_frame(&root, graph.iter());
    Ok((root.loaded.module, resolution))
}

/// Resolve against each module's own transitive imports. Shared dependencies
/// have one body and one definition range even under multiple spellings.
pub fn lower_package(
    path: &Path,
    packages: &PackageImports,
) -> Result<Vec<crate::OwnedHirModule>, String> {
    let mut graph = load_tokenized_module(path, packages)?;
    for frame in &mut graph {
        frame.loaded.module.file = frame.path.display().to_string();
    }
    let indices: std::collections::HashMap<_, _> = graph
        .iter()
        .enumerate()
        .map(|(i, f)| (f.canonical.as_path(), i))
        .collect();
    let mut resolutions = Vec::new();
    let mut dependencies = Vec::new();
    for frame in &graph {
        let mut seen = HashSet::from([indices[frame.canonical.as_path()]]);
        let mut pending = vec![frame];
        while let Some(current) = pending.pop() {
            for edge in &current.edges {
                let i = indices[edge.as_path()];
                if seen.insert(i) {
                    pending.push(&graph[i]);
                }
            }
        }
        seen.remove(&indices[frame.canonical.as_path()]);
        let mut order: Vec<_> = seen.into_iter().collect();
        order.sort_unstable();
        resolutions.push(resolve_frame(frame, order.iter().map(|&i| &graph[i])));
        dependencies.push(order);
    }
    let mut base = 0u32;
    let mut modules = graph
        .into_iter()
        .zip(resolutions)
        .map(|(frame, resolution)| {
            let Loaded {
                module,
                tokens,
                edition,
                body_start,
            } = frame.loaded;
            let hir = crate::body::lower_parsed(
                module,
                edition,
                &tokens[..body_start],
                resolution,
                base,
            )?;
            base += hir.definition_count;
            Ok(hir)
        })
        .collect::<Result<Vec<_>, String>>()?;
    // Link only after assigning all ids, including back edges in cycles.
    let exports: Vec<Vec<_>> = modules
        .iter()
        .map(|m| {
            m.items
                .iter()
                .filter(|item| item.public)
                .filter_map(|item| Some((item.name.clone(), item.def?)))
                .collect()
        })
        .collect();
    for (module, imports) in modules.iter_mut().zip(dependencies) {
        for i in imports {
            for (name, id) in &exports[i] {
                if module.visible.insert(name.clone(), *id).is_some() {
                    return Err(format!(
                        "{}: duplicate imported declaration {name}",
                        module.file
                    ));
                }
            }
        }
    }
    Ok(modules)
}

pub fn resolve_loaded(module: &Module, imports: &[(String, Module)]) -> Resolution {
    resolve_with_imports(module, imports)
}
