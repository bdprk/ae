use std::{fs, path::{Path, PathBuf}};

pub(crate) fn release_manifest(dir: &Path) -> Result<String, String> {
    let mut files: Vec<PathBuf> = Vec::new();
    collect_release_files(dir, dir, &mut files)?;
    files.sort();
    let mut out = String::new();
    for relative in &files {
        let bytes = fs::read(dir.join(relative))
            .map_err(|e| format!("cannot read {}: {e}", relative.display()))?;
        let hash = ae_compiler::sha256::hex(&bytes);
        let display = relative.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/");
        out.push_str(&format!("{hash}  {display}
"));
    }
    Ok(out)
}

fn collect_release_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let path = entry.path();
        let file_type = entry.file_type()
            .map_err(|e| format!("cannot inspect {}: {e}", path.display()))?;
        if file_type.is_dir() {
            collect_release_files(root, &path, out)?;
        } else if file_type.is_file() {
            let relative = path.strip_prefix(root)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            out.push(relative.to_path_buf());
        }
    }
    Ok(())
}

/// Recompute every hash in `manifest` under `root`; a mismatch, a missing
/// file or a file the manifest does not list fails closed.
pub(crate) fn release_verify(manifest: &str, root: &Path, manifest_path: &Path) -> Result<(), String> {
    let mut listed: Vec<PathBuf> = Vec::new();
    for (index, line) in manifest.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() { continue; }
        let mut parts = line.split_whitespace();
        let (Some(expected), Some(relative)) = (parts.next(), parts.next()) else {
            return Err(format!("manifest line {} is malformed: '{line}'", index + 1));
        };
        let path = root.join(relative);
        let bytes = fs::read(&path)
            .map_err(|e| format!("manifest lists {relative}, which cannot be read: {e}"))?;
        let actual = ae_compiler::sha256::hex(&bytes);
        if actual != expected {
            return Err(format!(
                "hash mismatch for {relative}: expected {expected}, observed {actual}"
            ));
        }
        listed.push(PathBuf::from(relative));
    }
    let mut on_disk: Vec<PathBuf> = Vec::new();
    collect_release_files(root, root, &mut on_disk)?;
    // The manifest itself may sit inside the release directory; it is not an
    // artifact and never lists itself.
    let manifest_relative = manifest_path
        .strip_prefix(root)
        .ok()
        .map(Path::to_path_buf);
    for relative in &on_disk {
        if Some(relative) == manifest_relative.as_ref() {
            continue;
        }
        if !listed.contains(relative) {
            return Err(format!(
                "{} is not listed in the manifest; a release directory must match its manifest exactly",
                relative.display()
            ));
        }
    }
    Ok(())
}
