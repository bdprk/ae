use std::{ffi::OsStr, process::Command};

/// Fixtures select shell syntax via OS, which stripped CI environments may omit.
pub fn fixture_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    if cfg!(windows) {
        command.env("OS", "Windows_NT");
    } else {
        command.env_remove("OS");
    }
    command
}
