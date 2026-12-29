//! Per-package grammar, dependency aliases and source policies.
use crate::Edition;
use ae_syntax::Kind;
use std::path::{Path, PathBuf};

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
struct PackageScope {
    edition: Edition,
    aliases: BTreeMap<String, PathBuf>,
}

/// Package properties follow the longest matching canonical source root.
#[derive(Debug, Clone, Default)]
pub struct PackageImports {
    scopes: BTreeMap<PathBuf, PackageScope>,
    unsafe_forbidden: BTreeSet<PathBuf>,
}

impl PackageImports {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_package(
        &mut self,
        root: PathBuf,
        aliases: BTreeMap<String, PathBuf>,
        edition: Edition,
    ) {
        self.scopes.insert(root, PackageScope { edition, aliases });
    }

    pub fn forbid_unsafe(&mut self, root: PathBuf) {
        self.unsafe_forbidden.insert(root);
    }

    pub fn check_unsafe_policy(
        &self,
        canonical: &Path,
        file: &str,
        source: &str,
        tokens: &[ae_syntax::Token],
    ) -> Result<(), ae_span::Diagnostic> {
        if self.unsafe_forbidden.is_empty() {
            return Ok(());
        }
        if self
            .owner(canonical)
            .is_some_and(|(root, _)| self.unsafe_forbidden.contains(root))
            && let Some(token) = tokens.iter().find(|t| t.kind == Kind::Unsafe)
        {
            return Err(ae_syntax::diagnostic_range(
                file,
                source,
                token.offset..token.end,
                "unsafe code is forbidden by this package's [unsafe] forbid = true",
            )
            .with_code("E0705"));
        }
        Ok(())
    }

    fn owner(&self, canonical: &Path) -> Option<(&PathBuf, &PackageScope)> {
        canonical
            .ancestors()
            .find_map(|p| self.scopes.get_key_value(p))
    }

    /// The edition of the package whose source root contains `path`; the
    /// longest matching root wins so nested package directories behave.
    pub fn edition_for(&self, path: &Path) -> Option<Edition> {
        // Only the canonical path decides: an import written as
        // `src/../../../../std/...` lexically starts with the package root but
        // is not inside it, and must keep the imported module's own edition.
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.owner(&canonical).map(|(_, scope)| scope.edition)
    }

    pub fn parse_headers(
        &self,
        path: &Path,
        file: &str,
        source: &str,
        tokens: &[ae_syntax::Token],
    ) -> Result<ae_syntax::module::UseHeaders, ae_span::Diagnostic> {
        // Standalone files have no manifest and may be produced by ae fix.
        let structured = matches!(self.edition_for(path), None | Some(Edition::E2027));
        ae_syntax::module::parse_module_imports(file, source, tokens, structured)
    }

    /// Resolve a spelling relative to the importing module and its owning package.
    pub fn resolve_import(
        &self,
        file: &Path,
        canonical: &Path,
        import: &str,
    ) -> Result<PathBuf, String> {
        let parent = file.parent().unwrap_or(Path::new("."));
        if let Some(alias) = import.strip_prefix('@')
            && !self.scopes.is_empty()
        {
            return self
                .owner(canonical)
                .and_then(|(_, scope)| scope.aliases.get(alias))
                .cloned()
                .ok_or_else(|| {
                    format!("{}: unknown package dependency '{alias}'", file.display())
                });
        }
        Ok(crate::paths::resolve_import_path(parent, import))
    }
}
