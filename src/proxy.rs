//! Filtering HTTP proxy — the most stable ad-block layer.
//!
//! The browser (or any client) points its proxy at `katsu proxy`:
//!
//! * Plain HTTP requests arrive in absolute form. The engine checks the
//!   target URL first; blocked targets get a `403` and the origin server
//!   is never contacted at all.
//! * HTTPS requests arrive as `CONNECT host:port`. The *domain* is checked
//!   before the TLS handshake starts, so blocked domains are refused
//!   without MITM certificate spoofing. Allowed connections become a raw
//!   byte tunnel — the proxy never sees inside the TLS stream.
//!
//! One request per connection (`Connection: close`) keeps the state
//! machine trivially correct; this is a filter, not a performance proxy.

use crate::adblock::{FilterEngine, ResourceType};
use crate::http_util::{self, RequestLine};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Default)]
pub struct ProxyStats {
    pub connections: u64,
    pub requests: u64,
    pub blocked: u64,
    pub allowed: u64,
    pub errors: u64,
}

#[derive(Debug, Clone)]
pub struct ProxyConfig {
    pub bind: SocketAddr,
    pub allow_localhost: bool,
    pub max_header_bytes: usize,
    pub max_body_bytes: usize,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        ProxyConfig {
            bind: "127.0.0.1:8080".parse().unwrap(),
            allow_localhost: true,
            max_header_bytes: 64 * 1024,
            max_body_bytes: 10 * 1024 * 1024,
        }
    }
}

pub struct FilteringProxy {
    config: ProxyConfig,
    engine: Arc<Mutex<FilterEngine>>,
    stats: Arc<Mutex<ProxyStats>>,
}

impl FilteringProxy {
    pub fn new(config: ProxyConfig, engine: FilterEngine) -> Self {
        FilteringProxy {
            config,
            engine: Arc::new(Mutex::new(engine)),
            stats: Arc::new(Mutex::new(ProxyStats::default())),
        }
    }

    pub fn stats(&self) -> ProxyStats {
        self.stats.lock().unwrap().clone()
    }

    fn bump(&self, f: impl FnOnce(&mut ProxyStats)) {
        if let Ok(mut stats) = self.stats.lock() {
            f(&mut stats);
        }
    }

    fn is_localhost(host: &str) -> bool {
        let host = host.trim_start_matches('[').trim_end_matches(']');
        host == "localhost" || host == "127.0.0.1" || host == "::1" || host.starts_with("127.")
    }

    fn blocked_by_engine(&self, url: &str, resource: ResourceType) -> bool {
        self.engine
            .lock()
            .map(|mut engine| engine.should_block(url, resource, None).blocked)
            .unwrap_or(false)
    }

    /// Serve forever (until the process is killed). Each connection runs
    /// on its own thread.
    pub fn run(self) -> std::io::Result<()> {
        let listener = TcpListener::bind(self.config.bind)?;
        let bound = listener.local_addr()?;
        eprintln!("Katsu filtering proxy listening on http://{bound}");
        eprintln!("Point your browser's HTTP proxy here to enable network-level ad-blocking.");
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    self.bump(|s| s.connections += 1);
                    let proxy = FilteringProxy {
                        config: self.config.clone(),
                        engine: Arc::clone(&self.engine),
                        stats: Arc::clone(&self.stats),
                    };
                    std::thread::spawn(move || {
                        if let Err(e) = proxy.handle_client(stream) {
                            eprintln!("katsu proxy: {e}");
                        }
                    });
                }
                Err(e) => {
                    eprintln!("katsu proxy accept error: {e}");
                }
            }
        }
        Ok(())
    }

    fn handle_client(self, mut stream: TcpStream) -> std::io::Result<()> {
        let mut reader = BufReader::new(match stream.try_clone() {
            Ok(clone) => clone,
            Err(e) => return Err(e),
        });
        let mut request_line = String::new();
        reader.read_line(&mut request_line)?;
        let request_line = request_line.trim();
        if request_line.is_empty() {
            return Ok(());
        }
        let line = match RequestLine::parse(request_line) {
            Some(line) => line,
            None => {
                return http_util::send_text_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    "Malformed request line",
                );
            }
        };
        let headers = http_util::read_headers(&mut reader, self.config.max_header_bytes)?;
        self.bump(|s| s.requests += 1);

        if line.method == "CONNECT" {
            return self.handle_connect(&mut stream, &line.target);
        }
        if !line.is_absolute_form() {
            return http_util::send_text_response(
                &mut stream,
                400,
                "Bad Request",
                "Proxy requires absolute-form request targets",
            );
        }
        let url = line.target.clone();
        let resource = ResourceType::MainFrame;
        if self.blocked_by_engine(&url, resource) {
            self.bump(|s| s.blocked += 1);
            return http_util::send_text_response(
                &mut stream,
                403,
                "Forbidden",
                "Blocked by Katsu ad-blocker",
            );
        }
        self.bump(|s| s.allowed += 1);
        self.forward_http(&mut stream, &mut reader, &line, &headers)
    }

    fn handle_connect(self, stream: &mut TcpStream, target: &str) -> std::io::Result<()> {
        let (host, port) = match target.rsplit_once(':') {
            Some((host, port)) => (
                host.to_string(),
                port.parse::<u16>().map_err(|_| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid CONNECT port")
                })?,
            ),
            None => {
                return http_util::send_text_response(
                    stream,
                    400,
                    "Bad Request",
                    "CONNECT needs host:port",
                )
            }
        };
        let allowed_local = self.config.allow_localhost && Self::is_localhost(&host);
        if !allowed_local
            && self.blocked_by_engine(&format!("https://{host}/"), ResourceType::MainFrame)
        {
            self.bump(|s| s.blocked += 1);
            return http_util::send_text_response(
                stream,
                403,
                "Forbidden",
                "Blocked by Katsu ad-blocker",
            );
        }
        self.bump(|s| s.allowed += 1);
        let mut origin = http_util::connect_to(&host, port)?;
        stream.write_all(
            b"HTTP/1.1 200 Connection Established\r\nProxy-Agent: KatsuBrowser\r\n\r\n",
        )?;
        relay_bidirectional(stream, &mut origin)
    }

    fn forward_http(
        self,
        client: &mut TcpStream,
        reader: &mut BufReader<TcpStream>,
        line: &RequestLine,
        headers: &[(String, String)],
    ) -> std::io::Result<()> {
        let parsed = match crate::url_util::parse(&line.target) {
            Some(p) if !p.host.is_empty() => p,
            _ => {
                return http_util::send_text_response(
                    client,
                    400,
                    "Bad Request",
                    "Invalid target URL",
                )
            }
        };
        // Read the request body (Content-Length only) before relaying.
        let body = match http_util::content_length(headers) {
            Some(len) => http_util::read_body(reader, len, self.config.max_body_bytes)?,
            None => Vec::new(),
        };
        let path = if parsed.path.is_empty() {
            "/".to_string()
        } else {
            match &parsed.query {
                Some(q) => format!("{}?{q}", parsed.path),
                None => parsed.path.clone(),
            }
        };
        let mut origin = http_util::connect_to(&parsed.host, parsed.port.unwrap_or(80))?;
        let mut request = format!("{} {path} {}\r\n", line.method, line.version);
        for (name, value) in headers {
            if name.eq_ignore_ascii_case("proxy-connection")
                || name.eq_ignore_ascii_case("connection")
            {
                continue;
            }
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str("Connection: close\r\n\r\n");
        origin.write_all(request.as_bytes())?;
        origin.write_all(&body)?;
        // Relay the raw response until the origin closes.
        let mut buffer = [0u8; 8192];
        loop {
            match origin.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => client.write_all(&buffer[..n])?,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

/// Copy bytes both ways between the client and the origin until both
/// directions end. Used for `CONNECT` tunnels.
fn relay_bidirectional(client: &mut TcpStream, origin: &mut TcpStream) -> std::io::Result<()> {
    let mut client_clone = client.try_clone()?;
    let mut origin_clone = origin.try_clone()?;
    let forward = std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            match origin_clone.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if client_clone.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = client_clone.shutdown(Shutdown::Write);
    });
    let mut buf = [0u8; 8192];
    loop {
        match client.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if origin.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
        }
    }
    let _ = origin.shutdown(Shutdown::Write);
    let _ = forward.join();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn_origin(body: &'static [u8]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
                stream.write_all(body).unwrap();
            }
        });
        port
    }

    fn start_proxy_with(engine: FilterEngine) -> (u16, FilteringProxy) {
        let config = ProxyConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            allow_localhost: true,
            ..ProxyConfig::default()
        };
        let proxy = FilteringProxy::new(config, engine);
        let listener = TcpListener::bind(proxy.config.bind).unwrap();
        let port = listener.local_addr().unwrap().port();
        // Accept loop mirroring `run()`, but detached so tests can drive it
        // and the process can exit.
        let engine_arc = Arc::clone(&proxy.engine);
        let stats_arc = Arc::clone(&proxy.stats);
        let config_clone = proxy.config.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if let Ok(stream) = stream {
                    let handler = FilteringProxy {
                        config: config_clone.clone(),
                        engine: Arc::clone(&engine_arc),
                        stats: Arc::clone(&stats_arc),
                    };
                    std::thread::spawn(move || {
                        let _ = handler.handle_client(stream);
                    });
                }
            }
        });
        (port, proxy)
    }

    fn raw_request(port: u16, request: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap_or(0);
        response
    }

    #[test]
    fn blocked_http_target_never_reaches_origin() {
        let mut engine = FilterEngine::new();
        engine.add_rule_line("0.0.0.0 ads.example.com");
        let (port, _proxy) = start_proxy_with(engine);
        let response = raw_request(
            port,
            "GET http://ads.example.com/banner.png HTTP/1.1\r\nHost: ads.example.com\r\nConnection: close\r\n\r\n",
        );
        assert!(response.starts_with("HTTP/1.1 403"), "got: {response}");
    }

    #[test]
    fn blocked_connect_refused_before_tunnel() {
        let mut engine = FilterEngine::new();
        engine.add_rule_line("0.0.0.0 tracker.example.com");
        let (port, _proxy) = start_proxy_with(engine);
        let response = raw_request(
            port,
            "CONNECT tracker.example.com:443 HTTP/1.1\r\nHost: tracker.example.com:443\r\n\r\n",
        );
        assert!(response.starts_with("HTTP/1.1 403"), "got: {response}");
    }

    #[test]
    fn allowed_http_request_forwarded() {
        let origin_port = spawn_origin(b"katsu-ok");
        let (port, _proxy) = start_proxy_with(FilterEngine::new());
        let response = raw_request(
            port,
            &format!("GET http://127.0.0.1:{origin_port}/ HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"),
        );
        assert!(response.starts_with("HTTP/1.1 200"), "got: {response}");
        assert!(response.contains("katsu-ok"));
    }

    #[test]
    fn allowed_connect_tunnels_bytes() {
        let origin_port = spawn_origin(b"tunneled");
        let (port, _proxy) = start_proxy_with(FilterEngine::new());
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .write_all(
                format!("CONNECT 127.0.0.1:{origin_port} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                    .as_bytes(),
            )
            .unwrap();
        let mut buf = [0u8; 512];
        let n = stream.read(&mut buf).unwrap();
        let head = String::from_utf8_lossy(&buf[..n]);
        assert!(head.contains("200 Connection Established"), "got: {head}");
        // Inside the tunnel, speak plain HTTP to the origin.
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut rest = String::new();
        stream.read_to_string(&mut rest).unwrap_or(0);
        assert!(rest.contains("tunneled"), "got: {rest}");
    }
}
