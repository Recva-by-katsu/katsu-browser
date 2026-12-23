//! Minimal HTTP/1.1 plumbing for the filtering proxy and downloader.
//! No crates: request-line parsing, header reading with a size cap, and
//! small response builders.

use std::io::{BufRead, BufReader, Read};
use std::net::{TcpStream, ToSocketAddrs};

/// A parsed request line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestLine {
    pub method: String,
    pub target: String,
    pub version: String,
}

impl RequestLine {
    pub fn parse(line: &str) -> Option<RequestLine> {
        let mut parts = line.split_whitespace();
        Some(RequestLine {
            method: parts.next()?.to_uppercase(),
            target: parts.next()?.to_string(),
            version: parts.next()?.to_string(),
        })
    }

    /// Origin-form target (`/path?query`) or `None` for absolute-form.
    pub fn is_origin_form(&self) -> bool {
        self.target.starts_with('/')
    }

    /// Absolute-form target (`http://host/path`), as sent to a proxy.
    pub fn is_absolute_form(&self) -> bool {
        self.target.starts_with("http://") || self.target.starts_with("https://")
    }
}

/// Read a header block (up to and including the blank line) into
/// `(name, value)` pairs, capped at `max_bytes` so a hostile client cannot
/// exhaust memory. Returns the number of bytes consumed.
pub fn read_headers(
    stream: &mut BufReader<TcpStream>,
    max_bytes: usize,
) -> std::io::Result<Vec<(String, String)>> {
    let mut headers = Vec::new();
    let mut consumed = 0usize;
    loop {
        let mut line = String::new();
        let read = stream.read_line(&mut line)?;
        if read == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "connection closed in headers",
            ));
        }
        consumed += read;
        if consumed > max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "header block too large",
            ));
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            return Ok(headers);
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
}

pub fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

pub fn content_length(headers: &[(String, String)]) -> Option<usize> {
    header_value(headers, "content-length")?.parse().ok()
}

/// Read exactly `len` body bytes (capped by `max_bytes`).
pub fn read_body(
    stream: &mut BufReader<TcpStream>,
    len: usize,
    max_bytes: usize,
) -> std::io::Result<Vec<u8>> {
    if len > max_bytes {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "body too large",
        ));
    }
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body)?;
    Ok(body)
}

/// Send a minimal plain-text response and close the connection.
pub fn send_text_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    body: &str,
) -> std::io::Result<()> {
    use std::io::Write;
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes())
}

/// Resolve and connect to `host:port`, trying each address.
pub fn connect_to(host: &str, port: u16) -> std::io::Result<TcpStream> {
    let mut last_error = None;
    for addr in (host, port).to_socket_addrs()? {
        match TcpStream::connect(addr) {
            Ok(stream) => return Ok(stream),
            Err(e) => last_error = Some(e),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "no address resolved")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_request_lines() {
        let line = RequestLine::parse("GET http://example.com/a?b=1 HTTP/1.1").unwrap();
        assert!(line.is_absolute_form());
        assert!(!line.is_origin_form());
        let origin = RequestLine::parse("POST /submit HTTP/1.0").unwrap();
        assert!(origin.is_origin_form());
        assert_eq!(origin.version, "HTTP/1.0");
        assert!(RequestLine::parse("GARBAGE").is_none());
    }
}
