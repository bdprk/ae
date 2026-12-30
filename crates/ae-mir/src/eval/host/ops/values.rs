use super::*;

pub(super) fn ty_err(block: BasicBlockId, expected: &str, found: &MirValue) -> MirEvalError {
    MirEvalError::TypeMismatch {
        block,
        detail: format!("expected {expected}, found {found:?}"),
    }
}

pub(super) fn print_value(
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

pub(super) fn format_float(v: f64) -> String {
    super::super::math::format_float(v)
}

pub(super) fn slice_str(block: BasicBlockId, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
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

pub(super) fn to_string(block: BasicBlockId, value: &MirValue) -> Result<MirValue, MirEvalError> {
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

pub(super) fn str_pred(block: BasicBlockId, name: &str, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    let a = as_str(block, need(block, args, 0, name)?)?;
    let b = as_str(block, need(block, args, 1, name)?)?;
    Ok(MirValue::Bool(match name {
        "starts_with" => a.starts_with(&b),
        "ends_with" => a.ends_with(&b),
        _ => a.contains(&b),
    }))
}

pub(super) fn join_vec(block: BasicBlockId, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    let vec = as_vector(block, need(block, args, 0, "join")?)?;
    let sep = as_str(block, need(block, args, 1, "join")?)?;
    let mut parts = Vec::new();
    for elem in vec.borrow().iter() {
        parts.push(as_str(block, elem)?);
    }
    Ok(MirValue::String(parts.join(&sep)))
}

pub(super) fn split_str(block: BasicBlockId, name: &str, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
    let s = as_str(block, need(block, args, 0, name)?)?;
    let parts: Vec<MirValue> = if name == "lines" {
        split_lines(&s)
            .into_iter()
            .map(MirValue::String)
            .collect()
    } else {
        let sep = as_str(block, need(block, args, 1, name)?)?;
        if sep.is_empty() {
            return Err(MirEvalError::Trap { block, message: "empty separator".into() });
        }
        s.split(&sep)
            .map(|p| MirValue::String(p.to_string()))
            .collect()
    };
    Ok(MirValue::vector(parts))
}

pub(super) fn split_lines(text: &str) -> Vec<String> {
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

pub(super) fn vec_index(block: BasicBlockId, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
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

pub(super) fn slice_range(block: BasicBlockId, args: &[MirValue]) -> Result<MirValue, MirEvalError> {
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

pub(super) fn sort_vec(block: BasicBlockId, value: &MirValue, _strings: bool) -> Result<(), MirEvalError> {
    let vec = as_vector(block, value)?;
    vec.borrow_mut().sort_by(|a, b| match (a.peel(), b.peel()) {
        (MirValue::Int(x, _), MirValue::Int(y, _)) => x.cmp(&y),
        (MirValue::Float(x, _), MirValue::Float(y, _)) => super::super::math::float_order(x, y),
        (MirValue::String(x), MirValue::String(y)) => x.cmp(&y),
        _ => std::cmp::Ordering::Equal,
    });
    Ok(())
}

pub(super) fn write_std(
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

pub(super) fn path_join(dir: &str, name: &str) -> String {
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

pub(super) fn file_info(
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

pub(super) fn advance_tokens(block: BasicBlockId, value: &MirValue) -> Result<MirValue, MirEvalError> {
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

pub(super) fn is_separator(c: u8) -> bool {
    c == b'/' || c == b'\\'
}

pub(super) fn path_name(path: &str) -> String {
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

pub(super) fn path_parent(path: &str) -> String {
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

pub(super) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
