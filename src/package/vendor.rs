use super::{manifest_path, read_manifest, registry_directory, scan_registry_candidates, Requirement, MANIFEST};
use std::{fs, path::Path};

pub(crate) fn vendor_package(input: &Path, out: &Path) -> Result<String, String> {
    let manifest = manifest_path(input)
        .ok_or_else(|| format!("{} is not a package directory or {MANIFEST}", input.display()))?
        .canonicalize().map_err(|error| format!("{}: {error}", input.display()))?;
    let package = read_manifest(&manifest)?;
    let root = manifest.parent().ok_or_else(|| format!("{} has no parent", manifest.display()))?;
    fs::create_dir_all(out).map_err(|error| format!("{}: {error}", out.display()))?;
    let mut count = 0usize;
    for (alias, dependency) in &package.dependencies {
        let table = dependency.as_table().ok_or_else(|| format!("{}: dependency '{alias}' must be a table", manifest.display()))?;
        if let Some(relative) = table.get("path").and_then(toml::Value::as_str) {
            let source = root.join(relative);
            if !source.is_dir() {
                return Err(format!("{}: dependency '{alias}' path is not a directory: {}", manifest.display(), source.display()));
            }
            let destination = out.join(alias);
            if destination.exists() {
                return Err(format!("{}: vendor destination already exists; remove it first", destination.display()));
            }
            copy_directory(&source, &destination)?;
            count += 1;
            continue;
        }
        if let Some(registry) = table.get("registry").and_then(toml::Value::as_str) {
            let version = table.get("version").and_then(toml::Value::as_str)
                .ok_or_else(|| format!("{}: registry dependency '{alias}' requires version", manifest.display()))?;
            let requirement = Requirement::parse(version)
                .ok_or_else(|| format!("{}: dependency '{alias}' version '{version}' must be a major.minor version such as 0.3", manifest.display()))?;
            let registry_dir = registry_directory(&manifest, registry)?;
            let candidates = scan_registry_candidates(alias, std::slice::from_ref(&registry_dir))?;
            let Some((version, archive)) = candidates.into_iter().find(|(candidate, _)| requirement.contains(*candidate)) else {
                return Err(format!("{}: dependency '{alias}' has no registry archive satisfying {version} in {}", manifest.display(), registry_dir.display()));
            };
            let destination = out.join(format!("{alias}-{}.{}.{}.aepkg", version.major, version.minor, version.patch));
            if destination.exists() {
                return Err(format!("{}: vendor destination already exists; remove it first", destination.display()));
            }
            fs::copy(&archive, &destination).map_err(|error| format!("{} -> {}: {error}", archive.display(), destination.display()))?;
            count += 1;
        }
    }
    Ok(format!("vendored {count} dependency(ies) into {}", out.display()))
}

fn copy_directory(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination).map_err(|error| format!("{}: {error}", destination.display()))?;
    let entries = fs::read_dir(source).map_err(|error| format!("{}: {error}", source.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", source.display()))?;
        let from = entry.path();
        let to = destination.join(entry.file_name());
        let file_type = entry.file_type().map_err(|error| format!("{}: {error}", from.display()))?;
        if file_type.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || matches!(name.as_ref(), "target" | "vendor" | "_cache") { continue; }
            copy_directory(&from, &to)?;
        } else if file_type.is_file() {
            fs::copy(&from, &to).map_err(|error| format!("{} -> {}: {error}", from.display(), to.display()))?;
        }
    }
    Ok(())
}
