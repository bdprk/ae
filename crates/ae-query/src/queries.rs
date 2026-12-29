//! Memoized query evaluation routines for [`QueryDb`].

use ae_syntax::declaration::{DeclarationKind, recover_declarations};

use crate::db::{MemoEntry, QueryDb};
use crate::fingerprint::{Fingerprint, FingerprintHasher};
use crate::interface::{
    extract_imports, fingerprint_check_summary, fingerprint_parse_summary,
    fingerprint_public_declarations,
};
use crate::types::{
    CheckSummary, FileId, FunctionDependencySummary, ParseSummary, QueryError, QueryKey,
    QueryKind,
};

struct ModuleInputs {
    parsed: ParseSummary,
    dependencies: Vec<(QueryKey, Fingerprint)>,
}

impl QueryDb {
    pub(crate) fn ensure_parse_file(
        &mut self,
        file: FileId,
    ) -> Result<(ParseSummary, Fingerprint), QueryError> {
        if let Some(entry) = self.parse_cache.get(&file)
            && entry.verified_at == self.revision
        {
            let res = (entry.value.clone(), entry.value_fingerprint);
            self.record_cache_hit();
            return Ok(res);
        }

        if let Some(existing) = self.parse_cache.get(&file) {
            let deps = existing.dependencies.clone();
            if self.dependencies_unchanged(&deps)?
                && let Some(entry) = self.parse_cache.get_mut(&file)
            {
                entry.verified_at = self.revision;
                let res = (entry.value.clone(), entry.value_fingerprint);
                self.record_cache_hit();
                return Ok(res);
            }
        }

        let source = self
            .sources
            .get(&file)
            .cloned()
            .ok_or(QueryError::UnknownFile(file))?;

        self.active_deps.push(Vec::new());
        let source_key = QueryKey { kind: QueryKind::SourceInput, file };
        self.record_dep(source_key, source.fingerprint);

        self.bump_recompute(QueryKey { kind: QueryKind::ParseFile, file });
        let imports = extract_imports(&source.path, &source.text);
        let recovered = recover_declarations(&source.path, &source.text);
        let value_fingerprint = fingerprint_parse_summary(
            source.fingerprint,
            &source.path,
            &imports,
            &recovered.declarations,
            &recovered.diagnostics,
        );
        let summary = ParseSummary {
            file,
            path: source.path,
            imports,
            declarations: recovered.declarations,
            diagnostics: recovered.diagnostics,
            fingerprint: value_fingerprint,
        };
        let deps = self.active_deps.pop().unwrap_or_default();

        let prev_fp = self.parse_cache.get(&file).map(|e| e.value_fingerprint);
        let prev_changed = self.parse_cache.get(&file).map(|e| e.changed_at);
        let changed_at = self.resolve_changed_at(prev_fp, prev_changed, value_fingerprint);

        self.parse_cache.insert(
            file,
            MemoEntry {
                value: summary.clone(),
                value_fingerprint,
                verified_at: self.revision,
                changed_at,
                dependencies: deps,
            },
        );

        Ok((summary, value_fingerprint))
    }

    pub(crate) fn ensure_public_interface(
        &mut self,
        file: FileId,
    ) -> Result<Fingerprint, QueryError> {
        if let Some(entry) = self.interface_cache.get(&file)
            && entry.verified_at == self.revision
        {
            let fp = entry.value_fingerprint;
            self.record_cache_hit();
            return Ok(fp);
        }

        if let Some(existing) = self.interface_cache.get(&file) {
            let deps = existing.dependencies.clone();
            if self.dependencies_unchanged(&deps)?
                && let Some(entry) = self.interface_cache.get_mut(&file)
            {
                entry.verified_at = self.revision;
                let fp = entry.value_fingerprint;
                self.record_cache_hit();
                return Ok(fp);
            }
        }

        self.active_deps.push(Vec::new());
        let (parsed, parse_fp) = self.ensure_parse_file(file)?;
        self.record_dep(QueryKey { kind: QueryKind::ParseFile, file }, parse_fp);

        self.bump_recompute(QueryKey {
            kind: QueryKind::PublicInterfaceFingerprint,
            file,
        });
        let source_text = self
            .sources
            .get(&file)
            .map(|s| s.text.as_str())
            .ok_or(QueryError::UnknownFile(file))?;
        let iface_fp = fingerprint_public_declarations(source_text, &parsed.declarations);
        let deps = self.active_deps.pop().unwrap_or_default();

        let prev_fp = self.interface_cache.get(&file).map(|e| e.value_fingerprint);
        let prev_changed = self.interface_cache.get(&file).map(|e| e.changed_at);
        let changed_at = self.resolve_changed_at(prev_fp, prev_changed, iface_fp);

        self.interface_cache.insert(
            file,
            MemoEntry {
                value: iface_fp,
                value_fingerprint: iface_fp,
                verified_at: self.revision,
                changed_at,
                dependencies: deps,
            },
        );

        Ok(iface_fp)
    }

    /// Match relative file URI imports against in-memory sources only.
    /// Keep the authority and drive prefix when walking parent directories.
    fn imported_file(&self, owner: &str, import: &str) -> Option<FileId> {
        if let Some(id) = self.path_to_file.get(import) {
            return Some(*id);
        }
        let (authority, path) = owner.strip_prefix("file://")?.split_once('/')?;
        if import.starts_with(['/', '@']) || import.contains("://") {
            return None;
        }
        let mut parts: Vec<_> = path.split('/').collect();
        parts.pop();
        let floor = usize::from(parts.first().is_some_and(|p| p.ends_with(':') || p.ends_with("%3A") || p.ends_with("%3a")));
        for part in import.split('/') {
            match part {
                "" | "." => {}
                ".." if parts.len() > floor => { parts.pop(); }
                ".." => return None,
                _ => parts.push(part),
            }
        }
        let uri = format!("file://{authority}/{}", parts.join("/"));
        self.path_to_file.get(&uri).copied()
    }

    /// Re-resolve the import set on revision changes. A previously missing
    /// path can become available without changing any recorded fingerprint.
    fn module_inputs(&mut self, file: FileId) -> Result<ModuleInputs, QueryError> {
        let (parsed, parse_fp) = self.ensure_parse_file(file)?;
        let mut ids = self.explicit_imports.get(&file).cloned().unwrap_or_default();
        ids.extend(parsed.imports.iter()
            .filter_map(|path| self.imported_file(&parsed.path, path))
            .filter(|&id| id != file));
        ids.sort_unstable();
        ids.dedup();

        let mut dependencies = vec![(QueryKey { kind: QueryKind::ParseFile, file }, parse_fp)];
        for id in ids {
            if !self.sources.contains_key(&id) {
                return Err(QueryError::UnknownFile(id));
            }
            let fp = self.ensure_public_interface(id)?;
            dependencies.push((QueryKey { kind: QueryKind::PublicInterfaceFingerprint, file: id }, fp));
        }
        Ok(ModuleInputs { parsed, dependencies })
    }

    pub(crate) fn ensure_check_file(
        &mut self,
        file: FileId,
    ) -> Result<(CheckSummary, Fingerprint), QueryError> {
        if let Some(entry) = self.check_cache.get(&file)
            && entry.verified_at == self.revision
        {
            let res = (entry.value.clone(), entry.value_fingerprint);
            self.record_cache_hit();
            return Ok(res);
        }

        let ModuleInputs { parsed, dependencies: deps } = self.module_inputs(file)?;
        if let Some(entry) = self.check_cache.get_mut(&file)
            && entry.dependencies == deps
        {
            entry.verified_at = self.revision;
            let res = (entry.value.clone(), entry.value_fingerprint);
            self.record_cache_hit();
            return Ok(res);
        }

        let imported_interfaces: Vec<_> = deps.iter().filter(|(key, _)| key.kind == QueryKind::PublicInterfaceFingerprint)
            .map(|(key, fp)| (key.file, *fp)).collect();

        self.bump_recompute(QueryKey { kind: QueryKind::CheckFile, file });
        let value_fingerprint = fingerprint_check_summary(
            parsed.fingerprint,
            parsed.declarations.len(),
            parsed.diagnostics.len(),
            &imported_interfaces,
        );
        let summary = CheckSummary {
            file,
            declaration_count: parsed.declarations.len(),
            diagnostic_count: parsed.diagnostics.len(),
            imported_interfaces,
            fingerprint: value_fingerprint,
        };

        let prev_fp = self.check_cache.get(&file).map(|e| e.value_fingerprint);
        let prev_changed = self.check_cache.get(&file).map(|e| e.changed_at);
        let changed_at = self.resolve_changed_at(prev_fp, prev_changed, value_fingerprint);

        self.check_cache.insert(
            file,
            MemoEntry {
                value: summary.clone(),
                value_fingerprint,
                verified_at: self.revision,
                changed_at,
                dependencies: deps,
            },
        );

        Ok((summary, value_fingerprint))
    }

    pub(crate) fn ensure_function_dependencies(
        &mut self,
        file: FileId,
    ) -> Result<(FunctionDependencySummary, Fingerprint), QueryError> {
        if let Some(entry) = self.function_cache.get(&file)
            && entry.verified_at == self.revision
        {
            let res = (entry.value.clone(), entry.value_fingerprint);
            self.record_cache_hit();
            return Ok(res);
        }

        let ModuleInputs { parsed, dependencies: deps } = self.module_inputs(file)?;
        if let Some(entry) = self.function_cache.get_mut(&file)
            && entry.dependencies == deps
        {
            entry.verified_at = self.revision;
            let res = (entry.value.clone(), entry.value_fingerprint);
            self.record_cache_hit();
            return Ok(res);
        }

        let mut public_names: Vec<(FileId, Vec<String>)> = Vec::new();
        for (key, _) in deps.iter().filter(|(key, _)| key.kind == QueryKind::PublicInterfaceFingerprint) {
            let dep_id = key.file;
            let (dep_parsed, _) = self.ensure_parse_file(dep_id)?;
            let names: Vec<String> = dep_parsed
                .declarations
                .iter()
                .filter(|decl| decl.public)
                .map(|decl| decl.name.clone())
                .collect();
            public_names.push((dep_id, names));
        }

        // Extract identifier spellings from a source slice.
        let identifiers = |slice: &str| -> Vec<String> {
            let mut out = Vec::new();
            let mut current = String::new();
            for ch in slice.chars() {
                if ch.is_alphanumeric() || ch == '_' {
                    current.push(ch);
                } else if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            if !current.is_empty() {
                out.push(current);
            }
            out
        };

        let source = self
            .sources
            .get(&file)
            .map(|s| s.text.clone())
            .ok_or(QueryError::UnknownFile(file))?;
        let mut edges: Vec<(String, Vec<FileId>)> = Vec::new();
        for decl in &parsed.declarations {
            let DeclarationKind::Function { parameters, returns, .. } = &decl.kind else {
                continue;
            };
            let mut spellings: Vec<&str> = parameters
                .iter()
                .filter_map(|param| source.get(param.ty.clone()))
                .collect();
            if let Some(range) = returns
                && let Some(slice) = source.get(range.clone())
            {
                spellings.push(slice);
            }
            let mut referenced: Vec<FileId> = Vec::new();
            for spelling in spellings {
                for identifier in identifiers(spelling) {
                    for (dep_id, names) in &public_names {
                        if names.contains(&identifier)
                            && !referenced.contains(dep_id)
                        {
                            referenced.push(*dep_id);
                        }
                    }
                }
            }
            if !referenced.is_empty() {
                referenced.sort_unstable();
                edges.push((decl.name.clone(), referenced));
            }
        }
        edges.sort_by(|a, b| a.0.cmp(&b.0));

        self.bump_recompute(QueryKey { kind: QueryKind::FunctionDependencies, file });
        let mut hasher = FingerprintHasher::new();
        hasher.write_str("function-dependencies");
        hasher.write_u32(file.0);
        hasher.write_usize(edges.len());
        for (name, deps) in &edges {
            hasher.write_str(name);
            hasher.write_usize(deps.len());
            for dep in deps {
                hasher.write_u32(dep.0);
            }
        }
        let value_fingerprint = hasher.finish();
        let summary = FunctionDependencySummary { file, edges, fingerprint: value_fingerprint };

        let prev_fp = self.function_cache.get(&file).map(|e| e.value_fingerprint);
        let prev_changed = self.function_cache.get(&file).map(|e| e.changed_at);
        let changed_at = self.resolve_changed_at(prev_fp, prev_changed, value_fingerprint);
        self.function_cache.insert(
            file,
            MemoEntry {
                value: summary.clone(),
                value_fingerprint,
                verified_at: self.revision,
                changed_at,
                dependencies: deps,
            },
        );
        Ok((summary, value_fingerprint))
    }
}
