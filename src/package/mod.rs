use std::fs;
use std::path::{Path, PathBuf};

mod audit;
pub(crate) use audit::audit_graph;
mod graph;
mod http;
mod lock;
mod manifest;
mod registry;
mod vendor;

pub(crate) use vendor::vendor_package;

// The package surface `main.rs` uses; re-exported so the module layout stays an
// implementation detail.
pub(super) use graph::{add_dependency, describe_graph, remove_dependency, update_lock};
pub(super) use lock::{publish_archive, PackageLock};

use graph::PathGraph;
// `vendor.rs` names these through `super::`, so the bindings stay here.
use manifest::{manifest_text, read_manifest, valid_name, Requirement, PACKAGE_NAME_ERROR, SUPPORTED_EDITIONS};
use registry::{registry_directory, scan_directory_candidates};

const MANIFEST: &str = "ae.toml";

const HELLO: &str = "fn main() {\n    print(\"Hello, ae!\");\n}\n";

const TEST_HELLO: &str = "fn test_hello() -> i64 {\n    if len(\"Hello, ae!\") != 10 { return 1; }\n    return 0;\n}\n";

fn create_file(path: &Path, content: &str) -> Result<(), String> {
    use std::io::Write;
    let mut file = fs::File::create_new(path).map_err(|error| format!("{}: {error}", path.display()))?;
    file.write_all(content.as_bytes()).map_err(|error| format!("{}: {error}", path.display()))
}

pub(super) fn create_project(directory: &Path) -> Result<(), String> {
    let name = directory.file_name().and_then(|name| name.to_str())
        .filter(|name| valid_name(name)).ok_or(PACKAGE_NAME_ERROR)?;
    fs::create_dir(directory).map_err(|error| format!("{}: {error}", directory.display()))?;
    let source = directory.join("src");
    fs::create_dir(&source).map_err(|error| format!("{}: {error}", source.display()))?;
    create_file(&source.join("main.ae"), HELLO)?;
    create_file(&source.join("test.ae"), TEST_HELLO)?;
    create_file(&directory.join(MANIFEST), &manifest_text(name))
}

/// Scaffolds a package inside an existing directory. A manifest already present is an
/// error rather than an overwrite; an existing `src/main.ae` is left untouched, so `init`
/// on a directory that already holds sources only adds the manifest.
pub(super) fn init_project(directory: &Path) -> Result<(), String> {
    if !directory.is_dir() {
        return Err(format!("{}: init needs an existing directory; use ae new for a new one", directory.display()));
    }
    let canonical = directory.canonicalize().map_err(|error| format!("{}: {error}", directory.display()))?;
    let name = canonical.file_name().and_then(|name| name.to_str())
        .filter(|name| valid_name(name)).ok_or(PACKAGE_NAME_ERROR)?;
    let manifest = directory.join(MANIFEST);
    if manifest.try_exists().map_err(|error| format!("{}: {error}", manifest.display()))? {
        return Err(format!("{}: already contains {MANIFEST}", directory.display()));
    }
    let source = directory.join("src");
    fs::create_dir_all(&source).map_err(|error| format!("{}: {error}", source.display()))?;
    let main = source.join("main.ae");
    if !main.try_exists().map_err(|error| format!("{}: {error}", main.display()))? {
        create_file(&main, HELLO)?;
    }
    let test = source.join("test.ae");
    if !test.try_exists().map_err(|error| format!("{}: {error}", test.display()))? {
        create_file(&test, TEST_HELLO)?;
    }
    fs::write(&manifest, manifest_text(name)).map_err(|error| format!("{}: {error}", manifest.display()))
}

pub(super) fn discover_manifest() -> Result<PathBuf, String> {
    let current = std::env::current_dir().map_err(|error| format!("cannot read current directory: {error}"))?;
    for directory in current.ancestors() {
        let manifest = directory.join(MANIFEST);
        if manifest.try_exists().map_err(|error| format!("{}: {error}", manifest.display()))? {
            return Ok(manifest);
        }
    }
    Err(format!("no {MANIFEST} found in {} or its parent directories", current.display()))
}

pub(super) fn manifest_path(input: &Path) -> Option<PathBuf> {
    if input.is_dir() {
        Some(input.join(MANIFEST))
    } else if input.file_name().is_some_and(|name| name == MANIFEST) {
        Some(input.to_owned())
    } else {
        None
    }
}

pub(super) struct PackageEntry {
    pub path: PathBuf,
    pub imports: ae_compiler::frontend::PackageImports,
    pub lock: Option<PackageLock>,
}

/// Options for package entry resolution. `offline` is the 1.0 `--offline`
/// contract: resolution never opens a network connection, so an unlocked
/// `http://` registry fails with an actionable diagnostic while a locked
/// archive is read only from the verified cache. `dev` pulls the root
/// package's `[dev-dependencies]` into the graph; only `ae test` sets it.
#[derive(Clone, Copy, Default)]
pub(super) struct EntryOptions {
    pub offline: bool,
    pub dev: bool,
}

mod entry;
pub(super) use entry::{entry_path, entry_path_inner, entry_path_with};
