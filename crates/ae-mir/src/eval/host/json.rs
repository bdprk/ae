//! Minimal JSON path lookup for MIR host builtins.

use super::{as_str, need, wrap_result};
use crate::eval::{MirEvalError, MirValue};
use crate::ir::BasicBlockId;

#[derive(Clone, Debug)]
enum Json {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

pub(super) fn json_call(
    body: &crate::ir::Body,
    dest: &crate::ir::Place,
    block: BasicBlockId,
    name: &str,
    args: &[MirValue],
) -> Result<MirValue, MirEvalError> {
    let doc = as_str(block, need(block, args, 0, name)?)?;
    let path = as_str(block, need(block, args, 1, name)?)?;
    let parsed = parse_json(&doc);
    let found = parsed.as_ref().ok().and_then(|v| locate(v, &path));
    match name {
        "json_has" => Ok(MirValue::Bool(found.is_some())),
        "json_get" => match found {
            Some(v) => wrap_result(body, dest, block, true, MirValue::String(render(v))),
            None => wrap_result(
                body,
                dest,
                block,
                false,
                MirValue::String(parsed.err().unwrap_or_else(|| "json path not found".into())),
            ),
        },
        "json_int" => match found {
            Some(Json::Num(n)) => match n.parse::<i64>() {
                Ok(v) => wrap_result(body, dest, block, true, MirValue::i64(v)),
                Err(_) => wrap_result(
                    body,
                    dest,
                    block,
                    false,
                    MirValue::String("json number is not an integer".into()),
                ),
            },
            _ => wrap_result(
                body,
                dest,
                block,
                false,
                MirValue::String("json path is not a number".into()),
            ),
        },
        "json_len" => match found {
            Some(Json::Arr(items)) => {
                wrap_result(body, dest, block, true, MirValue::i64(items.len() as i64))
            }
            Some(Json::Obj(fields)) => {
                wrap_result(body, dest, block, true, MirValue::i64(fields.len() as i64))
            }
            Some(Json::Str(s)) => {
                wrap_result(body, dest, block, true, MirValue::i64(s.len() as i64))
            }
            _ => wrap_result(
                body,
                dest,
                block,
                false,
                MirValue::String("json path has no length".into()),
            ),
        },
        "json_bool" => match found {
            Some(Json::Bool(b)) => wrap_result(body, dest, block, true, MirValue::Bool(*b)),
            _ => wrap_result(
                body,
                dest,
                block,
                false,
                MirValue::String("json path is not a bool".into()),
            ),
        },
        _ => Err(MirEvalError::UnknownFunction {
            block,
            name: name.to_string(),
        }),
    }
}

fn render(value: &Json) -> String {
    match value {
        Json::Null => "null".into(),
        Json::Bool(true) => "true".into(),
        Json::Bool(false) => "false".into(),
        Json::Num(n) => n.clone(),
        Json::Str(s) => s.clone(),
        Json::Arr(_) | Json::Obj(_) => "object".into(),
    }
}

fn locate<'a>(value: &'a Json, path: &str) -> Option<&'a Json> {
    if path.is_empty() {
        return Some(value);
    }
    let mut cur = value;
    for part in path.split('.') {
        cur = match cur {
            Json::Obj(fields) => fields.iter().find(|(k, _)| k == part).map(|(_, v)| v)?,
            Json::Arr(items) => items.get(part.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(cur)
}

fn parse_json(input: &str) -> Result<Json, String> {
    let mut p = Parser {
        bytes: input.as_bytes(),
        i: 0,
    };
    p.skip();
    let value = p.value()?;
    p.skip();
    if p.i != p.bytes.len() {
        return Err("trailing json data".into());
    }
    Ok(value)
}

struct Parser<'a> {
    bytes: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn skip(&mut self) {
        while self.i < self.bytes.len() && self.bytes[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.skip();
        match self.bytes.get(self.i).copied() {
            Some(b'n') => self.lit(b"null", Json::Null),
            Some(b't') => self.lit(b"true", Json::Bool(true)),
            Some(b'f') => self.lit(b"false", Json::Bool(false)),
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b'[') => self.array(),
            Some(b'{') => self.object(),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err("invalid json".into()),
        }
    }

    fn lit(&mut self, lit: &[u8], value: Json) -> Result<Json, String> {
        if self.bytes[self.i..].starts_with(lit) {
            self.i += lit.len();
            Ok(value)
        } else {
            Err("invalid json literal".into())
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.i += 1;
        let mut out = String::new();
        while self.i < self.bytes.len() {
            match self.bytes[self.i] {
                b'"' => {
                    self.i += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.i += 1;
                    let esc = *self.bytes.get(self.i).ok_or("unterminated json escape")?;
                    self.i += 1;
                    out.push(match esc {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{0008}',
                        b'f' => '\u{000c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hex = std::str::from_utf8(
                                self.bytes.get(self.i..self.i + 4).ok_or("bad unicode escape")?,
                            )
                            .map_err(|_| "bad unicode escape")?;
                            self.i += 4;
                            let cp = u32::from_str_radix(hex, 16).map_err(|_| "bad unicode escape")?;
                            char::from_u32(cp).ok_or("bad unicode escape")?
                        }
                        _ => return Err("bad json escape".into()),
                    });
                }
                ch => {
                    out.push(ch as char);
                    self.i += 1;
                }
            }
        }
        Err("unterminated json string".into())
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.i;
        if self.bytes.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        while self.bytes.get(self.i).is_some_and(|b| b.is_ascii_digit()) {
            self.i += 1;
        }
        if self.bytes.get(self.i) == Some(&b'.') {
            self.i += 1;
            while self.bytes.get(self.i).is_some_and(|b| b.is_ascii_digit()) {
                self.i += 1;
            }
        }
        if matches!(self.bytes.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.bytes.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            while self.bytes.get(self.i).is_some_and(|b| b.is_ascii_digit()) {
                self.i += 1;
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.i]).map_err(|_| "bad json number")?;
        Ok(Json::Num(text.to_string()))
    }

    fn array(&mut self) -> Result<Json, String> {
        self.i += 1;
        let mut items = Vec::new();
        self.skip();
        if self.bytes.get(self.i) == Some(&b']') {
            self.i += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            items.push(self.value()?);
            self.skip();
            match self.bytes.get(self.i) {
                Some(b',') => {
                    self.i += 1;
                }
                Some(b']') => {
                    self.i += 1;
                    return Ok(Json::Arr(items));
                }
                _ => return Err("invalid json array".into()),
            }
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.i += 1;
        let mut fields = Vec::new();
        self.skip();
        if self.bytes.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Ok(Json::Obj(fields));
        }
        loop {
            self.skip();
            if self.bytes.get(self.i) != Some(&b'"') {
                return Err("invalid json object key".into());
            }
            let key = self.string()?;
            self.skip();
            if self.bytes.get(self.i) != Some(&b':') {
                return Err("invalid json object".into());
            }
            self.i += 1;
            fields.push((key, self.value()?));
            self.skip();
            match self.bytes.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Json::Obj(fields));
                }
                _ => return Err("invalid json object".into()),
            }
        }
    }
}
