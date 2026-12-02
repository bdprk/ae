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
    // Parsing, checking, and dropping deep ASTs recurse; give that work a
    // dedicated large stack instead of relying on the OS default for the
    // main thread. Nesting limits still bound recursion explicitly.
    let worker = std::thread::Builder::new()
        .stack_size(256 * 1024 * 1024)
        .spawn(|| cli::run_cli(env::args_os().skip(1).collect()));
    let result = match worker {
        Ok(worker) => match worker.join() {
            Ok(code) => code,
            Err(_) => return ExitCode::FAILURE,
        },
        Err(e) => Err(cli::Failure::from(format!(
            "cannot start compiler thread: {e}"
        ))),
    };
    match result {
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
