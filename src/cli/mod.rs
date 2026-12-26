use std::{env, fs, path::{Path, PathBuf}};

mod bench;
mod build;
mod check;
mod dispatch;
mod doc;
mod fmt_cmd;
mod pkg;
mod run;
mod spec;
mod test;
mod tools;

pub(super) use bench::{bench_command, locate_message};
pub(super) use build::build_c;
pub(crate) use dispatch::{collect_ae_files, run as run_cli, USAGE};
pub(super) use doc::{doc_render, doc_test};
pub(super) use run::{run_source, ArtifactKind, Backend, Profile, RunRequest};
pub(super) use test::run_tests;

/// A toolchain failure with the exit code it maps to. Usage errors exit 2 and
/// everything else exits 1, so a script can tell "you called it wrong" from
/// "your program is wrong" without parsing stderr.
pub(crate) struct Failure {
    pub(crate) code: u8,
    pub(crate) message: String,
}

impl Failure {
    pub(super) fn usage(message: impl Into<String>) -> Self {
        Self {
            code: 2,
            message: message.into(),
        }
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self { code: 1, message }
    }
}

/// Literal messages are command-line misuse (a bad path, a bad flag); compile
/// and build failures arrive as owned strings from the compiler and exit 1.
impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Self::usage(message.to_owned())
    }
}

pub(crate) struct TempDir(pub(crate) PathBuf);
impl TempDir {
    pub(crate) fn create(parent: &Path) -> Result<Self, String> {
        for counter in 0..1000 {
            let path = parent.join(format!(".ae-{}-{counter}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(format!(
                        "cannot create temporary directory in {}: {e}",
                        parent.display()
                    ));
                }
            }
        }
        Err("cannot allocate temporary directory".into())
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn timings_enabled() -> bool {
    env::var_os("AE_TIMINGS").as_deref() == Some(std::ffi::OsStr::new("1"))
}
