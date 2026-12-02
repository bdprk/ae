use std::io::{self, BufRead, Write};

use super::LspServer;

const MAX_LSP_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

pub fn read_lsp_message(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut size: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let bytes_read = reader.read_line(&mut line)?;
        if bytes_read == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            size = rest.trim().parse::<usize>().ok();
        }
    }

    let Some(content_length) = size else {
        return Ok(None);
    };
    if content_length > MAX_LSP_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Content-Length exceeds maximum message size",
        ));
    }

    let mut buf = vec![0u8; content_length];
    reader.read_exact(&mut buf)?;
    String::from_utf8(buf)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn write_lsp_message(writer: &mut impl Write, payload: &str) -> io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n{}", payload.len(), payload)?;
    writer.flush()
}

pub fn run_lsp_loop(mut reader: impl BufRead, mut writer: impl Write) -> io::Result<()> {
    let mut server = LspServer::new();
    while let Some(msg) = read_lsp_message(&mut reader)? {
        let responses = server.handle_message(&msg);
        for resp in responses {
            write_lsp_message(&mut writer, &resp)?;
        }
    }
    Ok(())
}
