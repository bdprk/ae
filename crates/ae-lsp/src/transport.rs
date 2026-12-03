//! LSP Base Protocol (`Content-Length` stdio JSON-RPC) framing.

use std::fmt;
use std::io::{BufRead, Read, Write};

const MAX_HEADER_LINE_BYTES: usize = 8192;

/// Errors produced while reading an LSP framed message from a byte stream.
#[derive(Debug)]
pub enum TransportError {
    /// Underlying I/O error.
    Io(std::io::Error),
    /// Stream ended in the middle of headers or message body.
    UnexpectedEof,
    /// A header line was malformed (missing `\r\n`, missing `:`, or duplicate `Content-Length`).
    InvalidHeader(String),
    /// Header block terminated without a `Content-Length` header.
    MissingContentLength,
    /// `Content-Length` value could not be parsed as a non-negative integer.
    InvalidContentLength(String),
    /// Message body was not valid UTF-8.
    InvalidUtf8(std::string::FromUtf8Error),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "transport I/O error: {err}"),
            Self::UnexpectedEof => f.write_str("unexpected EOF in LSP message"),
            Self::InvalidHeader(line) => write!(f, "invalid LSP header: {line:?}"),
            Self::MissingContentLength => f.write_str("missing Content-Length header"),
            Self::InvalidContentLength(val) => {
                write!(f, "invalid Content-Length value: {val:?}")
            }
            Self::InvalidUtf8(err) => write!(f, "LSP message body is not valid UTF-8: {err}"),
        }
    }
}

impl std::error::Error for TransportError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::InvalidUtf8(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for TransportError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

/// Read a single `Content-Length`-framed LSP message from `reader`.
///
/// Returns `Ok(None)` on a clean EOF before any header bytes are read.
///
/// # Errors
///
/// Returns [`TransportError`] on I/O failures, truncated frames, missing or
/// invalid `Content-Length`, malformed headers, or non-UTF-8 payloads.
pub fn read_lsp_message<R: BufRead>(reader: &mut R) -> Result<Option<String>, TransportError> {
    let mut content_length: Option<usize> = None;
    let mut saw_header = false;

    loop {
        let mut line = String::new();
        let bytes_read = reader
            .by_ref()
            .take(MAX_HEADER_LINE_BYTES as u64)
            .read_line(&mut line)?;

        if bytes_read == 0 {
            return if saw_header {
                Err(TransportError::UnexpectedEof)
            } else {
                Ok(None)
            };
        }
        saw_header = true;

        let Some(header) = line.strip_suffix("\r\n") else {
            return Err(TransportError::InvalidHeader(line));
        };
        if header.is_empty() {
            break;
        }

        let Some((raw_name, raw_value)) = header.split_once(':') else {
            return Err(TransportError::InvalidHeader(header.to_owned()));
        };
        let name = raw_name.trim();
        let value = raw_value.trim();
        if name.is_empty() {
            return Err(TransportError::InvalidHeader(header.to_owned()));
        }

        if name.eq_ignore_ascii_case("Content-Length") {
            if content_length.is_some() {
                return Err(TransportError::InvalidHeader(
                    "duplicate Content-Length header".to_owned(),
                ));
            }
            let len = value
                .parse::<usize>()
                .map_err(|_| TransportError::InvalidContentLength(value.to_owned()))?;
            content_length = Some(len);
        }
    }

    let Some(len) = content_length else {
        return Err(TransportError::MissingContentLength);
    };

    let mut body = Vec::new();
    let read = reader.by_ref().take(len as u64).read_to_end(&mut body)?;
    if read < len {
        return Err(TransportError::UnexpectedEof);
    }

    String::from_utf8(body)
        .map(Some)
        .map_err(TransportError::InvalidUtf8)
}

/// Write a single `Content-Length`-framed LSP message to `writer` and flush it.
///
/// # Errors
///
/// Propagates any [`std::io::Error`] from writing or flushing `writer`.
pub fn write_lsp_message<W: Write>(writer: &mut W, body: &str) -> std::io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    writer.flush()
}
