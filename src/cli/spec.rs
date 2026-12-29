use std::ffi::OsString;

use super::Failure;

/// Single-page machine-readable AE language specification (`ae spec`).
const AE_SPEC: &str = include_str!("../../spec/brief.md");

pub(super) fn cmd_spec(args: &[OsString]) -> Result<u8, Failure> {
    if args.len() > 1 {
        return Err(Failure::usage("usage: ae spec"));
    }
    print!("{AE_SPEC}");
    Ok(0)
}
