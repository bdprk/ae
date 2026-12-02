//! JSON query expression evaluation (`json_get`, `json_bool`, `json_has`, `json_len`, `json_int`).

use std::collections::HashMap;

use super::super::*;

pub(super) fn eval_json_expr(
    env: &mut Env<'_>,
    expr: &Expr,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Result<Val, Flow> {
    match expr {
        Expr::JsonGet(text, path, ..) => {
            let (doc, path) = eval_doc_and_path(env, text, path, locals, caller_locals)?;
            let (eid, ok, err) = result_enum_of(env, "ReadResult")
                .ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            match json_locate(&doc, &path) {
                Ok(raw) => {
                    let decoded = if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
                        json_decode_string(&raw[1..raw.len() - 1])
                    } else {
                        raw
                    };
                    Ok(Val::Enum(eid, ok, vec![Val::Str(decoded)]))
                }
                Err(why) => Ok(Val::Enum(eid, err, vec![Val::Str(why)])),
            }
        }
        Expr::JsonBool(text, path, ..) => {
            let (doc, path) = eval_doc_and_path(env, text, path, locals, caller_locals)?;
            let (eid, ok, err) = result_enum_of(env, "BoolResult")
                .ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            match json_locate(&doc, &path) {
                Err(why) => Ok(Val::Enum(eid, err, vec![Val::Str(why)])),
                Ok(raw) => {
                    let kind = json_value_kind(&raw);
                    if kind == "a boolean" {
                        Ok(Val::Enum(eid, ok, vec![Val::Bool(raw.trim() == "true")]))
                    } else {
                        Ok(Val::Enum(
                            eid,
                            err,
                            vec![Val::Str(format!("'{}' is {}, not a boolean", path, kind))],
                        ))
                    }
                }
            }
        }
        Expr::JsonHas(text, path, ..) => {
            let (doc, path) = eval_doc_and_path(env, text, path, locals, caller_locals)?;
            Ok(Val::Bool(json_locate(&doc, &path).is_ok()))
        }
        Expr::JsonLen(text, path, ..) => {
            let (doc, path) = eval_doc_and_path(env, text, path, locals, caller_locals)?;
            let (eid, ok, err) = result_enum_of(env, "IntResult")
                .ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            match json_locate(&doc, &path) {
                Err(why) => Ok(Val::Enum(eid, err, vec![Val::Str(why)])),
                Ok(raw) => {
                    let bytes = raw.as_bytes();
                    let start = json_skip_ws(bytes, 0);
                    let count = match bytes.get(start) {
                        Some(b'[') => json_array_elements(bytes, start).len() as i64,
                        Some(b'{') => json_object_members(bytes, start).len() as i64,
                        _ => -1,
                    };
                    if count < 0 {
                        return Ok(Val::Enum(
                            eid,
                            err,
                            vec![Val::Str(format!(
                                "'{}' is {}; only arrays and objects have a member count",
                                path, "a value"
                            ))],
                        ));
                    }
                    Ok(Val::Enum(eid, ok, vec![Val::Int(count)]))
                }
            }
        }
        Expr::JsonInt(text, path, ..) => {
            let (doc, path) = eval_doc_and_path(env, text, path, locals, caller_locals)?;
            let (eid, ok, err) = result_enum_of(env, "IntResult")
                .ok_or_else(|| Flow::Trap("internal: result enum missing".to_owned()))?;
            match json_locate(&doc, &path) {
                Err(why) => Ok(Val::Enum(eid, err, vec![Val::Str(why)])),
                Ok(raw) => {
                    let kind = json_value_kind(&raw);
                    if kind != "a number" {
                        return Ok(Val::Enum(
                            eid,
                            err,
                            vec![Val::Str(format!("'{}' is {}, not a number", path, kind))],
                        ));
                    }
                    let trimmed = raw.trim();
                    if trimmed.contains('.') || trimmed.contains('e') || trimmed.contains('E') {
                        return Ok(Val::Enum(
                            eid,
                            err,
                            vec![Val::Str(format!("'{}' is not an integer", path))],
                        ));
                    }
                    match trimmed.parse::<i64>() {
                        Ok(n) => Ok(Val::Enum(eid, ok, vec![Val::Int(n)])),
                        Err(_) => Ok(Val::Enum(
                            eid,
                            err,
                            vec![Val::Str(format!("'{}' does not fit in i64", path))],
                        )),
                    }
                }
            }
        }
        _ => Err(Flow::Trap("internal: unexpected json expression".to_owned())),
    }
}

fn eval_doc_and_path(
    env: &mut Env<'_>,
    text: &Expr,
    path: &Expr,
    locals: &mut HashMap<usize, Val>,
    caller_locals: &mut Option<&mut HashMap<usize, Val>>,
) -> Result<(String, String), Flow> {
    let doc = match eval_expr(env, text, locals, caller_locals, false)? {
        Val::Str(v) => v,
        _ => return Err(Flow::Trap("internal: json text".to_owned())),
    };
    let path = match eval_expr(env, path, locals, caller_locals, false)? {
        Val::Str(v) => v,
        _ => return Err(Flow::Trap("internal: json path".to_owned())),
    };
    Ok((doc, path))
}

fn json_value_kind(raw: &str) -> &'static str {
    match raw.trim().as_bytes().first() {
        Some(b'"') => "a string",
        Some(b'{') => "an object",
        Some(b'[') => "an array",
        Some(b't') | Some(b'f') => "a boolean",
        Some(b'n') => "null",
        Some(_) => "a number",
        None => "nothing",
    }
}
