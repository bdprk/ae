use super::*;

impl<'a> Parser<'a> {
    pub(super) fn parse_string(&mut self) -> Result<String, JsonError> {
        // Skip opening quote.
        let Some(b'"') = self.peek_byte() else {
            return Err(JsonError::new(
                JsonErrorKind::UnexpectedToken,
                self.pos,
                "expected '\"'",
            ));
        };
        self.pos += 1;

        let mut out = String::new();
        loop {
            let Some(b) = self.peek_byte() else {
                return Err(JsonError::new(
                    JsonErrorKind::UnexpectedEof,
                    self.pos,
                    "unterminated JSON string",
                ));
            };

            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }

            if b == b'\\' {
                let esc_pos = self.pos;
                self.pos += 1;
                let Some(esc) = self.peek_byte() else {
                    return Err(JsonError::new(
                        JsonErrorKind::UnexpectedEof,
                        self.pos,
                        "unterminated escape sequence",
                    ));
                };
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\x08'),
                    b'f' => out.push('\x0c'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4(esc_pos)?;
                        let ch = self.decode_utf16_unit(code, esc_pos)?;
                        out.push(ch);
                    }
                    _ => {
                        return Err(JsonError::new(
                            JsonErrorKind::InvalidEscape,
                            esc_pos,
                            format!("invalid escape '\\{}'", esc as char),
                        ));
                    }
                }
                continue;
            }

            if b < 0x20 {
                return Err(JsonError::new(
                    JsonErrorKind::UnescapedControlChar,
                    self.pos,
                    format!("unescaped control character 0x{b:02x} in string"),
                ));
            }

            if b < 0x80 {
                out.push(b as char);
                self.pos += 1;
            } else {
                let rest = &self.input[self.pos..];
                let Some(ch) = rest.chars().next() else {
                    return Err(JsonError::new(
                        JsonErrorKind::UnexpectedEof,
                        self.pos,
                        "unexpected end of UTF-8 sequence",
                    ));
                };
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
    }

    pub(super) fn parse_hex4(&mut self, err_pos: usize) -> Result<u16, JsonError> {
        let Some(slice) = self.bytes.get(self.pos..).and_then(|s| s.get(..4)) else {
            return Err(JsonError::new(
                JsonErrorKind::InvalidEscape,
                err_pos,
                "incomplete \\uXXXX escape",
            ));
        };
        let mut val: u16 = 0;
        for &b in slice {
            let digit = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => {
                    return Err(JsonError::new(
                        JsonErrorKind::InvalidEscape,
                        err_pos,
                        "non-hex digit in \\uXXXX escape",
                    ));
                }
            };
            val = (val << 4) | digit;
        }
        self.pos += 4;
        Ok(val)
    }

    pub(super) fn decode_utf16_unit(&mut self, code: u16, esc_pos: usize) -> Result<char, JsonError> {
        if (0xD800..=0xDBFF).contains(&code) {
            // High surrogate: must be immediately followed by \uXXXX low surrogate.
            let pair_pos = self.pos;
            if self.bytes.get(self.pos..).and_then(|s| s.get(..2)) != Some(b"\\u") {
                return Err(JsonError::new(
                    JsonErrorKind::LoneSurrogate,
                    esc_pos,
                    format!("lone high surrogate \\u{code:04X}"),
                ));
            }
            self.pos += 2;
            let low = self.parse_hex4(pair_pos)?;
            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err(JsonError::new(
                    JsonErrorKind::LoneSurrogate,
                    esc_pos,
                    format!("high surrogate \\u{code:04X} not followed by low surrogate"),
                ));
            }
            let combined =
                0x10000 + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
            char::from_u32(combined).ok_or_else(|| {
                JsonError::new(
                    JsonErrorKind::LoneSurrogate,
                    esc_pos,
                    "invalid surrogate pair code point",
                )
            })
        } else if (0xDC00..=0xDFFF).contains(&code) {
            Err(JsonError::new(
                JsonErrorKind::LoneSurrogate,
                esc_pos,
                format!("lone low surrogate \\u{code:04X}"),
            ))
        } else {
            char::from_u32(u32::from(code)).ok_or_else(|| {
                JsonError::new(
                    JsonErrorKind::InvalidEscape,
                    esc_pos,
                    "invalid unicode scalar value",
                )
            })
        }
    }
}
