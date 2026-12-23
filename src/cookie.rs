//! Cookie jar: parse `Set-Cookie`, match cookies to requests, and enforce
//! first-/third-party policy.
//!
//! The jar is deliberately in-memory with JSON persistence hooks — the GUI
//! can later sync it with the WebView's own cookie store, but the policy
//! decision ("may this third-party site set a cookie on this page?") lives
//! here so it is testable and identical across frontends.

use crate::json::Value;
use crate::url_util;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// Domain the cookie belongs to (leading dot stripped, lowercased).
    pub domain: String,
    pub path: String,
    /// Unix-seconds expiry; `None` = session cookie.
    pub expires: Option<u64>,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: Option<String>,
}

impl Cookie {
    /// True when this cookie may be sent with a request to `url`.
    pub fn matches_url(&self, url: &str, now: u64) -> bool {
        if let Some(expires) = self.expires {
            if expires <= now {
                return false;
            }
        }
        let parsed = match url_util::parse(url) {
            Some(p) if !p.host.is_empty() => p,
            _ => return false,
        };
        if self.secure && parsed.scheme != "https" {
            return false;
        }
        let host = parsed.host.to_ascii_lowercase();
        if host != self.domain && !host.ends_with(&format!(".{}", self.domain)) {
            return false;
        }
        parsed.path.starts_with(&self.path) || self.path.is_empty()
    }

    fn to_value(&self) -> Value {
        Value::object(vec![
            ("name".into(), Value::string(&self.name)),
            ("value".into(), Value::string(&self.value)),
            ("domain".into(), Value::string(&self.domain)),
            ("path".into(), Value::string(&self.path)),
            (
                "expires".into(),
                match self.expires {
                    Some(e) => Value::int(e as i64),
                    None => Value::null(),
                },
            ),
            ("secure".into(), Value::bool_value(self.secure)),
            ("http_only".into(), Value::bool_value(self.http_only)),
            (
                "same_site".into(),
                match &self.same_site {
                    Some(s) => Value::string(s),
                    None => Value::null(),
                },
            ),
        ])
    }

    fn from_value(value: &Value) -> Option<Cookie> {
        Some(Cookie {
            name: value.get("name")?.as_str()?.to_string(),
            value: value
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            domain: value.get("domain")?.as_str()?.to_string(),
            path: value
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("/")
                .to_string(),
            expires: value
                .get("expires")
                .and_then(Value::as_int)
                .map(|n| n.max(0) as u64),
            secure: value
                .get("secure")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            http_only: value
                .get("http_only")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            same_site: value
                .get("same_site")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct CookieJar {
    cookies: Vec<Cookie>,
    /// When true, cookies set by third parties are rejected (the Katsu
    /// default, mirroring modern browsers).
    pub block_third_party: bool,
}

impl CookieJar {
    pub fn new() -> Self {
        CookieJar {
            cookies: Vec::new(),
            block_third_party: true,
        }
    }

    pub fn len(&self) -> usize {
        self.cookies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }

    /// Parse one `Set-Cookie` header value seen on `response_url` loaded
    /// into `page_url`. Returns `true` when the cookie was stored.
    pub fn set_from_header(
        &mut self,
        header: &str,
        response_url: &str,
        page_url: Option<&str>,
        now: u64,
    ) -> bool {
        if self.block_third_party {
            if let Some(page) = page_url {
                if url_util::is_third_party(page, response_url) {
                    return false;
                }
            }
        }
        let mut parts = header.split(';');
        let first = match parts.next() {
            Some(p) => p.trim(),
            None => return false,
        };
        let (name, value) = match first.split_once('=') {
            Some((n, v)) => (n.trim().to_string(), v.trim().to_string()),
            None => return false,
        };
        if name.is_empty() {
            return false;
        }
        let mut cookie = Cookie {
            name,
            value,
            domain: url_util::parse(response_url)
                .map(|p| p.host.to_ascii_lowercase())
                .unwrap_or_default(),
            path: "/".to_string(),
            expires: None,
            secure: false,
            http_only: false,
            same_site: None,
        };
        for attribute in parts {
            let attribute = attribute.trim();
            let (key, val) = match attribute.split_once('=') {
                Some((k, v)) => (k.trim().to_ascii_lowercase(), Some(v.trim())),
                None => (attribute.to_ascii_lowercase(), None),
            };
            match (key.as_str(), val) {
                ("domain", Some(d)) => {
                    cookie.domain = d.trim_start_matches('.').to_ascii_lowercase();
                }
                ("path", Some(p)) if p.starts_with('/') => cookie.path = p.to_string(),
                ("expires", Some(exp)) => cookie.expires = parse_http_date(exp),
                ("max-age", Some(secure)) => {
                    if let Ok(seconds) = secure.parse::<i64>() {
                        if seconds <= 0 {
                            cookie.expires = Some(now);
                        } else {
                            cookie.expires = Some(now.saturating_add(seconds as u64));
                        }
                    }
                }
                ("secure", None) => cookie.secure = true,
                ("httponly", None) => cookie.http_only = true,
                ("samesite", Some(s)) => cookie.same_site = Some(s.to_string()),
                _ => {}
            }
        }
        if cookie.expires.is_some_and(|e| e <= now) {
            // Expired immediately: delete any existing cookie with this key.
            self.cookies.retain(|c| {
                !(c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path)
            });
            return false;
        }
        self.cookies.retain(|c| {
            !(c.name == cookie.name && c.domain == cookie.domain && c.path == cookie.path)
        });
        self.cookies.push(cookie);
        true
    }

    /// Cookies to send with a request to `url` (expired ones are pruned).
    pub fn cookies_for(&mut self, url: &str, now: u64) -> Vec<Cookie> {
        self.cookies.retain(|c| c.expires.is_none_or(|e| e > now));
        self.cookies
            .iter()
            .filter(|c| c.matches_url(url, now))
            .cloned()
            .collect()
    }

    /// Build a `Cookie:` header value for `url`.
    pub fn header_for(&mut self, url: &str, now: u64) -> String {
        self.cookies_for(url, now)
            .iter()
            .map(|c| format!("{}={}", c.name, c.value))
            .collect::<Vec<_>>()
            .join("; ")
    }

    pub fn clear(&mut self) {
        self.cookies.clear();
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::json::save_file(
            path,
            &Value::array(self.cookies.iter().map(|c| c.to_value()).collect()),
        )
    }

    pub fn load(path: &Path) -> CookieJar {
        match crate::json::load_file(path) {
            Ok(Some(Value::Array(items))) => CookieJar {
                cookies: items.iter().filter_map(Cookie::from_value).collect(),
                block_third_party: true,
            },
            _ => CookieJar::new(),
        }
    }
}

/// Parse an HTTP-date (`Wed, 21 Oct 2015 07:28:00 GMT`) into Unix seconds.
/// Only the standard IMF-fixdate format is accepted; anything else yields
/// `None` and the cookie is treated as a session cookie.
fn parse_http_date(value: &str) -> Option<u64> {
    let value = value.trim();
    let comma = value.find(',')?;
    let date_part = value[comma + 1..].trim();
    let mut fields = date_part.split_whitespace();
    let day: u32 = fields.next()?.parse().ok()?;
    let month = match fields.next()? {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year: u32 = fields.next()?.parse().ok()?;
    let time = fields.next()?;
    let mut time_parts = time.split(':');
    let hour: u32 = time_parts.next()?.parse().ok()?;
    let minute: u32 = time_parts.next()?.parse().ok()?;
    let second: u32 = time_parts.next()?.parse().ok()?;
    // Days before the given date, proleptic Gregorian calendar.
    let mut days: u64 = 0;
    for y in 1970..year {
        days += if is_leap(y) { 366 } else { 365 };
    }
    let month_days = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    for m in 1..month {
        days += month_days[(m - 1) as usize] as u64;
        if m == 2 && is_leap(year) {
            days += 1;
        }
    }
    Some(
        days * 86400
            + (day as u64 - 1) * 86400
            + hour as u64 * 3600
            + minute as u64 * 60
            + second as u64,
    )
}

fn is_leap(year: u32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_700_000_000;

    #[test]
    fn sets_and_matches_first_party_cookie() {
        let mut jar = CookieJar::new();
        let stored = jar.set_from_header(
            "session=abc; Path=/; HttpOnly",
            "https://example.com/login",
            Some("https://example.com/"),
            NOW,
        );
        assert!(stored);
        let header = jar.header_for("https://example.com/home", NOW);
        assert_eq!(header, "session=abc");
    }

    #[test]
    fn third_party_cookie_rejected_by_default() {
        let mut jar = CookieJar::new();
        let stored = jar.set_from_header(
            "tracker=1; Domain=.ads.other.net",
            "https://ads.other.net/beacon",
            Some("https://example.com/"),
            NOW,
        );
        assert!(!stored);
        assert!(jar.is_empty());
    }

    #[test]
    fn secure_cookie_only_over_https() {
        let mut jar = CookieJar::new();
        jar.set_from_header(
            "s=1; Secure",
            "https://example.com/",
            Some("https://example.com/"),
            NOW,
        );
        assert_eq!(jar.header_for("http://example.com/", NOW), "");
        assert_eq!(jar.header_for("https://example.com/", NOW), "s=1");
    }

    #[test]
    fn max_age_expiry_deletes_cookie() {
        let mut jar = CookieJar::new();
        jar.set_from_header(
            "temp=1; Max-Age=3600",
            "https://example.com/",
            Some("https://example.com/"),
            NOW,
        );
        assert_eq!(jar.header_for("https://example.com/", NOW + 100), "temp=1");
        assert_eq!(jar.header_for("https://example.com/", NOW + 7200), "");
        jar.set_from_header(
            "temp=1; Max-Age=0",
            "https://example.com/",
            Some("https://example.com/"),
            NOW,
        );
        assert!(jar.is_empty());
    }

    #[test]
    fn http_date_parsing() {
        // 21 Oct 2015 07:28:00 GMT == 1445412480
        assert_eq!(
            parse_http_date("Wed, 21 Oct 2015 07:28:00 GMT"),
            Some(1_445_412_480)
        );
        assert_eq!(parse_http_date("not a date"), None);
    }

    #[test]
    fn json_round_trip() {
        let dir = std::env::temp_dir().join(format!("katsu-cookies-{}", std::process::id()));
        let path = dir.join("cookies.json");
        let mut jar = CookieJar::new();
        jar.set_from_header(
            "a=b; Path=/",
            "https://example.com/",
            Some("https://example.com/"),
            NOW,
        );
        jar.save(&path).unwrap();
        let loaded = CookieJar::load(&path);
        assert_eq!(loaded.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
