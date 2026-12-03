//! Standalone `ae-lsp` stdio Language Server binary entry point.

#![forbid(unsafe_code)]

use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();

    match ae_lsp::serve_stdio(&mut reader, &mut writer) {
        Ok(_) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("ae-lsp: {err}");
            ExitCode::FAILURE
        }
    }
}
