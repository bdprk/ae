//! JSON values for the LSP wire format: parsing, serialization and escaping.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Object(map) => map.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            JsonValue::Number(n) => Some(*n as i64),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(arr) => Some(arr),
            _ => None,
        }
    }

    pub fn parse(s: &str) -> Option<JsonValue> {
        let mut chars = s.trim().char_indices().peekable();
        Self::parse_value(&mut chars, s)
    }

    fn parse_value(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        s: &str,
    ) -> Option<JsonValue> {
        Self::skip_whitespace(chars);
        let (_, ch) = *chars.peek()?;
        match ch {
            'n' => {
                Self::consume_str(chars, "null")?;
                Some(JsonValue::Null)
            }
            't' => {
                Self::consume_str(chars, "true")?;
                Some(JsonValue::Bool(true))
            }
            'f' => {
                Self::consume_str(chars, "false")?;
                Some(JsonValue::Bool(false))
            }
            '"' => Self::parse_string(chars, s).map(JsonValue::String),
            '[' => Self::parse_array(chars, s).map(JsonValue::Array),
            '{' => Self::parse_object(chars, s).map(JsonValue::Object),
            '-' | '0'..='9' => Self::parse_number(chars, s).map(JsonValue::Number),
            _ => None,
        }
    }

    fn skip_whitespace(chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>) {
        while let Some((_, ch)) = chars.peek() {
            if ch.is_whitespace() {
                chars.next();
            } else {
                break;
            }
        }
    }

    fn consume_str(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        expected: &str,
    ) -> Option<()> {
        for exp in expected.chars() {
            let (_, ch) = chars.next()?;
            if ch != exp {
                return None;
            }
        }
        Some(())
    }

    fn parse_string(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        _s: &str,
    ) -> Option<String> {
        chars.next();
        let mut out = String::new();
        while let Some((_, ch)) = chars.next() {
            match ch {
                '"' => return Some(out),
                '\\' => {
                    let (_, esc) = chars.next()?;
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\x08'),
                        'f' => out.push('\x0c'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let mut hex = String::new();
                            for _ in 0..4 {
                                hex.push(chars.next()?.1);
                            }
                            let codepoint = u32::from_str_radix(&hex, 16).ok()?;
                            out.push(char::from_u32(codepoint)?);
                        }
                        _ => return None,
                    }
                }
                c => out.push(c),
            }
        }
        None
    }

    fn parse_number(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        s: &str,
    ) -> Option<f64> {
        let (start, _) = *chars.peek()?;
        let mut end = start;
        while let Some((idx, ch)) = chars.peek() {
            if matches!(ch, '0'..='9' | '-' | '+' | '.' | 'e' | 'E') {
                end = *idx + ch.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        s[start..end].parse::<f64>().ok()
    }

    fn parse_array(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        s: &str,
    ) -> Option<Vec<JsonValue>> {
        chars.next();
        let mut elements = Vec::new();
        Self::skip_whitespace(chars);
        if let Some((_, ']')) = chars.peek() {
            chars.next();
            return Some(elements);
        }
        loop {
            let val = Self::parse_value(chars, s)?;
            elements.push(val);
            Self::skip_whitespace(chars);
            match chars.next() {
                Some((_, ']')) => break,
                Some((_, ',')) => Self::skip_whitespace(chars),
                _ => return None,
            }
        }
        Some(elements)
    }

    fn parse_object(
        chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
        s: &str,
    ) -> Option<BTreeMap<String, JsonValue>> {
        chars.next();
        let mut map = BTreeMap::new();
        Self::skip_whitespace(chars);
        if let Some((_, '}')) = chars.peek() {
            chars.next();
            return Some(map);
        }
        loop {
            Self::skip_whitespace(chars);
            let key = Self::parse_string(chars, s)?;
            Self::skip_whitespace(chars);
            if chars.next()?.1 != ':' {
                return None;
            }
            let val = Self::parse_value(chars, s)?;
            map.insert(key, val);
            Self::skip_whitespace(chars);
            match chars.next() {
                Some((_, '}')) => break,
                Some((_, ',')) => Self::skip_whitespace(chars),
                _ => return None,
            }
        }
        Some(map)
    }

    pub fn serialize(&self) -> String {
        match self {
            JsonValue::Null => "null".to_owned(),
            JsonValue::Bool(b) => if *b { "true".to_owned() } else { "false".to_owned() },
            JsonValue::Number(n) => {
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", *n as i64)
                } else {
                    format!("{n}")
                }
            }
            JsonValue::String(s) => format!("\"{}\"", escape_json_str(s)),
            JsonValue::Array(arr) => {
                let items = arr.iter().map(|item| item.serialize()).collect::<Vec<_>>().join(",");
                format!("[{items}]")
            }
            JsonValue::Object(map) => {
                let kvs = map
                    .iter()
                    .map(|(k, v)| format!("\"{}\":{}", escape_json_str(k), v.serialize()))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("{{{kvs}}}")
            }
        }
    }
}

fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}
