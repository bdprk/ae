//! Plain check reuse. Only a successful, warning-free check can produce a
//! snapshot. Interface equality alone cannot certify a changed function body.
use super::{LoadingFile, PackageImports, load_program_recording, walk_modules};
use ae_syntax::declaration::Declaration;
use std::{collections::HashMap, path::Path};

#[derive(Default)]
pub struct CheckReuse {
    pub hit: bool,
    pub reused_interfaces: usize,
    pub modules: Vec<(String, u64)>,
}

pub(super) struct Snapshot<'a> {
    previous: HashMap<&'a str, u64>,
    result: CheckReuse,
}

fn module_key(frame: &LoadingFile, digest: &str) -> String {
    // Resolve both paths again on every lookup. A newly shadowed std module
    // or a symlink retarget must invalidate even a byte-identical source.
    let mut key = frame.canonical.as_os_str().as_encoded_bytes().to_vec();
    key.push(0);
    key.extend_from_slice(frame.path.as_os_str().as_encoded_bytes());
    key.push(0);
    key.extend_from_slice(digest.as_bytes());
    crate::sha256::hex(&key)
}

impl Snapshot<'_> {
    pub(super) fn record(
        &mut self,
        frame: &LoadingFile,
        digest: &str,
        declarations: &[Declaration],
    ) {
        let key = module_key(frame, digest);
        let interface = if let Some(&fp) = self.previous.get(key.as_str()) {
            self.result.reused_interfaces += 1;
            fp
        } else {
            ae_query::fingerprint_public_declarations(&frame.source, declarations).0
        };
        self.result.modules.push((key, interface));
    }
}

/// The caller scopes snapshots to the compiler binary and package settings.
/// Re-walk imports using the real loader so alias, edition and unsafe policy
/// checks run even on hits. Always preserve the first compiler error on misses.
pub fn check_incremental(
    path: &Path,
    imports: &PackageImports,
    previous: &[(String, u64)],
) -> Result<CheckReuse, String> {
    if !previous.is_empty() {
        let mut index = 0;
        let matches = walk_modules(path, imports, |frame| {
            let digest = crate::sha256::hex(frame.source.as_bytes());
            let key = module_key(&frame, &digest);
            if previous.get(index).is_none_or(|row| row.0 != key) {
                return Err("changed module".to_string().into());
            }
            index += 1;
            Ok(())
        });
        if matches.is_ok() && index == previous.len() {
            return Ok(CheckReuse {
                hit: true,
                reused_interfaces: index,
                modules: previous.to_vec(),
            });
        }
    }
    let mut snapshot = Snapshot {
        previous: previous.iter().map(|(k, v)| (k.as_str(), *v)).collect(),
        result: CheckReuse::default(),
    };
    let loaded =
        load_program_recording(path, false, imports, Some(&mut snapshot)).map_err(String::from)?;
    super::super::mir_pure::compile_program_pure_mir_bodies(&loaded.program)?;
    let ctx = &loaded.program.ctx;
    if ctx.emitted_warning || !ctx.warned_deprecated.is_empty() || !ctx.warned_unstable.is_empty() {
        snapshot.result.modules.clear();
    }
    Ok(snapshot.result)
}
