//! Builtin implementations for [`super::BuiltinHost`].

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use ae_ty::IntTy;

use super::{
    BuiltinHost, HostCall, as_int, as_map, as_seq, as_str, as_vector, need, wrap_result,
};
use super::fs::{fs_pair, fs_status, list_dir, read_path, write_path};
use super::math::{float_binop, float_unop, min_max, parse_f64, parse_int, wrap_arith};
use crate::eval::{MirEvalError, MirValue};

pub(super) fn dispatch(host: &mut BuiltinHost, call: HostCall<'_>) -> Result<MirValue, MirEvalError> {
    let HostCall {
        body,
        block,
        name,
        args,
        destination,
    } = call;
    match name {
        "print" => print_value(host, block, args.first()),
        "exit" => {
            let code = as_int(block, args.first().unwrap_or(&MirValue::i64(0)))? as u8;
            host.lock().exit_code = Some(code);
            Err(MirEvalError::ProgramExit { code })
        }
        "args" => Ok(MirValue::vector(
            host.lock().args.iter().cloned().map(MirValue::String).collect(),
        )),
        "str_concat" => {
            let a = as_str(block, need(block, &args, 0, name)?)?;
            let b = as_str(block, need(block, &args, 1, name)?)?;
            Ok(MirValue::String(a + &b))
        }
        "str_eq" | "str_ne" => {
            let a = as_str(block, need(block, &args, 0, name)?)?;
            let b = as_str(block, need(block, &args, 1, name)?)?;
            let eq = a == b;
            Ok(MirValue::Bool(if name == "str_eq" { eq } else { !eq }))
        }
        "string_view" => Ok(MirValue::String(as_str(
            block,
            need(block, &args, 0, name)?,
        )?)),
        "slice" | "slice_view" => slice_str(block, &args),
        "to_string" => to_string(block, need(block, &args, 0, name)?),
        "float_to_string" => match need(block, &args, 0, name)?.peel() {
            MirValue::Float(v, _) => Ok(MirValue::String(format_float(v))),
            other => Err(ty_err(block, "float", &other)),
        },
        "starts_with" | "ends_with" | "contains" => str_pred(block, name, &args),
        "find" => {
            let hay = as_str(block, need(block, &args, 0, name)?)?;
            let needle = as_str(block, need(block, &args, 1, name)?)?;
            match hay.find(&needle) {
                Some(at) => wrap_result(body, destination, block, true, MirValue::i64(at as i64)),
                None => wrap_result(
                    body,
                    destination,
                    block,
                    false,
                    MirValue::String("substring not found".to_string()),
                ),
            }
        }
        "trim" => Ok(MirValue::String(
            as_str(block, need(block, &args, 0, name)?)?
                .trim()
                .to_string(),
        )),
        "replace" => {
            let s = as_str(block, need(block, &args, 0, name)?)?;
            let from = as_str(block, need(block, &args, 1, name)?)?;
            let to = as_str(block, need(block, &args, 2, name)?)?;
            Ok(MirValue::String(s.replace(&from, &to)))
        }
        "repeat" => {
            let s = as_str(block, need(block, &args, 0, name)?)?;
            let n = as_int(block, need(block, &args, 1, name)?)?.max(0) as usize;
            Ok(MirValue::String(s.repeat(n)))
        }
        "join" => join_vec(block, &args),
        "split" | "lines" => split_str(block, name, &args),
        "utf8_len" => Ok(MirValue::i64(
            as_str(block, need(block, &args, 0, name)?)?
                .chars()
                .count() as i64,
        )),
        "vec_new" | "strvec_new" | "f64vec_new" => Ok(MirValue::vector(args)),
        "vec_push" => {
            let vec = as_vector(block, need(block, &args, 0, name)?)?;
            vec.borrow_mut()
                .push(need(block, &args, 1, name)?.peel());
            Ok(MirValue::Unit)
        }
        "vec_pop" => {
            let vec = as_vector(block, need(block, &args, 0, name)?)?;
            vec.borrow_mut().pop().ok_or(MirEvalError::AssertionFailed {
                block,
                message: "pop from empty vector".to_string(),
            })
        }
        "vec_index" | "vec_index_of" | "slice_index" => vec_index(block, &args),
        "vec_take_elem" => {
            let vec = as_vector(block, need(block, &args, 0, name)?)?;
            let idx = as_int(block, need(block, &args, 1, name)?)?;
            let mut elems = vec.borrow_mut();
            if idx < 0 || (idx as usize) >= elems.len() {
                return Err(MirEvalError::IndexOutOfBounds {
                    block,
                    index: idx,
                    len: elems.len(),
                });
            }
            // C `ae_vec_take_*` copies the element and zeroes the slot; length stays.
            let taken = elems[idx as usize].clone();
            elems[idx as usize] = MirValue::Unit;
            Ok(taken)
        }
        "vec_insert" => {
            let vec = as_vector(block, need(block, &args, 0, name)?)?;
            let idx = as_int(block, need(block, &args, 1, name)?)?;
            let mut elems = vec.borrow_mut();
            if idx < 0 || (idx as usize) > elems.len() {
                return Err(MirEvalError::AssertionFailed {
                    block,
                    message: "vector insert index out of bounds".to_string(),
                });
            }
            elems.insert(idx as usize, need(block, &args, 2, name)?.peel());
            Ok(MirValue::Unit)
        }
        "vec_remove_at" => {
            let vec = as_vector(block, need(block, &args, 0, name)?)?;
            let idx = as_int(block, need(block, &args, 1, name)?)?;
            let mut elems = vec.borrow_mut();
            if idx < 0 || (idx as usize) >= elems.len() {
                return Err(MirEvalError::IndexOutOfBounds {
                    block,
                    index: idx,
                    len: elems.len(),
                });
            }
            Ok(elems.remove(idx as usize))
        }
        "vec_store" | "slice_store" => {
            let seq = as_seq(block, need(block, &args, 0, name)?)?;
            let idx = as_int(block, need(block, &args, 1, name)?)?;
            if idx < 0 || (idx as usize) >= seq.len {
                return Err(MirEvalError::IndexOutOfBounds {
                    block,
                    index: idx,
                    len: seq.len,
                });
            }
            let slot = seq.start + idx as usize;
            let old = seq.buf.borrow()[slot].clone();
            seq.buf.borrow_mut()[slot] = need(block, &args, 2, name)?.peel();
            Ok(old)
        }
        "vec_check" => {
            let seq = as_seq(block, need(block, &args, 0, name)?)?;
            let idx = as_int(block, need(block, &args, 1, name)?)?;
            if idx < 0 || (idx as usize) >= seq.len {
                return Err(MirEvalError::IndexOutOfBounds {
                    block,
                    index: idx,
                    len: seq.len,
                });
            }
            Ok(MirValue::i64(idx as i64))
        }
        "slice_of" => match need(block, &args, 0, name)?.peel() {
            MirValue::Vector(buf) => {
                let len = buf.borrow().len();
                Ok(MirValue::slice(buf, 0, len))
            }
            MirValue::Slice { buf, start, len } => Ok(MirValue::slice(buf, start, len)),
            MirValue::Array(elems) => {
                let len = elems.len();
                Ok(MirValue::slice(
                    std::rc::Rc::new(std::cell::RefCell::new(elems)),
                    0,
                    len,
                ))
            }
            other => Ok(other),
        },
        "slice_range" => slice_range(block, &args),
        "bytes" => {
            let s = as_str(block, need(block, &args, 0, name)?)?;
            // Pure MIR types `bytes` as `Vec[i64]`; keep the stored integers
            // wide enough for the UTF-8 shifts the std tables perform.
            Ok(MirValue::vector(
                s.bytes().map(|b| MirValue::i64(i64::from(b))).collect(),
            ))
        }
        "sort" | "sort_strings" => {
            sort_vec(block, need(block, &args, 0, name)?, false)?;
            Ok(MirValue::Unit)
        }
        "reverse" | "reverse_strings" => {
            as_vector(block, need(block, &args, 0, name)?)?
                .borrow_mut()
                .reverse();
            Ok(MirValue::Unit)
        }
        "map_new" | "f64map_new" | "strmap_new" => Ok(MirValue::map(Vec::new())),
        "map_put" => {
            let map = as_map(block, need(block, &args, 0, name)?)?;
            let key = super::map::map_key(block, need(block, &args, 1, name)?)?;
            let value = need(block, &args, 2, name)?.peel();
            let mut entries = map.borrow_mut();
            if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| *k == key) {
                *slot = value;
            } else {
                entries.push((key, value));
            }
            Ok(MirValue::Unit)
        }
        "map_get" => super::map::map_get(body, destination, block, &args),
        "map_has" => {
            let map = as_map(block, need(block, &args, 0, name)?)?;
            let key = super::map::map_key(block, need(block, &args, 1, name)?)?;
            Ok(MirValue::Bool(
                map.borrow().iter().any(|(k, _)| *k == key),
            ))
        }
        "map_remove" => {
            let map = as_map(block, need(block, &args, 0, name)?)?;
            let key = super::map::map_key(block, need(block, &args, 1, name)?)?;
            let mut entries = map.borrow_mut();
            let before = entries.len();
            entries.retain(|(k, _)| *k != key);
            Ok(MirValue::Bool(entries.len() != before))
        }
        "map_inc" => super::map::map_inc(block, &args),
        "keys" | "map_keys" => {
            super::map::map_keys(body, destination, block, need(block, &args, 0, name)?)
        }
        "map_values" => super::map::map_values(block, need(block, &args, 0, name)?),
        "read_file" | "read_link" | "real_path" => read_path(host, body, destination, block, name, &args),
        "write_file" | "append_file" => write_path(body, destination, block, name, &args),
        "create_dir" | "remove_file" | "remove_dir" | "set_cwd" => {
            fs_status(body, destination, block, name, &args)
        }
        "copy_file" | "rename_path" | "symlink" => {
            fs_pair(body, destination, block, name, &args)
        }
        "list_dir" => list_dir(body, destination, block, &args),
        "write_stdout" => write_std(host, block, &args, false),
        "write_stderr" => write_std(host, block, &args, true),
        "path_exists" => Ok(MirValue::Bool(fs::metadata(as_str(
            block,
            need(block, &args, 0, name)?,
        )?)
        .is_ok())),
        "path_is_dir" => Ok(MirValue::Bool(
            fs::metadata(as_str(block, need(block, &args, 0, name)?)?)
                .map(|m| m.is_dir())
                .unwrap_or(false),
        )),
        "path_join" => {
            let a = as_str(block, need(block, &args, 0, name)?)?;
            let b = as_str(block, need(block, &args, 1, name)?)?;
            Ok(MirValue::String(path_join(&a, &b)))
        }
        "path_name" => Ok(MirValue::String(path_name(&as_str(
            block,
            need(block, &args, 0, name)?,
        )?))),
        "path_parent" => Ok(MirValue::String(path_parent(&as_str(
            block,
            need(block, &args, 0, name)?,
        )?))),
        "cwd" => match std::env::current_dir() {
            Ok(path) => wrap_result(
                body,
                destination,
                block,
                true,
                MirValue::String(path.to_string_lossy().into_owned()),
            ),
            Err(err) => wrap_result(
                body,
                destination,
                block,
                false,
                MirValue::String(err.to_string()),
            ),
        },
        "env" => match std::env::var(as_str(block, need(block, &args, 0, name)?)?) {
            Ok(value) => wrap_result(body, destination, block, true, MirValue::String(value)),
            Err(_) => wrap_result(
                body,
                destination,
                block,
                false,
                MirValue::String("environment variable not found".to_string()),
            ),
        },
        "json_get" | "json_int" | "json_len" | "json_bool" | "json_has" => {
            super::json::json_call(body, destination, block, name, &args)
        }
        "now_ms" | "ae_mono_ms" => Ok(MirValue::i64(now_ms())),
        "now_s" => Ok(MirValue::i64(now_ms() / 1000)),
        "file_info" => file_info(body, destination, block, &args),
        "tokens" => {
            let text = as_str(block, need(block, &args, 0, name)?)?;
            let sep = as_str(block, need(block, &args, 1, name)?)?;
            Ok(MirValue::Tokens(std::rc::Rc::new(std::cell::RefCell::new(
                crate::eval::TokenCursor {
                    text,
                    sep,
                    pos: 0,
                    done: false,
                    current: String::new(),
                },
            ))))
        }
        "reset_tokens" => {
            if let MirValue::Tokens(cursor) = need(block, &args, 0, name)?.peel() {
                let mut c = cursor.borrow_mut();
                c.pos = 0;
                c.done = false;
                c.current.clear();
            }
            Ok(MirValue::Unit)
        }
        "advance_tokens" => advance_tokens(block, need(block, &args, 0, name)?),
        "tokens_current" => match need(block, &args, 0, name)?.peel() {
            MirValue::Tokens(cursor) => Ok(MirValue::String(cursor.borrow().current.clone())),
            other => Err(ty_err(block, "tokens", &other)),
        },
        "sleep_ms" => {
            let ms = as_int(block, need(block, &args, 0, name)?)?.max(0) as u64;
            std::thread::sleep(std::time::Duration::from_millis(ms));
            Ok(MirValue::i64(ms as i64))
        }
        "sqrt" | "floor" | "ceil" | "round" | "exp" | "log" | "sin" | "cos" | "abs" => {
            float_unop(block, name, need(block, &args, 0, name)?)
        }
        "pow" | "atan2" => float_binop(block, name, &args),
        "min" | "max" | "int_min" | "int_max" => min_max(block, name, &args),
        "array_index" => {
            let index = as_int(block, need(block, &args, 0, name)?)?;
            let len = as_int(block, need(block, &args, 1, name)?)?;
            if index < 0 || index >= len {
                return Err(MirEvalError::IndexOutOfBounds {
                    block,
                    index,
                    len: len.max(0) as usize,
                });
            }
            Ok(MirValue::i64(index as i64))
        }
        "int_abs" => {
            let v = as_int(block, need(block, &args, 0, name)?)?;
            Ok(MirValue::Int(v.abs(), IntTy::I64))
        }
        "to_f64_checked" => {
            let v = as_int(block, need(block, &args, 0, name)?)?;
            if !(-9_007_199_254_740_992..=9_007_199_254_740_992).contains(&v) {
                return Err(MirEvalError::AssertionFailed {
                    block,
                    message: "i64 to f64 conversion would lose precision".to_string(),
                });
            }
            Ok(MirValue::f64(v as f64))
        }
        "to_i64" => super::math::to_i64(body, destination, block, need(block, &args, 0, name)?),
        "parse_int" => parse_int(body, destination, block, &args),
        "parse_f64" => parse_f64(body, destination, block, &args),
        "wrapping_add" | "wrapping_sub" | "wrapping_mul" => wrap_arith(block, name, &args),
        "wrapping_neg" => super::math::wrap_neg(block, need(block, &args, 0, name)?),
        other => super::ext::dispatch(host, body, destination, block, other, &args),
    }
}

fn ty_err(block: BasicBlockId, expected: &str, found: &MirValue) -> MirEvalError {
    MirEvalError::TypeMismatch {
        block,
        detail: format!("expected {expected}, found {found:?}"),
    }
}

fn print_value(
    host: &mut BuiltinHost,
    block: BasicBlockId,
    value: Option<&MirValue>,
) -> Result<MirValue, MirEvalError> {
    let value = value.ok_or_else(|| MirEvalError::TypeMismatch {
        block,
        detail: "print needs one value".to_string(),
    })?;
    let line = match value.peel() {
        MirValue::Int(v, ity) if ity.signed() => format!("{v}"),
        MirValue::Int(v, _) => format!("{}", v as u128),
        MirValue::Bool(b) => {
            if b {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        MirValue::Char(ch) => ch.to_string(),
        MirValue::Float(v, _) => format_float(v),
        MirValue::String(s) => s,
        MirValue::Unit => String::new(),
        other => {
            return Err(MirEvalError::UnsupportedFeature {
                block,
                detail: format!("print of {other:?} is not supported"),
            });
        }
    };
    {
        let mut inner = host.lock();
        inner.stdout.push_str(&line);
        inner.stdout.push('\n');
    }
    Ok(MirValue::Unit)
}

fn format_float(v: f64) -> String {
    super::math::format_float(v)
}

fn slice_str(block: BasicBlockId, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    let s = as_str(block, need(block, args, 0, "slice")?)?;
    let start = as_int(block, need(block, args, 1, "slice")?)?;
    let end = as_int(block, need(block, args, 2, "slice")?)?;
    let bytes = s.as_bytes();
    if start < 0 || end < start || (end as usize) > bytes.len() {
        return Err(MirEvalError::IndexOutOfBounds {
            block,
            index: start,
            len: bytes.len(),
        });
    }
    let slice = std::str::from_utf8(&bytes[start as usize..end as usize]).map_err(|_| {
        MirEvalError::TypeMismatch {
            block,
            detail: "slice is not valid UTF-8".to_string(),
        }
    })?;
    Ok(MirValue::String(slice.to_string()))
}

fn to_string(block: BasicBlockId, value: &MirValue) -> Result<MirValue, MirEvalError> {
    Ok(MirValue::String(match value.peel() {
        MirValue::Int(v, IntTy::U64 | IntTy::Usize) => {
            format!("{}", v as u128)
        }
        MirValue::Int(v, _) => format!("{v}"),
        MirValue::Char(ch) => ch.to_string(),
        MirValue::Bool(true) => "true".to_string(),
        MirValue::Bool(false) => "false".to_string(),
        MirValue::Float(v, _) => format_float(v),
        other => return Err(ty_err(block, "printable scalar", &other)),
    }))
}

fn str_pred(block: BasicBlockId, name: &str, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    let a = as_str(block, need(block, args, 0, name)?)?;
    let b = as_str(block, need(block, args, 1, name)?)?;
    Ok(MirValue::Bool(match name {
        "starts_with" => a.starts_with(&b),
        "ends_with" => a.ends_with(&b),
        _ => a.contains(&b),
    }))
}

fn join_vec(block: BasicBlockId, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    let vec = as_vector(block, need(block, args, 0, "join")?)?;
    let sep = as_str(block, need(block, args, 1, "join")?)?;
    let mut parts = Vec::new();
    for elem in vec.borrow().iter() {
        parts.push(as_str(block, elem)?);
    }
    Ok(MirValue::String(parts.join(&sep)))
}

fn split_str(block: BasicBlockId, name: &str, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    let s = as_str(block, need(block, args, 0, name)?)?;
    let parts: Vec<MirValue> = if name == "lines" {
        split_lines(&s)
            .into_iter()
            .map(MirValue::String)
            .collect()
    } else {
        let sep = as_str(block, need(block, args, 1, name)?)?;
        s.split(&sep)
            .map(|p| MirValue::String(p.to_string()))
            .collect()
    };
    Ok(MirValue::vector(parts))
}

fn split_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|part| part.strip_suffix('\r').unwrap_or(part).to_string())
        .collect();
    if lines.last().is_some_and(|last| last.is_empty()) {
        lines.pop();
    }
    lines
}

fn vec_index(block: BasicBlockId, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    let seq = as_seq(block, need(block, args, 0, "vec_index")?)?;
    let idx = as_int(block, need(block, args, 1, "vec_index")?)?;
    if idx < 0 || (idx as usize) >= seq.len {
        return Err(MirEvalError::IndexOutOfBounds {
            block,
            index: idx,
            len: seq.len,
        });
    }
    Ok(MirValue::borrow_view(
        &mut seq.buf.borrow_mut()[seq.start + idx as usize],
    ))
}

fn slice_range(block: BasicBlockId, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    let seq = as_seq(block, need(block, args, 0, "slice_range")?)?;
    let start = as_int(block, need(block, args, 1, "slice_range")?)?;
    let end = as_int(block, need(block, args, 2, "slice_range")?)?;
    if start < 0 || end < start || (end as usize) > seq.len {
        return Err(MirEvalError::Trap {
            block,
            message: "slice range out of bounds".to_string(),
        });
    }
    Ok(MirValue::slice(
        seq.buf,
        seq.start + start as usize,
        (end - start) as usize,
    ))
}

fn sort_vec(block: BasicBlockId, value: &MirValue, _strings: bool) -> Result<(), MirEvalError> {
    let vec = as_vector(block, value)?;
    vec.borrow_mut().sort_by(|a, b| match (a.peel(), b.peel()) {
        (MirValue::Int(x, _), MirValue::Int(y, _)) => x.cmp(&y),
        (MirValue::Float(x, _), MirValue::Float(y, _)) => super::math::float_order(x, y),
        (MirValue::String(x), MirValue::String(y)) => x.cmp(&y),
        _ => std::cmp::Ordering::Equal,
    });
    Ok(())
}

fn write_std(
    host: &mut BuiltinHost,
    block: BasicBlockId,
    args: &[MirValue],
    stderr: bool,
) -> Result<MirValue, MirEvalError> {
    let text = as_str(block, need(block, args, 0, "write")?)?;
    if stderr {
        host.lock().stderr.push_str(&text);
    } else {
        host.lock().stdout.push_str(&text);
    }
    Ok(MirValue::i64(text.len() as i64))
}

fn path_join(dir: &str, name: &str) -> String {
    if name.is_empty() {
        return dir.to_string();
    }
    if dir.is_empty() {
        return name.to_string();
    }
    if name.starts_with('/') || name.starts_with('\\') || name.as_bytes().get(1) == Some(&b':') {
        return name.to_string();
    }
    if dir.ends_with('/') || dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

fn file_info(
    body: &crate::ir::Body,
    dest: &crate::ir::Place,
    block: BasicBlockId,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let path = as_str(block, need(block, args, 0, "file_info")?)?;
    match fs::metadata(&path) {
        Ok(meta) => {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            wrap_result(
                body,
                dest,
                block,
                true,
                MirValue::Aggregate {
                    kind: crate::ir::AggregateKind::Struct(0),
                    fields: vec![
                        MirValue::i64(meta.len() as i64),
                        MirValue::i64(mtime),
                        MirValue::Bool(meta.is_dir()),
                    ],
                },
            )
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

fn advance_tokens(block: BasicBlockId, value: &MirValue) -> Result<MirValue, MirEvalError> {
    let MirValue::Tokens(cursor) = value.peel() else {
        return Err(ty_err(block, "tokens", &value.peel()));
    };
    let mut c = cursor.borrow_mut();
    if c.done {
        return Ok(MirValue::Bool(false));
    }
    let rest = &c.text[c.pos.min(c.text.len())..];
    if let Some(at) = rest.find(&c.sep) {
        c.current = rest[..at].to_string();
        c.pos += at + c.sep.len();
    } else {
        c.current = rest.to_string();
        c.pos = c.text.len();
        c.done = true;
    }
    Ok(MirValue::Bool(true))
}

fn is_separator(c: u8) -> bool {
    c == b'/' || c == b'\\'
}

fn path_name(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut end = bytes.len();
    while end > 1 && is_separator(bytes[end - 1]) {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && !is_separator(bytes[start - 1]) {
        start -= 1;
    }
    if start == end {
        path[..end].to_string()
    } else {
        path[start..end].to_string()
    }
}

fn path_parent(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut end = bytes.len();
    while end > 1 && is_separator(bytes[end - 1]) {
        end -= 1;
    }
    let mut at = end;
    while at > 0 && !is_separator(bytes[at - 1]) {
        at -= 1;
    }
    if at == 0 {
        return String::new();
    }
    let mut stop = at;
    while stop > 1 && is_separator(bytes[stop - 1]) {
        stop -= 1;
    }
    if stop == 2 && bytes[1] == b':' && at > stop {
        stop = at;
    }
    if stop == 1 && is_separator(bytes[0]) {
        stop = 1;
    }
    path[..stop].to_string()
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

use crate::ir::BasicBlockId;
