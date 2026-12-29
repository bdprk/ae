use std::{env, process::ExitCode};

mod bindgen;
mod cache;
mod cli;
mod frontend_cache;
mod migrate;
mod package;
mod release;
mod render;

// Sibling modules (`cache`, `migrate`, `package`) read these shared CLI helpers.
pub(crate) use cli::{collect_ae_files, TempDir, USAGE};

fn main() -> ExitCode {
    match cli::run_cli(env::args_os().skip(1).collect()) {
        Ok(code) => ExitCode::from(code),
        Err(failure) => {
            // A runtime trap carries its own `ae:` prefix (the exact
            // format the compiled binary's runtime prints); diagnostics get
            // the prefix here.
            if failure.message.starts_with("ae:") {
                eprintln!("{}", failure.message);
            } else {
                eprintln!("ae: {}", failure.message);
            }
            ExitCode::from(failure.code)
        }
    }
}
