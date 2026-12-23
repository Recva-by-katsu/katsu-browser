//! Ad-blocker engine — the heart of Katsu.
//!
//! Three cooperating layers, evaluated in a fixed order (exceptions first,
//! so a whitelist always wins):
//!
//! 1. **Host rules** (`0.0.0.0 domain`, bare domains) — matched against the
//!    request host and every parent domain, so blocking `doubleclick.net`
//!    also blocks `ads.doubleclick.net`. This is the stable layer: it never
//!    depends on page markup or timing.
//! 2. **Network rules** (EasyList subset: `||domain^`, `||domain/path`,
//!    `|anchored`, `$script`, `$image`, `$third-party`, `@@` exceptions) —
//!    matched against the full URL, resource type, and first-/third-party
//!    status.
//! 3. **Cosmetic rules** (`##selector`, `domain##selector`) — CSS injected
//!    into the page so ad containers disappear even when the request slips
//!    through.
//!
//! The engine is pure decision logic: it never touches the network or the
//! DOM itself. The WebView navigation handler and the filtering proxy both
//! consult the same `check()` / `should_block()`, so blocking behavior is
//! identical in every surface.

use crate::url_util;
use std::collections::HashSet;
use std::path::Path;

/// Kind of resource being requested. Drives `$type` rule filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceType {
    MainFrame,
    SubFrame,
    Script,
    Image,
    Stylesheet,
    Font,
    Xhr,
    Media,
    Other,
}

impl ResourceType {
    /// Map an EasyList `$type` token to a resource type.
    pub fn from_token(token: &str) -> Option<ResourceType> {
        Some(match token {
            "document" => ResourceType::MainFrame,
            "subdocument" => ResourceType::SubFrame,
            "script" => ResourceType::Script,
            "image" => ResourceType::Image,
            "stylesheet" => ResourceType::Stylesheet,
            "font" => ResourceType::Font,
            "xmlhttprequest" | "xhr" => ResourceType::Xhr,
            "media" => ResourceType::Media,
            "object" | "ping" | "websocket" | "other" => ResourceType::Other,
            _ => return None,
        })
    }
}

/// Why a request was blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockReason {
    /// Matched a host (hosts-file style) rule.
    DomainBlock,
    /// Matched a `||...` / `|...` network rule.
    NetworkRule,
}

/// Result of a blocking decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub blocked: bool,
    pub reason: Option<BlockReason>,
    /// The rule text that decided the outcome (for diagnostics / UI).
    pub matched_rule: Option<String>,
}

impl Decision {
    fn allow() -> Self {
        Decision {
            blocked: false,
            reason: None,
            matched_rule: None,
        }
    }

    fn block(reason: BlockReason, rule: String) -> Self {
        Decision {
            blocked: true,
            reason: Some(reason),
            matched_rule: Some(rule),
        }
    }
}

/// A parsed `||domain^`-style network rule.
#[derive(Debug, Clone, PartialEq)]
pub struct NetworkRule {
    pub exception: bool,
    /// Original pattern part (before the `$` options).
    pub pattern: String,
    /// Host pattern for `||domain^` rules; `None` for `|...` and generic
    /// wildcard patterns.
    pub host_pattern: Option<String>,
    /// Path portion of a `||domain/path` rule, if any.
    pub path_pattern: Option<String>,
    pub types: Vec<ResourceType>,
    pub negated_types: Vec<ResourceType>,
    /// `Some(true)` = `$third-party`, `Some(false)` = `$~third-party`.
    pub third_party: Option<bool>,
    pub raw: String,
}

impl NetworkRule {
    fn parse(line: &str) -> Option<NetworkRule> {
        let raw = line.trim().to_string();
        if raw.is_empty() {
            return None;
        }
        let mut body = raw.as_str();
        let mut exception = false;
        if let Some(rest) = body.strip_prefix("@@") {
            exception = true;
            body = rest;
        }
        if !body.starts_with("||") && !body.starts_with('|') && !body.contains('*') {
            return None;
        }
        let (pattern_part, options_part) = match body.find('$') {
            Some(i) => (&body[..i], Some(&body[i + 1..])),
            None => (body, None),
        };
        let mut rule = NetworkRule {
            exception,
            pattern: pattern_part.to_string(),
            host_pattern: None,
            path_pattern: None,
            types: Vec::new(),
            negated_types: Vec::new(),
            third_party: None,
            raw: raw.clone(),
        };
        if let Some(options) = options_part {
            for token in options.split(',') {
                let token = token.trim();
                let (negated, name) = match token.strip_prefix('~') {
                    Some(rest) => (true, rest),
                    None => (false, token),
                };
                match name {
                    "third-party" => rule.third_party = Some(!negated),
                    _ => {
                        if let Some(rt) = ResourceType::from_token(name) {
                            if negated {
                                rule.negated_types.push(rt);
                            } else {
                                rule.types.push(rt);
                            }
                        }
                        // Unknown options ($domain=, $allowed, ...) are ignored.
                    }
                }
            }
        }
        if pattern_part.starts_with('|') && !pattern_part.starts_with("||") {
            // Anchored pattern (`|http://...`): strip the leading pipe; the
            // match is then anchored at the start of the URL by definition.
            rule.pattern = pattern_part[1..].to_string();
        }
        if let Some(rest) = pattern_part.strip_prefix("||") {
            // Host ends at the first `/` or `^`.
            let host_end = rest.find(|c| c == '/' || c == '^').unwrap_or(rest.len());
            rule.host_pattern = Some(rest[..host_end].to_ascii_lowercase());
            let after = &rest[host_end..];
            if after.starts_with('/') {
                rule.path_pattern = Some(after.to_string());
            }
        }
        Some(rule)
    }

    pub fn matches(
        &self,
        request_url: &str,
        resource: ResourceType,
        page_url: Option<&str>,
    ) -> bool {
        if !self.types.is_empty() && !self.types.contains(&resource) {
            return false;
        }
        if self.negated_types.contains(&resource) {
            return false;
        }
        if let Some(want_third_party) = self.third_party {
            let actual = match page_url {
                Some(page) => url_util::is_third_party(page, request_url),
                None => false,
            };
            if actual != want_third_party {
                return false;
            }
        }
        if let Some(host_pattern) = &self.host_pattern {
            let parsed = match url_util::parse(request_url) {
                Some(p) if !p.host.is_empty() => p,
                _ => return false,
            };
            if !host_matches(&parsed.host, host_pattern) {
                return false;
            }
            if let Some(path_pattern) = &self.path_pattern {
                let mut target = parsed.path.clone();
                if let Some(query) = &parsed.query {
                    target.push('?');
                    target.push_str(query);
                }
                if !wildcard_match(path_pattern, &target) {
                    return false;
                }
            }
            return true;
        }
        wildcard_match(&self.pattern, request_url)
    }
}

/// True when `host` equals `pattern` or is a subdomain of it. A `*.` prefix
/// in the pattern means "subdomains only".
fn host_matches(host: &str, pattern: &str) -> bool {
    if let Some(suffix) = pattern.strip_prefix("*.") {
        // `*.example.com` matches subdomains only, never the apex itself.
        host.ends_with(&format!(".{suffix}"))
    } else {
        host == pattern || host.ends_with(&format!(".{pattern}"))
    }
}

fn is_separator(byte: u8) -> bool {
    matches!(
        byte,
        b'/' | b'?' | b'#' | b'&' | b':' | b';' | b'[' | b']' | b'@' | b'!'
    )
}

/// Wildcard matcher supporting `*` (any sequence) and `^` (a URL separator
/// or end of string, as in EasyList rules).
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pat = pattern.as_bytes();
    let txt = text.as_bytes();
    let mut p = 0usize;
    let mut t = 0usize;
    let mut star: Option<usize> = None;
    let mut star_t = 0usize;
    while t < txt.len() {
        if p < pat.len() && pat[p] == b'*' {
            star = Some(p);
            star_t = t;
            p += 1;
        } else if p < pat.len() && (pat[p] == txt[t] || (pat[p] == b'^' && is_separator(txt[t]))) {
            p += 1;
            t += 1;
        } else if let Some(s) = star {
            p = s + 1;
            star_t += 1;
            t = star_t;
        } else {
            return false;
        }
    }
    // Trailing `*` / `^` match the empty remainder (end of string).
    while p < pat.len() && (pat[p] == b'*' || pat[p] == b'^') {
        p += 1;
    }
    p == pat.len()
}

/// The blocking decision engine.
pub struct FilterEngine {
    pub enabled: bool,
    /// Strict mode adds a heuristic layer: third-party subresources whose
    /// path looks like an ad (`/ads/`, `/adserver/`, `/banner/`) are blocked
    /// even without a specific rule.
    pub strict: bool,
    domains: HashSet<String>,
    wildcard_domains: Vec<String>,
    network_rules: Vec<NetworkRule>,
    exceptions: Vec<NetworkRule>,
    /// `(domain pattern or None for generic, CSS selector)`
    cosmetic: Vec<(Option<String>, String)>,
    checked_count: u64,
    blocked_count: u64,
}

impl FilterEngine {
    pub fn new() -> Self {
        FilterEngine {
            enabled: true,
            strict: false,
            domains: HashSet::new(),
            wildcard_domains: Vec::new(),
            network_rules: Vec::new(),
            exceptions: Vec::new(),
            cosmetic: Vec::new(),
            checked_count: 0,
            blocked_count: 0,
        }
    }

    /// Engine preloaded with the built-in starter list.
    pub fn default_engine() -> Self {
        let mut engine = Self::new();
        engine.add_rules_text(BUILTIN_RULES);
        engine
    }

    pub fn rule_count(&self) -> usize {
        self.domains.len()
            + self.wildcard_domains.len()
            + self.network_rules.len()
            + self.exceptions.len()
            + self.cosmetic.len()
    }

    pub fn domain_count(&self) -> usize {
        self.domains.len() + self.wildcard_domains.len()
    }

    pub fn checked_count(&self) -> u64 {
        self.checked_count
    }

    pub fn blocked_count(&self) -> u64 {
        self.blocked_count
    }

    /// Add one rule line. Returns `true` if the line was a usable rule.
    pub fn add_rule_line(&mut self, line: &str) -> bool {
        let line = line.trim();
        if line.is_empty() || line.starts_with('!') {
            return false;
        }
        // Cosmetic rules first: `domain##selector` or `##selector`.
        if let Some(idx) = line.find("##") {
            let domain = &line[..idx];
            let selector = line[idx + 2..].trim();
            if selector.is_empty() {
                return false;
            }
            let domain = if domain.is_empty() {
                None
            } else {
                Some(url_util::normalize_host(domain))
            };
            self.cosmetic.push((domain, selector.to_string()));
            return true;
        }
        if line.starts_with("#@#") {
            // Cosmetic exception — not needed for the CSS layer we inject.
            return false;
        }
        if line.starts_with("@@") || line.starts_with("||") || line.starts_with('|') {
            if let Some(rule) = NetworkRule::parse(line) {
                if rule.exception {
                    self.exceptions.push(rule);
                } else {
                    self.network_rules.push(rule);
                }
                return true;
            }
            return false;
        }
        // Hosts-file style: `0.0.0.0 domain`, `127.0.0.1 domain`, or a bare
        // domain on its own line.
        let mut tokens = line.split_whitespace();
        let first = match tokens.next() {
            Some(t) => t,
            None => return false,
        };
        let domain = match first {
            "0.0.0.0" | "127.0.0.1" | "0.0.0.1" | "::1" => match tokens.next() {
                Some(d) => d,
                None => return false,
            },
            _ => {
                if tokens.next().is_some() {
                    return false;
                }
                first
            }
        };
        if domain.contains("://") || domain.contains('/') || domain.contains('$') {
            return false;
        }
        if domain.starts_with("*.") {
            self.wildcard_domains.push(domain.to_ascii_lowercase());
        } else if domain.contains('.')
            && domain
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
        {
            self.domains.insert(url_util::normalize_host(domain));
        } else {
            return false;
        }
        true
    }

    /// Add every rule in `text`. Returns how many rules were accepted.
    pub fn add_rules_text(&mut self, text: &str) -> usize {
        text.lines().filter(|l| self.add_rule_line(l)).count()
    }

    /// Load rules from a file (user lists, EasyList exports, ...).
    pub fn load_file(&mut self, path: &Path) -> std::io::Result<usize> {
        let text = std::fs::read_to_string(path)?;
        Ok(self.add_rules_text(&text))
    }

    fn domain_blocked(&self, host: &str) -> Option<String> {
        let mut current = host.to_ascii_lowercase();
        loop {
            if self.domains.contains(&current) {
                return Some(current);
            }
            match current.find('.') {
                Some(idx) if idx + 1 < current.len() => current = current[idx + 1..].to_string(),
                _ => break,
            }
        }
        for pattern in &self.wildcard_domains {
            if host_matches(&host.to_ascii_lowercase(), pattern) {
                return Some(pattern.clone());
            }
        }
        None
    }

    /// Pure decision — no counters are touched. `page_url` enables the
    /// `$third-party` tests; pass `None` when there is no embedding page.
    pub fn check(&self, url: &str, resource: ResourceType, page_url: Option<&str>) -> Decision {
        if !self.enabled {
            return Decision::allow();
        }
        let parsed = match url_util::parse(url) {
            Some(p) if !p.host.is_empty() => p,
            _ => return Decision::allow(),
        };
        // Exceptions always win.
        for exception in &self.exceptions {
            if exception.matches(url, resource, page_url) {
                return Decision {
                    blocked: false,
                    reason: None,
                    matched_rule: Some(exception.raw.clone()),
                };
            }
        }
        for rule in &self.network_rules {
            if rule.matches(url, resource, page_url) {
                return Decision::block(BlockReason::NetworkRule, rule.raw.clone());
            }
        }
        if let Some(domain) = self.domain_blocked(&parsed.host) {
            return Decision::block(BlockReason::DomainBlock, domain);
        }
        if self.strict
            && resource != ResourceType::MainFrame
            && page_url.is_some_and(|page| url_util::is_third_party(page, url))
        {
            let lower_path = parsed.path.to_ascii_lowercase();
            if [
                "/ads/",
                "/adserver/",
                "/banner/",
                "/advertisement",
                "/tracking/",
            ]
            .iter()
            .any(|needle| lower_path.contains(needle))
            {
                return Decision::block(
                    BlockReason::NetworkRule,
                    "strict: third-party ad-like path".to_string(),
                );
            }
        }
        Decision::allow()
    }

    /// Counting decision used by the proxy and the GUI.
    pub fn should_block(
        &mut self,
        url: &str,
        resource: ResourceType,
        page_url: Option<&str>,
    ) -> Decision {
        self.checked_count += 1;
        let decision = self.check(url, resource, page_url);
        if decision.blocked {
            self.blocked_count += 1;
        }
        decision
    }

    /// CSS to inject into a page so cosmetic rules hide ad containers.
    pub fn cosmetic_css(&self, domain: &str) -> String {
        if !self.enabled {
            return String::new();
        }
        let domain = url_util::normalize_host(domain);
        let mut css = String::new();
        for (pattern, selector) in &self.cosmetic {
            let applies = match pattern {
                None => true,
                Some(p) => domain == *p || domain.ends_with(&format!(".{p}")),
            };
            if applies {
                css.push_str(selector);
                css.push_str(" { display: none !important; }\n");
            }
        }
        css
    }
}

impl Default for FilterEngine {
    fn default() -> Self {
        Self::new()
    }
}

/// Built-in starter list (see `rules/builtin.txt`).
pub const BUILTIN_RULES: &str = include_str!("../rules/builtin.txt");

#[cfg(test)]
mod tests {
    use super::*;

    fn engine_with(text: &str) -> FilterEngine {
        let mut engine = FilterEngine::new();
        engine.add_rules_text(text);
        engine
    }

    #[test]
    fn host_rule_blocks_subdomains() {
        let engine = engine_with("0.0.0.0 doubleclick.net");
        assert!(
            engine
                .check("https://ads.doubleclick.net/x", ResourceType::Image, None)
                .blocked
        );
        assert!(
            engine
                .check("https://doubleclick.net/x", ResourceType::Script, None)
                .blocked
        );
        assert!(
            !engine
                .check("https://example.com/", ResourceType::MainFrame, None)
                .blocked
        );
        assert!(
            !engine
                .check("https://notdoubleclick.net/", ResourceType::MainFrame, None)
                .blocked
        );
    }

    #[test]
    fn bare_domain_and_wildcard_domain() {
        let engine = engine_with("tracker.example.com\n*.ads.example.org");
        assert!(
            engine
                .check("https://tracker.example.com/", ResourceType::Script, None)
                .blocked
        );
        assert!(
            engine
                .check("https://x.ads.example.org/", ResourceType::Script, None)
                .blocked
        );
        assert!(
            !engine
                .check("https://ads.example.org/", ResourceType::Script, None)
                .blocked
        );
    }

    #[test]
    fn exception_beats_block() {
        let engine = engine_with("0.0.0.0 example.com\n@@||allowed.example.com^");
        assert!(
            engine
                .check("https://example.com/", ResourceType::MainFrame, None)
                .blocked
        );
        let decision = engine.check(
            "https://allowed.example.com/",
            ResourceType::MainFrame,
            None,
        );
        assert!(!decision.blocked);
        assert!(decision.matched_rule.is_some());
    }

    #[test]
    fn network_rule_type_and_third_party_filters() {
        let engine = engine_with("||ads.example.com^$script\n||tracker.example.com^$third-party");
        assert!(
            engine
                .check("https://ads.example.com/a.js", ResourceType::Script, None)
                .blocked
        );
        assert!(
            !engine
                .check("https://ads.example.com/a.png", ResourceType::Image, None)
                .blocked
        );
        assert!(
            engine
                .check(
                    "https://tracker.example.com/beacon",
                    ResourceType::Xhr,
                    Some("https://site.example.org/"),
                )
                .blocked
        );
        assert!(
            !engine
                .check(
                    "https://tracker.example.com/beacon",
                    ResourceType::Xhr,
                    Some("https://tracker.example.com/"),
                )
                .blocked
        );
    }

    #[test]
    fn path_rule_and_anchor() {
        let engine = engine_with("||example.com/ads/*\n|http://ads.*^$image");
        assert!(
            engine
                .check(
                    "https://example.com/ads/banner.png",
                    ResourceType::Image,
                    None
                )
                .blocked
        );
        assert!(
            !engine
                .check("https://example.com/news", ResourceType::MainFrame, None)
                .blocked
        );
        assert!(
            engine
                .check("http://ads.foo.net/x.png", ResourceType::Image, None)
                .blocked
        );
        assert!(
            !engine
                .check("https://ads.foo.net/x.png", ResourceType::Image, None)
                .blocked
        );
    }

    #[test]
    fn strict_mode_heuristic() {
        let mut engine = engine_with("");
        engine.strict = true;
        assert!(
            engine
                .check(
                    "https://cdn.other.net/ads/pixel.gif",
                    ResourceType::Image,
                    Some("https://site.example.com/"),
                )
                .blocked
        );
        assert!(
            !engine
                .check(
                    "https://cdn.site.example.com/ads/pixel.gif",
                    ResourceType::Image,
                    Some("https://site.example.com/"),
                )
                .blocked
        );
    }

    #[test]
    fn cosmetic_css_scoped_by_domain() {
        let engine = engine_with("##.ad-banner\nexample.com##.hero-ad");
        let css = engine.cosmetic_css("example.com");
        assert!(css.contains(".ad-banner"));
        assert!(css.contains(".hero-ad"));
        let other = engine.cosmetic_css("other.org");
        assert!(other.contains(".ad-banner"));
        assert!(!other.contains(".hero-ad"));
    }

    #[test]
    fn disabled_engine_allows_everything() {
        let mut engine = engine_with("0.0.0.0 doubleclick.net");
        engine.enabled = false;
        assert!(
            !engine
                .check("https://doubleclick.net/", ResourceType::MainFrame, None)
                .blocked
        );
    }

    #[test]
    fn builtin_list_loads_and_blocks_ads() {
        let engine = FilterEngine::default_engine();
        assert!(engine.rule_count() > 100);
        assert!(
            engine
                .check(
                    "https://ads.doubleclick.net/pagead/js",
                    ResourceType::Script,
                    None
                )
                .blocked
        );
        assert!(
            engine
                .check("https://www.wikipedia.org/", ResourceType::MainFrame, None)
                .blocked
                == false
        );
    }

    #[test]
    fn should_block_counts() {
        let mut engine = engine_with("0.0.0.0 doubleclick.net");
        engine.should_block("https://doubleclick.net/", ResourceType::Image, None);
        engine.should_block("https://example.com/", ResourceType::Image, None);
        assert_eq!(engine.checked_count(), 2);
        assert_eq!(engine.blocked_count(), 1);
    }
}
