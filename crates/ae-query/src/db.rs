//! Core incremental query database state, input registration, and
//! dependency-tracking primitives.

use std::collections::BTreeMap;

use crate::fingerprint::{Fingerprint, fingerprint_source};
use crate::types::{
    CheckSummary, FileId, FunctionDependencySummary, ParseSummary, QueryError, QueryKey,
    QueryKind, QueryMetrics, QueryStats, Revision,
};

#[derive(Debug, Clone)]
pub(crate) struct SourceEntry {
    pub(crate) path: String,
    pub(crate) text: String,
    pub(crate) fingerprint: Fingerprint,
    pub(crate) changed_at: Revision,
}

#[derive(Debug, Clone)]
pub(crate) struct MemoEntry<T> {
    pub(crate) value: T,
    pub(crate) value_fingerprint: Fingerprint,
    pub(crate) verified_at: Revision,
    pub(crate) changed_at: Revision,
    pub(crate) dependencies: Vec<(QueryKey, Fingerprint)>,
}

/// Pull-based incremental query database with automatic dependency recording
/// and early cutoff.
#[derive(Debug, Clone)]
pub struct QueryDb {
    pub(crate) revision: Revision,
    pub(crate) sources: BTreeMap<FileId, SourceEntry>,
    pub(crate) path_to_file: BTreeMap<String, FileId>,
    pub(crate) explicit_imports: BTreeMap<FileId, Vec<FileId>>,
    pub(crate) parse_cache: BTreeMap<FileId, MemoEntry<ParseSummary>>,
    pub(crate) interface_cache: BTreeMap<FileId, MemoEntry<Fingerprint>>,
    pub(crate) check_cache: BTreeMap<FileId, MemoEntry<CheckSummary>>,
    pub(crate) function_cache: BTreeMap<FileId, MemoEntry<FunctionDependencySummary>>,
    pub(crate) active_deps: Vec<Vec<(QueryKey, Fingerprint)>>,
    pub(crate) recompute_counts: BTreeMap<QueryKey, u64>,
    pub(crate) stats: QueryStats,
    pub(crate) metrics: QueryMetrics,
}

impl Default for QueryDb {
    fn default() -> Self {
        Self::new()
    }
}

impl QueryDb {
    /// Create an empty [`QueryDb`] at revision 0.
    #[must_use]
    pub fn new() -> Self {
        Self {
            revision: Revision(0),
            sources: BTreeMap::new(),
            path_to_file: BTreeMap::new(),
            explicit_imports: BTreeMap::new(),
            parse_cache: BTreeMap::new(),
            interface_cache: BTreeMap::new(),
            check_cache: BTreeMap::new(),
            function_cache: BTreeMap::new(),
            active_deps: Vec::new(),
            recompute_counts: BTreeMap::new(),
            stats: QueryStats::default(),
            metrics: QueryMetrics::default(),
        }
    }

    /// Return the current database revision.
    #[must_use]
    pub fn revision(&self) -> Revision {
        self.revision
    }

    /// Return aggregate query execution statistics.
    #[must_use]
    pub fn stats(&self) -> QueryStats {
        self.stats
    }

    /// Return incremental query efficiency metrics (hits, misses, early cutoffs,
    /// and recomputations).
    #[must_use]
    pub fn metrics(&self) -> QueryMetrics {
        self.metrics
    }

    /// Return how many times a specific query key has been executed (recomputed).
    #[must_use]
    pub fn recompute_count(&self, key: QueryKey) -> u64 {
        self.recompute_counts.get(&key).copied().unwrap_or(0)
    }

    /// Set or update the source text for `file`, advancing [`Revision`] when
    /// the path or text changes.
    pub fn set_source(
        &mut self,
        file: FileId,
        path_or_name: impl Into<String>,
        text: impl Into<String>,
    ) {
        let path = path_or_name.into();
        let text = text.into();
        let fingerprint = fingerprint_source(&path, &text);

        if let Some(existing) = self.sources.get(&file) {
            if existing.fingerprint == fingerprint && existing.path == path && existing.text == text {
                return;
            }
            if existing.path != path && self.path_to_file.get(&existing.path) == Some(&file) {
                self.path_to_file.remove(&existing.path);
            }
        }

        self.revision.0 += 1;
        let rev = self.revision;
        self.path_to_file.insert(path.clone(), file);
        self.sources.insert(
            file,
            SourceEntry { path, text, fingerprint, changed_at: rev },
        );
    }

    /// Retire a source and its explicit edges. Dependents re-resolve their
    /// import sets on the next query, even when their own text did not change.
    pub fn remove_source(&mut self, file: FileId) -> bool {
        let Some(source) = self.sources.remove(&file) else { return false };
        if self.path_to_file.get(&source.path) == Some(&file) {
            self.path_to_file.remove(&source.path);
        }
        self.explicit_imports.remove(&file);
        for imports in self.explicit_imports.values_mut() {
            imports.retain(|&id| id != file);
        }
        self.parse_cache.remove(&file);
        self.interface_cache.remove(&file);
        self.check_cache.remove(&file);
        self.function_cache.remove(&file);
        self.revision.0 += 1;
        true
    }

    /// Register a directed import edge from `importer` to `imported`.
    pub fn register_import(&mut self, importer: FileId, imported: FileId) {
        let entry = self.explicit_imports.entry(importer).or_default();
        if !entry.contains(&imported) {
            entry.push(imported);
            entry.sort_unstable();
            self.revision.0 += 1;
        }
    }

    /// Return the recorded dependency edges for `file`.
    #[must_use]
    pub fn dependencies_of(&self, file: FileId) -> Vec<QueryKey> {
        if let Some(entry) = self.check_cache.get(&file) {
            return entry.dependencies.iter().map(|(key, _)| *key).collect();
        }
        if let Some(entry) = self.interface_cache.get(&file) {
            return entry.dependencies.iter().map(|(key, _)| *key).collect();
        }
        if let Some(entry) = self.parse_cache.get(&file) {
            return entry.dependencies.iter().map(|(key, _)| *key).collect();
        }
        Vec::new()
    }

    /// Parse `file` via `ae_syntax`, returning its AST declaration summary and
    /// diagnostics. Memoized with automatic dependency tracking.
    pub fn parse_file(&mut self, file: FileId) -> Result<ParseSummary, QueryError> {
        let (summary, fp) = self.ensure_parse_file(file)?;
        self.record_dep(QueryKey { kind: QueryKind::ParseFile, file }, fp);
        Ok(summary)
    }

    /// Compute the deterministic fingerprint of `file`'s public interface,
    /// deliberately ignoring private declarations, function bodies, comments,
    /// and whitespace.
    pub fn public_interface_fingerprint(&mut self, file: FileId) -> Result<Fingerprint, QueryError> {
        let fp = self.ensure_public_interface(file)?;
        self.record_dep(
            QueryKey { kind: QueryKind::PublicInterfaceFingerprint, file },
            fp,
        );
        Ok(fp)
    }

    /// Check `file` using its own `parse_file` result and the
    /// `public_interface_fingerprint` of every imported dependency.
    pub fn check_file(&mut self, file: FileId) -> Result<CheckSummary, QueryError> {
        let (summary, fp) = self.ensure_check_file(file)?;
        self.record_dep(QueryKey { kind: QueryKind::CheckFile, file }, fp);
        Ok(summary)
    }

    /// Per-function dependency edges for `file`: each function whose
    /// parameter or return type spelling names a public declaration of an
    /// imported file records that file. The query depends on `ParseFile(file)`
    /// and the imported files' interface fingerprints, so an edit that does
    /// not change a public name does not invalidate it (early cutoff), while
    /// renaming or adding a public declaration does.
    pub fn function_dependencies(
        &mut self,
        file: FileId,
    ) -> Result<FunctionDependencySummary, QueryError> {
        let (summary, fp) = self.ensure_function_dependencies(file)?;
        self.record_dep(QueryKey { kind: QueryKind::FunctionDependencies, file }, fp);
        Ok(summary)
    }

    pub(crate) fn record_dep(&mut self, key: QueryKey, fp: Fingerprint) {
        if let Some(frame) = self.active_deps.last_mut()
            && !frame.iter().any(|(existing, _)| *existing == key)
        {
            frame.push((key, fp));
        }
    }

    pub(crate) fn record_cache_hit(&mut self) {
        self.metrics.cache_hits += 1;
    }

    pub(crate) fn resolve_changed_at(
        &mut self,
        prev_fp: Option<Fingerprint>,
        prev_changed: Option<Revision>,
        new_fp: Fingerprint,
    ) -> Revision {
        if prev_fp == Some(new_fp) {
            self.metrics.early_cutoffs += 1;
            prev_changed.unwrap_or(self.revision)
        } else {
            self.revision
        }
    }

    pub(crate) fn bump_recompute(&mut self, key: QueryKey) {
        *self.recompute_counts.entry(key).or_insert(0) += 1;
        self.metrics.cache_misses += 1;
        self.metrics.recomputations += 1;
        match key.kind {
            QueryKind::SourceInput => {}
            QueryKind::ParseFile => self.stats.parse_executions += 1,
            QueryKind::PublicInterfaceFingerprint => self.stats.interface_executions += 1,
            QueryKind::CheckFile => self.stats.check_executions += 1,
            QueryKind::FunctionDependencies => self.stats.function_executions += 1,
        }
    }

    pub(crate) fn ensure_query_fp(&mut self, key: QueryKey) -> Result<Fingerprint, QueryError> {
        match key.kind {
            QueryKind::SourceInput => {
                let source = self.sources.get(&key.file).ok_or(QueryError::UnknownFile(key.file))?;
                Ok(source.fingerprint)
            }
            QueryKind::ParseFile => self.ensure_parse_file(key.file).map(|(_, fp)| fp),
            QueryKind::PublicInterfaceFingerprint => self.ensure_public_interface(key.file),
            QueryKind::CheckFile => self.ensure_check_file(key.file).map(|(_, fp)| fp),
            QueryKind::FunctionDependencies => {
                self.ensure_function_dependencies(key.file).map(|(_, fp)| fp)
            }
        }
    }

    pub(crate) fn dependencies_unchanged(
        &mut self,
        deps: &[(QueryKey, Fingerprint)],
    ) -> Result<bool, QueryError> {
        for &(dep_key, recorded_fp) in deps {
            let current_fp = self.ensure_query_fp(dep_key)?;
            if current_fp != recorded_fp {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
