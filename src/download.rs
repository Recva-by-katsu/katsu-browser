//! Download manager state machine + a plain-HTTP downloader.
//!
//! HTTPS downloads go through the WebView's download handler in the GUI
//! (the standard library has no TLS stack); this module handles the
//! bookkeeping every frontend needs — progress, speed, pause/resume — and
//! can fetch `http://` URLs directly so the proxy and CLI can test it.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadState {
    Queued,
    Downloading,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct DownloadItem {
    pub id: u64,
    pub url: String,
    pub filename: String,
    pub received: u64,
    pub total: Option<u64>,
    pub state: DownloadState,
    pub error: Option<String>,
    started_at: Instant,
    last_tick_received: u64,
    last_tick_at: Instant,
    /// Bytes per second measured over the last tick interval.
    pub speed_bps: f64,
}

impl DownloadItem {
    pub fn new(id: u64, url: impl Into<String>, filename: impl Into<String>) -> DownloadItem {
        let now = Instant::now();
        DownloadItem {
            id,
            url: url.into(),
            filename: filename.into(),
            received: 0,
            total: None,
            state: DownloadState::Queued,
            error: None,
            started_at: now,
            last_tick_received: 0,
            last_tick_at: now,
            speed_bps: 0.0,
        }
    }

    pub fn start(&mut self) {
        if self.state == DownloadState::Queued || self.state == DownloadState::Paused {
            self.state = DownloadState::Downloading;
            self.last_tick_at = Instant::now();
        }
    }

    pub fn pause(&mut self) {
        if self.state == DownloadState::Downloading {
            self.state = DownloadState::Paused;
        }
    }

    pub fn resume(&mut self) {
        self.start();
    }

    pub fn cancel(&mut self) {
        self.state = DownloadState::Cancelled;
    }

    pub fn fail(&mut self, message: impl Into<String>) {
        self.state = DownloadState::Failed;
        self.error = Some(message.into());
    }

    pub fn complete(&mut self) {
        self.state = DownloadState::Completed;
        self.speed_bps = 0.0;
    }

    /// Record newly received bytes and recompute the rolling speed.
    pub fn tick(&mut self, received: u64) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_tick_at).as_secs_f64();
        if elapsed > 0.0 {
            self.speed_bps = (received.saturating_sub(self.last_tick_received) as f64) / elapsed;
        }
        self.last_tick_received = received;
        self.last_tick_at = now;
        self.received = received;
    }

    pub fn progress(&self) -> Option<f64> {
        self.total.map(|total| {
            if total == 0 {
                1.0
            } else {
                (self.received as f64 / total as f64).clamp(0.0, 1.0)
            }
        })
    }

    pub fn elapsed(&self) -> std::time::Duration {
        self.started_at.elapsed()
    }
}

#[derive(Debug, Default)]
pub struct DownloadManager {
    items: Vec<DownloadItem>,
    next_id: u64,
}

impl DownloadManager {
    pub fn new() -> Self {
        DownloadManager {
            items: Vec::new(),
            next_id: 1,
        }
    }

    pub fn add(&mut self, url: impl Into<String>, filename: impl Into<String>) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.items.push(DownloadItem::new(id, url, filename));
        id
    }

    pub fn get(&self, id: u64) -> Option<&DownloadItem> {
        self.items.iter().find(|d| d.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut DownloadItem> {
        self.items.iter_mut().find(|d| d.id == id)
    }

    pub fn active_count(&self) -> usize {
        self.items
            .iter()
            .filter(|d| d.state == DownloadState::Downloading)
            .count()
    }

    pub fn clear_finished(&mut self) {
        self.items.retain(|d| {
            !matches!(
                d.state,
                DownloadState::Completed | DownloadState::Failed | DownloadState::Cancelled
            )
        });
    }
}

/// Derive a safe local filename from a URL (last path segment, or
/// `download` when there is none).
pub fn filename_from_url(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').next().unwrap_or("").trim();
    if name.is_empty() {
        "download".to_string()
    } else {
        name.chars()
            .map(|c| {
                if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                    '_'
                } else {
                    c
                }
            })
            .collect()
    }
}

/// Download an `http://` URL to `destination`, reporting progress through
/// `on_progress(received, total)`. HTTPS returns an error explaining that
/// the WebView download handler owns TLS downloads.
pub fn download_http<F>(url: &str, destination: &Path, mut on_progress: F) -> std::io::Result<u64>
where
    F: FnMut(u64, Option<u64>),
{
    let parsed = crate::url_util::parse(url).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid URL: {url}"),
        )
    })?;
    if parsed.scheme != "http" {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "HTTPS downloads are handled by the WebView download handler; \
             download_http only fetches plain http:// URLs",
        ));
    }
    let port = parsed.port.unwrap_or(80);
    let mut stream = TcpStream::connect((parsed.host.as_str(), port))?;
    stream.set_nodelay(true).ok();
    let path = if parsed.path.is_empty() {
        "/".to_string()
    } else {
        match &parsed.query {
            Some(q) => format!("{}?{q}", parsed.path),
            None => parsed.path.clone(),
        }
    };
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {}\r\nUser-Agent: KatsuBrowser/0.1\r\nConnection: close\r\n\r\n",
        parsed.host
    );
    stream.write_all(request.as_bytes())?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response)?;
    let header_end = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "malformed HTTP response")
        })?;
    let header_text = String::from_utf8_lossy(&response[..header_end]);
    let status_line = header_text.lines().next().unwrap_or("");
    if !status_line.contains(" 200") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("unexpected HTTP status: {status_line}"),
        ));
    }
    let total = header_text.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("content-length") {
            value.trim().parse::<u64>().ok()
        } else {
            None
        }
    });
    let body = &response[header_end + 4..];
    if let Some(parent) = destination.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut file = std::fs::File::create(destination)?;
    let mut written = 0u64;
    for chunk in body.chunks(16 * 1024) {
        file.write_all(chunk)?;
        written += chunk.len() as u64;
        on_progress(written, total);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn spawn_origin(body: &'static [u8]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(1) {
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

    #[test]
    fn state_machine_and_progress() {
        let mut manager = DownloadManager::new();
        let id = manager.add("https://example.com/file.zip", "file.zip");
        let item = manager.get_mut(id).unwrap();
        item.total = Some(100);
        item.start();
        item.tick(40);
        assert_eq!(item.progress(), Some(0.4));
        item.pause();
        assert_eq!(item.state, DownloadState::Paused);
        item.resume();
        assert_eq!(item.state, DownloadState::Downloading);
        item.complete();
        assert_eq!(item.state, DownloadState::Completed);
    }

    #[test]
    fn filename_sanitization() {
        assert_eq!(
            filename_from_url("https://example.com/a/b.zip?x=1"),
            "b.zip"
        );
        assert_eq!(filename_from_url("https://example.com/"), "download");
        assert_eq!(
            filename_from_url("https://example.com/bad:name"),
            "bad_name"
        );
    }

    #[test]
    fn download_http_fetches_from_local_server() {
        let port = spawn_origin(b"hello katsu");
        let dir = std::env::temp_dir().join(format!("katsu-download-{}", std::process::id()));
        let dest = dir.join("out.txt");
        let mut seen = Vec::new();
        let bytes = download_http(
            &format!("http://127.0.0.1:{port}/file.txt"),
            &dest,
            |received, total| seen.push((received, total)),
        )
        .unwrap();
        assert_eq!(bytes, 11);
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "hello katsu");
        assert!(!seen.is_empty());
        assert_eq!(seen.last().unwrap().1, Some(11));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_http_rejects_https() {
        let dest = std::env::temp_dir().join("katsu-nope.bin");
        assert!(download_http("https://example.com/x", &dest, |_, _| {}).is_err());
    }
}
