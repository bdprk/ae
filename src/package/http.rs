use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// A response larger than this is rejected instead of buffered: a static
/// registry serves small indexes and package archives, and a runaway server
/// must not exhaust the build's memory.
const MAX_RESPONSE_BYTES: usize = 256 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

/// Fetches an `http://` URL with a minimal HTTP/1.1 GET. Only the standard
/// library is available in this workspace, so the transport supports exactly
/// what a static registry needs: status line, `Content-Length` or chunked
/// framing, and a `Connection: close` response read to EOF.
pub(super) fn get(url: &str) -> Result<Vec<u8>, String> {
    let target = Target::parse(url)?;
    let mut stream = connect(url, &target)?;
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: ae/{}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
        target.path,
        target.authority,
        env!("CARGO_PKG_VERSION"),
    );
    stream.write_all(request.as_bytes())
        .map_err(|error| format!("registry request to {url} failed: {error}"))?;
    stream.flush()
        .map_err(|error| format!("registry request to {url} failed: {error}"))?;

    let mut raw = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let read = stream.read(&mut buffer)
            .map_err(|error| format!("registry response from {url} failed: {error}"))?;
        if read == 0 {
            break;
        }
        if raw.len() + read > MAX_RESPONSE_BYTES {
            return Err(format!("registry response from {url} exceeds {MAX_RESPONSE_BYTES} bytes"));
        }
        raw.extend_from_slice(&buffer[..read]);
    }

    let (head, body) = split_head(&raw)
        .ok_or_else(|| format!("registry response from {url} has no complete HTTP header"))?;
    let mut lines = head_lines(head).into_iter();
    let status = lines.next()
        .ok_or_else(|| format!("registry response from {url} has no status line"))?;
    let status = std::str::from_utf8(status)
        .map_err(|_| format!("registry response from {url} has a non-UTF-8 status line"))?;
    let mut parts = status.split_whitespace();
    let _protocol = parts.next();
    let code = parts.next().and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| format!("registry response from {url} has a malformed status line '{status}'"))?;
    if code != 200 {
        let reason = parts.collect::<Vec<_>>().join(" ");
        let reason = if reason.is_empty() { String::new() } else { format!(" {reason}") };
        return Err(format!("registry request {url} returned HTTP {code}{reason}"));
    }

    let mut chunked = false;
    let mut content_length: Option<usize> = None;
    for line in lines {
        let line = std::str::from_utf8(line).map_err(|_| {
            format!("registry response from {url} has a non-UTF-8 header line")
        })?;
        let Some((name, value)) = line.split_once(':') else { continue };
        match name.trim().to_ascii_lowercase().as_str() {
            "transfer-encoding" => {
                if value.split(',').any(|token| token.trim().eq_ignore_ascii_case("chunked")) {
                    chunked = true;
                }
            }
            "content-length" => {
                let value = value.trim();
                let parsed = value.parse::<usize>().map_err(|_| {
                    format!("registry response from {url} has a malformed Content-Length '{value}'")
                })?;
                content_length = Some(parsed);
            }
            _ => {}
        }
    }

    if chunked {
        return decode_chunked(body, url);
    }
    match content_length {
        Some(length) if body.len() < length => Err(format!(
            "registry response from {url} is truncated: Content-Length {length}, received {} bytes",
            body.len()
        )),
        Some(length) => Ok(body[..length].to_vec()),
        None => Ok(body.to_vec()),
    }
}

struct Target {
    authority: String,
    host: String,
    port: u16,
    path: String,
}

impl Target {
    fn parse(url: &str) -> Result<Self, String> {
        let rest = match url.strip_prefix("http://") {
            Some(rest) => rest,
            None if url.starts_with("https://") => return Err(format!(
                "{url}: https is not supported by the built-in HTTP transport; use a plain http:// registry"
            )),
            None => return Err(format!("{url}: expected an http:// URL")),
        };
        let (authority, path) = match rest.find('/') {
            Some(at) => (&rest[..at], &rest[at..]),
            None => (rest, "/"),
        };
        if authority.is_empty() {
            return Err(format!("{url}: URL is missing a host"));
        }
        if authority.contains('@') {
            return Err(format!("{url}: userinfo is not supported in registry URLs"));
        }
        let (host, port) = split_authority(authority).map_err(|error| format!("{url}: {error}"))?;
        if path.contains(' ') {
            return Err(format!("{url}: URL path contains a space"));
        }
        Ok(Self {
            authority: authority.to_owned(),
            host,
            port,
            path: path.to_owned(),
        })
    }
}

fn split_authority(authority: &str) -> Result<(String, u16), String> {
    if let Some(inner) = authority.strip_prefix('[') {
        let (host, rest) = inner.split_once(']')
            .ok_or_else(|| "unterminated IPv6 host".to_owned())?;
        let port = match rest {
            "" => 80,
            rest => rest.strip_prefix(':')
                .ok_or_else(|| "expected ':port' after the IPv6 host".to_owned())?
                .parse::<u16>()
                .map_err(|_| "invalid port".to_owned())?,
        };
        return Ok((host.to_owned(), port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()) => {
            if host.is_empty() {
                return Err("URL is missing a host".to_owned());
            }
            Ok((host.to_owned(), port.parse().map_err(|_| "port is out of range".to_owned())?))
        }
        _ => Ok((authority.to_owned(), 80)),
    }
}

fn connect(url: &str, target: &Target) -> Result<TcpStream, String> {
    let addresses = (target.host.as_str(), target.port).to_socket_addrs()
        .map_err(|error| format!("registry request to {url} failed: cannot resolve {}: {error}", target.host))?;
    let mut last_error = None;
    for address in addresses {
        match TcpStream::connect_timeout(&address, TIMEOUT) {
            Ok(stream) => {
                stream.set_read_timeout(Some(TIMEOUT))
                    .map_err(|error| format!("registry request to {url} failed: {error}"))?;
                stream.set_write_timeout(Some(TIMEOUT))
                    .map_err(|error| format!("registry request to {url} failed: {error}"))?;
                return Ok(stream);
            }
            Err(error) => last_error = Some(error),
        }
    }
    Err(match last_error {
        Some(error) => format!("registry request to {url} failed: {error}"),
        None => format!("registry request to {url} failed: no address was resolved"),
    })
}

/// Splits the response at the first blank header line. The returned head
/// includes the status line and headers, excluding the terminating blank line.
fn split_head(raw: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut at = 0;
    while at < raw.len() {
        let end = raw[at..].iter().position(|byte| *byte == b'\n')? + at;
        let line_end = if end > at && raw[end - 1] == b'\r' { end - 1 } else { end };
        if line_end == at {
            return Some((&raw[..at], &raw[end + 1..]));
        }
        at = end + 1;
    }
    None
}

fn head_lines(head: &[u8]) -> Vec<&[u8]> {
    head.split(|byte| *byte == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .collect()
}

fn read_line(bytes: &[u8], at: usize) -> Option<(&[u8], usize)> {
    let end = bytes.get(at..)?.iter().position(|byte| *byte == b'\n')? + at;
    let line = if end > at && bytes[end - 1] == b'\r' { &bytes[at..end - 1] } else { &bytes[at..end] };
    Some((line, end + 1))
}

fn decode_chunked(body: &[u8], url: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        let (line, next) = read_line(body, at)
            .ok_or_else(|| format!("registry response from {url} has a truncated chunk header"))?;
        let size = line.split(|byte| *byte == b';').next().unwrap_or(&[]);
        let size = std::str::from_utf8(size)
            .map_err(|_| format!("registry response from {url} has a malformed chunk size"))?;
        let size = usize::from_str_radix(size.trim(), 16)
            .map_err(|_| format!("registry response from {url} has a malformed chunk size '{}'", size.trim()))?;
        at = next;
        if size == 0 {
            return Ok(out);
        }
        if size > MAX_RESPONSE_BYTES - out.len() {
            return Err(format!("registry response from {url} exceeds {MAX_RESPONSE_BYTES} bytes"));
        }
        if at + size > body.len() {
            return Err(format!("registry response from {url} is truncated inside a chunk"));
        }
        out.extend_from_slice(&body[at..at + size]);
        at += size;
        let (trailing, next) = read_line(body, at)
            .ok_or_else(|| format!("registry response from {url} is truncated after a chunk"))?;
        if !trailing.is_empty() {
            return Err(format!("registry response from {url} has a chunk not followed by CRLF"));
        }
        at = next;
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_chunked, head_lines, split_head, Target};

    #[test]
    fn chunked_bodies_are_decoded() {
        let body = b"3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
        assert_eq!(decode_chunked(body, "http://registry").unwrap(), b"abcde");
        assert!(decode_chunked(b"3\r\nabc", "http://registry").is_err());
    }

    #[test]
    fn responses_and_registry_urls_are_parsed() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc";
        let (head, body) = split_head(raw).unwrap();
        assert_eq!(body, b"abc");
        assert_eq!(head_lines(head).first().copied(), Some(&b"HTTP/1.1 200 OK"[..]));

        let target = Target::parse("http://127.0.0.1:8080/base").unwrap();
        assert_eq!(target.host, "127.0.0.1");
        assert_eq!(target.port, 8080);
        assert_eq!(target.path, "/base");
        assert!(Target::parse("https://registry.example").is_err());
    }
}