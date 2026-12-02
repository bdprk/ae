//! Path string helpers shared by the path builtins.

use super::*;

pub(super) fn path_string(val: Val) -> Option<String> {
    match val { Val::Str(s) => Some(s), _ => None }
}

// A path operand: evaluated, then narrowed to a string with a positioned
// internal trap when it is not one.
pub(super) fn path_operand(result: Result<Val, Flow>) -> Result<String, Flow> {
    match result? {
        Val::Str(s) => Ok(s),
        _ => Err(Flow::Trap("internal: path operand".to_owned())),
    }
}

pub(super) fn is_separator(byte: char) -> bool { byte == '/' || byte == chr_backslash() }

fn chr_backslash() -> char { chr(92) }

fn chr(n: u8) -> char { n as char }

pub(super) fn path_is_absolute(path: &str) -> bool {
    if path.is_empty() { return false; }
    let mut chars = path.chars();
    let first = chars.next().unwrap();
    if is_separator(first) { return true; }
    // A drive letter (`x:`) — the second character decides.
    path.len() >= 2 && path.as_bytes()[1] == b':'
}

// `path_name`: the last component, trailing separators ignored; `path_parent`:
// everything before it (the separator itself dropped). Both walk bytes exactly
// like `ae_path_name_value` / `ae_path_parent_value` in the C runtime: a
// trailing separator (`"a/"`) and a bare root (`"/"`) are the cases the two
// used to answer differently.
fn path_sep(byte: u8) -> bool { byte == b'/' || byte == b'\\' }

pub(super) fn path_name(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut end = bytes.len();
    while end > 1 && path_sep(bytes[end - 1]) { end -= 1; }
    let mut start = end;
    while start > 0 && !path_sep(bytes[start - 1]) { start -= 1; }
    // `start == end` is a root or a run of separators; the runtime returns the
    // prefix it already walked instead of an empty name.
    let from = if start == end { 0 } else { start };
    path.get(from..end).unwrap_or("").to_owned()
}

pub(super) fn path_parent(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut end = bytes.len();
    while end > 1 && path_sep(bytes[end - 1]) { end -= 1; }
    let mut at = end;
    while at > 0 && !path_sep(bytes[at - 1]) { at -= 1; }
    if at == 0 { return String::new(); }
    let mut stop = at;
    while stop > 1 && path_sep(bytes[stop - 1]) { stop -= 1; }
    // `C:/name` keeps its drive prefix as the parent.
    if stop == 2 && bytes[1] == b':' && at > stop { stop = at; }
    path.get(..stop).unwrap_or("").to_owned()
}
