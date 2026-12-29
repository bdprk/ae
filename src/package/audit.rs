use super::{EntryOptions, PathGraph};
use std::fmt::Write;
use std::path::Path;

/// Audit declared capabilities only. An enabled request needs an explicit
/// grant from the root, including when it comes from a transitive dependency.
pub(crate) fn audit_graph(
    manifest: &Path,
    options: EntryOptions,
) -> Result<(String, usize), String> {
    let mut graph = PathGraph {
        lock_path: Some(manifest.with_file_name("ae.lock")),
        include_dev: options.dev,
        offline: options.offline,
        ..Default::default()
    };
    let root_path = manifest
        .canonicalize()
        .map_err(|e| format!("{}: {e}", manifest.display()))?;
    graph.visit(&root_path)?;
    let (root, policy) = graph
        .packages
        .iter()
        .find(|(_, pkg)| pkg.manifest == root_path)
        .ok_or("missing root package")?;
    let mut dependencies: Vec<_> = graph
        .packages
        .iter()
        .filter(|(name, _)| *name != root)
        .collect();
    dependencies.sort_by_key(|(name, _)| *name);
    let mut report = format!("Declared authority audit for {root}\n");
    let mut violations = 0;
    for (name, dep) in dependencies {
        writeln!(
            report,
            "{} {} unsafe.forbid={}",
            name, dep.version, dep.forbid_unsafe
        )
        .unwrap();
        for (capability, requested) in &dep.authority {
            if !requested {
                continue;
            }
            let status = match policy.authority.get(capability) {
                Some(true) => "allowed",
                Some(false) => {
                    violations += 1;
                    "denied"
                }
                None => {
                    violations += 1;
                    "not granted"
                }
            };

            writeln!(report, "  {capability}: {status}").unwrap();
        }
    }
    writeln!(report, "violations: {violations}").unwrap();
    Ok((report, violations))
}
