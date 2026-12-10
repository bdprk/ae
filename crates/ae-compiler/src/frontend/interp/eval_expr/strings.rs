//! String, tokenization, slicing, and text-parsing expression evaluation.

use std::collections::HashMap;

use super::super::*;

pub(super) fn eval_string_expr(
    env: &mut Env<'_>,
    expr: &Expr,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Result<Val, Flow> {
    match expr {
        Expr::Join(id, sep_expr, _, line, col) => {
            let sep = match eval_expr(env, sep_expr, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: join separator".to_owned())),
            };
            match read_var(locals, caller_locals, *id, *line, *col)? {
                Val::VecS(v) => Ok(Val::Str(v.join(&sep))),
                _ => Err(Flow::Trap("internal: join on non-strvec".to_owned())),
            }
        }
        Expr::Bytes(inner, ..) => {
            let text = match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: bytes operand".to_owned())),
            };
            Ok(Val::VecI(
                text.as_bytes().iter().map(|byte| *byte as i64).collect(),
            ))
        }
        Expr::Contains(haystack, needle, ..) => {
            let hay = match eval_expr(env, haystack, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: contains haystack".to_owned())),
            };
            let needle = match eval_expr(env, needle, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: contains needle".to_owned())),
            };
            Ok(Val::Bool(hay.contains(&needle)))
        }
        Expr::ToI64(inner, ..) => {
            let value = eval_expr(env, inner, locals, caller_locals, false)?;
            match value {
                Val::Int(n) => {
                    let (eid, ok, _) = result_enum_of(env, "IntResult")
                        .ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
                    Ok(Val::Enum(eid, ok, vec![Val::Int(n)]))
                }
                Val::Float(x) => {
                    let (eid, ok, err) = result_enum_of(env, "IntResult")
                        .ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
                    if !x.is_finite() {
                        return Ok(Val::Enum(
                            eid,
                            err,
                            vec![Val::Str("f64 value is not finite".to_owned())],
                        ));
                    }
                    if x < -9223372036854775808.0 || x >= 9223372036854775808.0 {
                        return Ok(Val::Enum(
                            eid,
                            err,
                            vec![Val::Str("f64 value is outside the i64 range".to_owned())],
                        ));
                    }
                    let converted = x as i64;
                    if converted as f64 != x {
                        return Ok(Val::Enum(
                            eid,
                            err,
                            vec![Val::Str("f64 value is not an exact integer".to_owned())],
                        ));
                    }
                    Ok(Val::Enum(eid, ok, vec![Val::Int(converted)]))
                }
                _ => Err(Flow::Trap("internal: to_i64 operand".to_owned())),
            }
        }
        Expr::Trim(inner, _, _) => match eval_expr(env, inner, locals, caller_locals, false)? {
            Val::Str(s) => Ok(Val::Str(s.trim().to_owned())),
            _ => Err(Flow::Trap("internal: trim operand".to_owned())),
        },
        Expr::StrReplace(s, from, to, line, col) => {
            let text = match eval_expr(env, s, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: str_replace text".to_owned())),
            };
            let from = match eval_expr(env, from, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: str_replace from".to_owned())),
            };
            let to = match eval_expr(env, to, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: str_replace to".to_owned())),
            };
            if from.is_empty() {
                return Err(trap("empty separator", *line, *col));
            }
            if !text.contains(&from) {
                return Ok(Val::Str(text));
            }
            Ok(Val::Str(text.replace(&from, &to)))
        }
        Expr::StrRepeat(s, n, line, col) => {
            let text = match eval_expr(env, s, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: str_repeat text".to_owned())),
            };
            let count = match eval_expr(env, n, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: str_repeat count".to_owned())),
            };
            if count < 0 {
                return Err(trap("negative repeat count", *line, *col));
            }
            if !text.is_empty() && count > i64::MAX / (text.len() as i64) {
                return Err(trap("string too long", *line, *col));
            }
            Ok(Val::Str(text.repeat(count as usize)))
        }
        Expr::StartsWith(a, b) | Expr::EndsWith(a, b) => {
            let is_start = matches!(expr, Expr::StartsWith(..));
            let hay = match eval_expr(env, a, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: starts/ends operand".to_owned())),
            };
            let prefix = match eval_expr(env, b, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: starts/ends operand".to_owned())),
            };
            Ok(Val::Bool(if is_start {
                hay.starts_with(&prefix)
            } else {
                hay.ends_with(&prefix)
            }))
        }
        Expr::Find(text, pattern, ..) => {
            let hay = match eval_expr(env, text, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: find text".to_owned())),
            };
            let needle = match eval_expr(env, pattern, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: find pattern".to_owned())),
            };
            let (eid, ok, err) = result_enum_of(env, "IntResult")
                .ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            match hay.find(&needle) {
                Some(offset) => Ok(Val::Enum(eid, ok, vec![Val::Int(offset as i64)])),
                None => Ok(Val::Enum(
                    eid,
                    err,
                    vec![Val::Str("substring not found".to_owned())],
                )),
            }
        }
        Expr::Utf8Prefix(text, limit, line, col) => {
            let s = match eval_expr(env, text, locals, caller_locals, false)? {
                Val::Str(v) => v,
                _ => return Err(Flow::Trap("internal: utf8_prefix text".to_owned())),
            };
            let n = match eval_expr(env, limit, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: utf8_prefix limit".to_owned())),
            };
            if n < 0 {
                return Err(trap("character index out of bounds", *line, *col));
            }
            let out: String = s.chars().take(n as usize).collect();
            Ok(Val::Str(out))
        }
        Expr::Utf8Len(inner, _, _) => {
            match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Str(s) => Ok(Val::Int(s.chars().count() as i64)),
                _ => Err(Flow::Trap("internal: utf8_len operand".to_owned())),
            }
        }
        Expr::Tokens(id, field, sep, ..) => {
            let sep = match eval_expr(env, sep, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: tokenize separator".to_owned())),
            };
            let base_val = read_var(locals, caller_locals, *id, 0, 0)?;
            let base = match (&base_val, field) {
                (Val::Str(text), None) => text.clone(),
                (Val::Struct(_, fields), Some(fname)) => match fields.get(fname) {
                    Some(Val::Str(text)) => text.clone(),
                    _ => return Err(Flow::Trap("internal: tokenize field".to_owned())),
                },
                _ => return Err(Flow::Trap("internal: tokenize base".to_owned())),
            };
            Ok(Val::Tokens {
                base: Rc::from(base),
                sep: Rc::from(sep),
            })
        }
        Expr::SliceView(base, field, start, end, line, col) => {
            let bytes = match read_var(locals, caller_locals, *base, *line, *col)? {
                Val::Str(text) => text,
                Val::Struct(_, fields) => match field {
                    Some(fname) => match fields.get(fname) {
                        Some(Val::Str(text)) => text.clone(),
                        _ => return Err(Flow::Trap("internal: view field".to_owned())),
                    },
                    None => return Err(Flow::Trap("internal: view base".to_owned())),
                },
                _ => return Err(Flow::Trap("internal: view operand".to_owned())),
            };
            let start = match eval_expr(env, start, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: view start".to_owned())),
            };
            let end = match eval_expr(env, end, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: view end".to_owned())),
            };
            slice_utf8(&bytes, start, end, *line, *col)
        }
        Expr::CountLinesWith(text, pattern, ..) => {
            let hay = match eval_expr(env, text, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: count_lines_with text".to_owned())),
            };
            let needle = match eval_expr(env, pattern, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: count_lines_with pattern".to_owned())),
            };
            if hay.is_empty() {
                return Ok(Val::Int(0));
            }
            let mut count = 0i64;
            for line in hay.split(LF_CHAR) {
                if needle.is_empty() || line.contains(&needle) {
                    count += 1;
                }
            }
            Ok(Val::Int(count))
        }
        Expr::Split(base, sep, line, col) => {
            let base = match eval_expr(env, base, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: split operand".to_owned())),
            };
            let sep = match eval_expr(env, sep, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: split separator".to_owned())),
            };
            if sep.is_empty() {
                return Err(trap("empty separator", *line, *col));
            }
            Ok(Val::VecS(
                base.split(&sep).map(|part| part.to_owned()).collect(),
            ))
        }
        Expr::Lines(inner, _, _) => match eval_expr(env, inner, locals, caller_locals, false)? {
            Val::Str(s) => {
                if s.is_empty() {
                    return Ok(Val::VecS(Vec::new()));
                }
                // `\r\n` is one break: the `\r` belongs to the line ending,
                // not to the line (the C backends strip it too).
                let mut lines: Vec<String> = s
                    .split(LF_CHAR)
                    .map(|part| part.strip_suffix('\r').unwrap_or(part).to_owned())
                    .collect();
                if lines.last().map(|last| last.is_empty()).unwrap_or(false) {
                    lines.pop();
                }
                Ok(Val::VecS(lines))
            }
            _ => Err(Flow::Trap("internal: lines operand".to_owned())),
        },
        Expr::Slice(base, start, end, line, col) => {
            let base = match eval_expr(env, base, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: slice operand".to_owned())),
            };
            let start = match eval_expr(env, start, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: slice start".to_owned())),
            };
            let end = match eval_expr(env, end, locals, caller_locals, false)? {
                Val::Int(n) => n,
                _ => return Err(Flow::Trap("internal: slice end".to_owned())),
            };
            slice_utf8(&base, start, end, *line, *col)
        }
        Expr::ParseInt(inner, ..) => {
            let text = match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: parse_int operand".to_owned())),
            };
            parse_int_result(env, &text)
        }
        Expr::ParseF64(inner, line, col) => {
            let text = match eval_expr(env, inner, locals, caller_locals, false)? {
                Val::Str(s) => s,
                _ => return Err(Flow::Trap("internal: parse_f64 operand".to_owned())),
            };
            match text.parse::<f64>() {
                Ok(value) => Ok(Val::Float(value)),
                Err(_) => Err(trap("invalid float literal", *line, *col)),
            }
        }
        Expr::StrEq(a, b, negated) => {
            let Val::Str(sa) = eval_expr(env, a, locals, caller_locals, false)? else {
                return Err(Flow::Trap("internal: streq".to_owned()));
            };
            let Val::Str(sb) = eval_expr(env, b, locals, caller_locals, false)? else {
                return Err(Flow::Trap("internal: streq".to_owned()));
            };
            Ok(Val::Bool(if *negated { sa != sb } else { sa == sb }))
        }
        _ => Err(Flow::Trap("internal: unexpected string expression".to_owned())),
    }
}

fn slice_utf8(bytes: &str, start: i64, end: i64, line: usize, col: usize) -> Result<Val, Flow> {
    if start < 0 || end < start || (end as usize) > bytes.len() {
        // The C backend reports a string slice, not a generic slice.
        return Err(trap("string index out of bounds", line, col));
    }
    let (s, e) = (start as usize, end as usize);
    if !bytes.is_char_boundary(s) || !bytes.is_char_boundary(e) {
        return Err(trap("string index splits a UTF-8 character", line, col));
    }
    Ok(Val::Str(bytes[s..e].to_owned()))
}

fn parse_int_result(env: &Env<'_>, text: &str) -> Result<Val, Flow> {
    let (eid, ok, err) = result_enum_of(env, "IntResult")
        .ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
    let mut at = 0usize;
    let bytes = text.as_bytes();
    let mut negative = false;
    if !bytes.is_empty() && (bytes[0] == b'-' || bytes[0] == b'+') {
        negative = bytes[0] == b'-';
        at = 1;
    }
    if at >= bytes.len() {
        return Ok(Val::Enum(
            eid,
            err,
            vec![Val::Str("empty or sign-only integer".to_owned())],
        ));
    }
    let mut magnitude: u64 = 0;
    let limit: u64 = if negative {
        (u64::MAX - 1) / 2 + 1
    } else {
        i64::MAX as u64
    };
    for &byte in &bytes[at..] {
        if !byte.is_ascii_digit() {
            return Ok(Val::Enum(
                eid,
                err,
                vec![Val::Str("not a base-10 integer".to_owned())],
            ));
        }
        let digit = (byte - b'0') as u64;
        if magnitude > (limit - digit) / 10 {
            return Ok(Val::Enum(
                eid,
                err,
                vec![Val::Str("integer out of i64 range".to_owned())],
            ));
        }
        magnitude = magnitude * 10 + digit;
    }
    let value = if negative {
        if magnitude > (i64::MAX as u64) + 1 {
            return Ok(Val::Enum(
                eid,
                err,
                vec![Val::Str("integer out of i64 range".to_owned())],
            ));
        }
        (0u64).wrapping_sub(magnitude) as i64
    } else {
        if magnitude > i64::MAX as u64 {
            return Ok(Val::Enum(
                eid,
                err,
                vec![Val::Str("integer out of i64 range".to_owned())],
            ));
        }
        magnitude as i64
    };
    Ok(Val::Enum(eid, ok, vec![Val::Int(value)]))
}

pub(in super::super) fn unescape_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('0') => out.push('\0'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}
