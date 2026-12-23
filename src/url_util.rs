//! URL parsing, normalization, domain handling, and omnibox resolution.
//!
//! Everything here is deliberately small and allocation-light: the omnibox
//! and the ad-blocker call these on every navigation, so they must never
//! panic on malformed input.

/// A parsed URL broken into the parts the browser actually needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
    pub query: Option<String>,
    pub fragment: Option<String>,
    pub raw: String,
}

impl ParsedUrl {
    pub fn is_http(&self) -> bool {
        self.scheme == "http" || self.scheme == "https"
    }

    pub fn is_internal(&self) -> bool {
        self.scheme == "katsu" || self.scheme == "about"
    }

    /// `scheme://host[:port]` without path/query/fragment.
    pub fn origin(&self) -> String {
        match self.port {
            Some(port) if is_default_port(&self.scheme, port) => {
                format!("{}://{}", self.scheme, self.host)
            }
            Some(port) => format!("{}://{}:{}", self.scheme, self.host, port),
            None => format!("{}://{}", self.scheme, self.host),
        }
    }
}

fn is_default_port(scheme: &str, port: u16) -> bool {
    (scheme == "http" && port == 80)
        || (scheme == "https" && port == 443)
        || (scheme == "ws" && port == 80)
        || (scheme == "wss" && port == 443)
}

fn is_valid_scheme(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Parse `scheme://host[:port][/path][?query][#fragment]`.
///
/// Non-hierarchical schemes (`about:blank`, `data:text/html,...`) parse
/// with an empty host. Anything without a valid scheme returns `None`.
pub fn parse(raw: &str) -> Option<ParsedUrl> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let colon = raw.find(':')?;
    let scheme = raw[..colon].to_ascii_lowercase();
    if !is_valid_scheme(&scheme) {
        return None;
    }
    let rest = &raw[colon + 1..];
    if !rest.starts_with("//") {
        return Some(ParsedUrl {
            scheme,
            host: String::new(),
            port: None,
            path: rest.to_string(),
            query: None,
            fragment: None,
            raw: raw.to_string(),
        });
    }
    let rest = &rest[2..];
    let mut authority_end = rest.len();
    for (i, c) in rest.char_indices() {
        if matches!(c, '/' | '?' | '#') {
            authority_end = i;
            break;
        }
    }
    let mut authority = &rest[..authority_end];
    let tail = &rest[authority_end..];
    // Strip any userinfo (`user:pass@host`).
    if let Some(at) = authority.rfind('@') {
        authority = &authority[at + 1..];
    }
    let (host, port) = if authority.starts_with('[') {
        // IPv6 literal: [::1]:8080
        match authority.find(']') {
            Some(end) => {
                let host = authority[..=end].to_ascii_lowercase();
                let after = &authority[end + 1..];
                let port = after.strip_prefix(':').and_then(|p| p.parse::<u16>().ok());
                (host, port)
            }
            None => return None,
        }
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => {
                (h.to_ascii_lowercase(), p.parse::<u16>().ok())
            }
            _ => (authority.to_ascii_lowercase(), None),
        }
    };
    if host.is_empty() {
        return None;
    }
    let (before_frag, fragment) = match tail.find('#') {
        Some(i) => (&tail[..i], Some(tail[i + 1..].to_string())),
        None => (tail, None),
    };
    let (path, query) = match before_frag.find('?') {
        Some(i) => (&before_frag[..i], Some(before_frag[i + 1..].to_string())),
        None => (before_frag, None),
    };
    Some(ParsedUrl {
        scheme,
        host,
        port,
        path: path.to_string(),
        query,
        fragment,
        raw: raw.to_string(),
    })
}

/// Lowercase host, strip a trailing dot and a leading `www.`.
pub fn normalize_host(host: &str) -> String {
    let mut host = host.trim_end_matches('.').to_ascii_lowercase();
    if let Some(stripped) = host.strip_prefix("www.") {
        host = stripped.to_string();
    }
    host
}

/// Domain used for blocking/privacy decisions: the full registrable host
/// without `www.`. (Parent-domain checks in the ad-blocker handle
/// subdomains.)
pub fn domain_of(url_or_host: &str) -> Option<String> {
    if let Some(parsed) = parse(url_or_host) {
        if !parsed.host.is_empty() {
            return Some(normalize_host(&parsed.host));
        }
    }
    // Bare host like `Example.COM`.
    if url_or_host.contains('.') && !url_or_host.contains('/') && !url_or_host.contains(' ') {
        return Some(normalize_host(url_or_host));
    }
    None
}

/// Registrable (base) domain: last two labels, or last three for known
/// second-level suffixes (`co.id`, `com.au`, ...). This is only an
/// approximation for first-/third-party detection, which is good enough
/// for a privacy heuristic and documented as such.
pub fn base_domain(host: &str) -> String {
    let host = normalize_host(host);
    let labels: Vec<&str> = host.split('.').filter(|l| !l.is_empty()).collect();
    if labels.len() <= 2 {
        return host;
    }
    const SECOND_LEVEL: &[&str] = &[
        "co.id", "or.id", "go.id", "ac.id", "sch.id", "net.id", "web.id", "biz.id", "org.id",
        "co.uk", "org.uk", "net.uk", "com.au", "net.au", "org.au", "co.jp", "com.br", "com.mx",
        "co.kr", "com.cn", "com.tr", "co.nz",
    ];
    let last_two = labels[labels.len() - 2..].join(".");
    if SECOND_LEVEL.contains(&last_two.as_str()) {
        labels[labels.len() - 3..].join(".")
    } else {
        last_two
    }
}

/// True when `request_url` comes from a different registrable domain than
/// `page_url` (the ad-blocker `$third-party` test).
pub fn is_third_party(page_url: &str, request_url: &str) -> bool {
    match (parse(page_url), parse(request_url)) {
        (Some(page), Some(req)) if !page.host.is_empty() && !req.host.is_empty() => {
            base_domain(&page.host) != base_domain(&req.host)
        }
        _ => false,
    }
}

/// Normalize a URL for storage: lowercase scheme/host, drop default ports,
/// and give HTTP(S) URLs a `/` path. Returns `None` for invalid input.
pub fn normalize(raw: &str) -> Option<String> {
    let parsed = parse(raw)?;
    if parsed.host.is_empty() {
        return Some(parsed.raw);
    }
    let mut out = parsed.origin();
    out.push_str(if parsed.path.is_empty() {
        "/"
    } else {
        &parsed.path
    });
    if let Some(query) = &parsed.query {
        out.push('?');
        out.push_str(query);
    }
    if let Some(fragment) = &parsed.fragment {
        out.push('#');
        out.push_str(fragment);
    }
    Some(out)
}

fn looks_like_domain(input: &str) -> bool {
    if input.contains(' ') || input.contains('/') && !input.contains('.') {
        return false;
    }
    let first = input.split(['/', '?', '#']).next().unwrap_or("");
    if first.contains('.') && !first.starts_with('.') && !first.ends_with('.') {
        let labels: Vec<&str> = first.split('.').collect();
        // Require a plausible TLD (>= 2 ASCII letters) or an IP address.
        if labels
            .iter()
            .all(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        {
            let last = labels.last().unwrap();
            return last.len() >= 2 && last.bytes().all(|b| b.is_ascii_alphabetic())
                || labels.len() == 4
                    && labels.iter().all(|l| l.bytes().all(|b| b.is_ascii_digit()));
        }
    }
    false
}

/// Heuristic used by the omnibox: is this typed text a URL or a search?
pub fn is_search_query(input: &str) -> bool {
    let input = input.trim();
    if input.is_empty() {
        return true;
    }
    if input.contains(char::is_whitespace) {
        return true;
    }
    if parse(input).is_some_and(|p| p.is_http() || p.is_internal()) {
        return false;
    }
    !looks_like_domain(input)
}

/// Resolve omnibox input to a final URL. Bare domains get `https://`.
pub fn resolve_input(input: &str, search_template: &str) -> String {
    let input = input.trim();
    if input.is_empty() {
        return String::new();
    }
    if parse(input).is_some_and(|p| p.is_http() || p.is_internal()) {
        return normalize(input).unwrap_or_else(|| input.to_string());
    }
    if looks_like_domain(input) {
        return format!("https://{input}");
    }
    search_template.replace("{query}", &percent_encode(input))
}

const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// Percent-encode everything outside the RFC 3986 unreserved set.
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => {
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0xF) as usize] as char);
            }
        }
    }
    out
}

/// Decode `%XX` sequences. Invalid sequences are kept literally.
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && (bytes[i + 1] as char).is_ascii_hexdigit()
            && (bytes[i + 2] as char).is_ascii_hexdigit()
        {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_url() {
        let p = parse("https://User@Example.COM:8443/a/b?x=1#top").unwrap();
        assert_eq!(p.scheme, "https");
        assert_eq!(p.host, "example.com");
        assert_eq!(p.port, Some(8443));
        assert_eq!(p.path, "/a/b");
        assert_eq!(p.query.as_deref(), Some("x=1"));
        assert_eq!(p.fragment.as_deref(), Some("top"));
    }

    #[test]
    fn rejects_scheme_less_input() {
        assert!(parse("example.com").is_none());
        assert!(parse("").is_none());
        assert!(parse("://bad").is_none());
    }

    #[test]
    fn normalize_drops_default_port_and_adds_slash() {
        assert_eq!(
            normalize("HTTP://Example.com:80").unwrap(),
            "http://example.com/"
        );
        assert_eq!(
            normalize("https://example.com:443/a").unwrap(),
            "https://example.com/a"
        );
        assert_eq!(
            normalize("https://example.com:8443").unwrap(),
            "https://example.com:8443/"
        );
    }

    #[test]
    fn base_domain_handles_second_level_suffixes() {
        assert_eq!(base_domain("www.example.co.id"), "example.co.id");
        assert_eq!(base_domain("ads.example.com"), "example.com");
        assert_eq!(base_domain("example.com"), "example.com");
    }

    #[test]
    fn third_party_detection() {
        assert!(is_third_party(
            "https://example.com/",
            "https://ads.other.net/banner.js"
        ));
        assert!(!is_third_party(
            "https://example.com/",
            "https://www.example.com/app.js"
        ));
        assert!(!is_third_party(
            "https://sub.example.co.id/",
            "https://example.co.id/x"
        ));
    }

    #[test]
    fn omnibox_resolution() {
        let tpl = "https://duckduckgo.com/?q={query}";
        assert_eq!(resolve_input("example.com", tpl), "https://example.com");
        assert_eq!(
            resolve_input("https://example.com/a", tpl),
            "https://example.com/a"
        );
        assert_eq!(
            resolve_input("halo dunia", tpl),
            "https://duckduckgo.com/?q=halo%20dunia"
        );
        assert!(is_search_query("halo dunia"));
        assert!(!is_search_query("https://example.com"));
        assert!(!is_search_query("example.co.id"));
    }

    #[test]
    fn percent_round_trip() {
        let encoded = percent_encode("a b&c=d?e%f");
        assert_eq!(encoded, "a%20b%26c%3Dd%3Fe%25f");
        assert_eq!(percent_decode(&encoded), "a b&c=d?e%f");
        assert_eq!(percent_decode("100% sure"), "100% sure");
    }
}
