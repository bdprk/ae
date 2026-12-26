//! Filesystem builtins for the MIR host adapter.

use std::fs;

use super::{as_str, need, wrap_result};
use crate::eval::{MirEvalError, MirValue};
use crate::ir::BasicBlockId;

fn strip_verbatim_prefix(path: &str) -> String {
    path.strip_prefix(r"\\?\")
        .unwrap_or(path)
        .to_string()
}

fn fs_err(err: &std::io::Error) -> String {
    if err.kind() == std::io::ErrorKind::NotFound {
        "No such file or directory".to_string()
    } else {
        err.to_string()
    }
}

pub(super) fn read_path(
    _host: &mut super::BuiltinHost,
    body: &crate::ir::Body,
    dest: &crate::ir::Place,
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let path = as_str(block, need(block, args, 0, name)?)?;
    let result = match name {
        "read_link" => fs::read_link(&path).map(|p| p.to_string_lossy().into_owned()),
        "real_path" => fs::canonicalize(&path).map(|p| strip_verbatim_prefix(&p.to_string_lossy())),
        _ => fs::read_to_string(&path),
    };
    match result {
        Ok(text) => wrap_result(body, dest, block, true, MirValue::String(text)),
        Err(err) => wrap_result(
            body,
            dest,
            block,
            false,
            MirValue::String(fs_err(&err)),
        ),
    }
}

pub(super) fn fs_status(
    body: &crate::ir::Body,
    dest: &crate::ir::Place,
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let path = as_str(block, need(block, args, 0, name)?)?;
    let result = match name {
        "create_dir" => fs::create_dir_all(&path),
        "remove_file" => fs::remove_file(&path),
        "remove_dir" => fs::remove_dir_all(&path),
        _ => std::env::set_current_dir(&path),
    };
    match result {
        Ok(()) => wrap_result(body, dest, block, true, MirValue::Unit),
        Err(err) => wrap_result(body, dest, block, false, MirValue::String(err.to_string())),
    }
}

pub(super) fn fs_pair(
    body: &crate::ir::Body,
    dest: &crate::ir::Place,
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let a = as_str(block, need(block, args, 0, name)?)?;
    let b = as_str(block, need(block, args, 1, name)?)?;
    let result = match name {
        "copy_file" => fs::copy(&a, &b).map(|_| ()),
        "rename_path" => fs::rename(&a, &b),
        _ => {
            #[cfg(windows)]
            {
                std::os::windows::fs::symlink_file(&b, &a)
            }
            #[cfg(not(windows))]
            {
                std::os::unix::fs::symlink(&b, &a)
            }
        }
    };
    match result {
        Ok(()) => wrap_result(body, dest, block, true, MirValue::Unit),
        Err(err) => wrap_result(body, dest, block, false, MirValue::String(err.to_string())),
    }
}

pub(super) fn list_dir(
    body: &crate::ir::Body,
    dest: &crate::ir::Place,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let path = as_str(block, need(block, args, 0, "list_dir")?)?;
    match fs::read_dir(&path) {
        Ok(entries) => {
            let mut names = Vec::new();
            for entry in entries.flatten() {
                names.push(MirValue::String(
                    entry.file_name().to_string_lossy().into_owned(),
                ));
            }
            names.sort_by(|a, b| match (a, b) {
                (MirValue::String(x), MirValue::String(y)) => x.cmp(y),
                _ => std::cmp::Ordering::Equal,
            });
            wrap_result(body, dest, block, true, MirValue::vector(names))
        }
        Err(err) => wrap_result(
            body,
            dest,
            block,
            false,
            MirValue::String(err.to_string()),
        ),
    }
}

pub(super) fn write_path(
    body: &crate::ir::Body,
    dest: &crate::ir::Place,
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let path = as_str(block, need(block, args, 0, name)?)?;
    let text = as_str(block, need(block, args, 1, name)?)?;
    let written = text.len() as i64;
    let result = if name == "append_file" {
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
    } else {
        fs::write(&path, text)
    };
    match result {
        Ok(()) => wrap_result(body, dest, block, true, MirValue::i64(written)),
        Err(_) => wrap_result(
            body,
            dest,
            block,
            false,
            MirValue::String("cannot open file".to_string()),
        ),
    }
}
