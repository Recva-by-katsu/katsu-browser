//! Built-in tools that make Katsu more than a WebView wrapper.
//!
//! Everything here is pure logic (no network, no GUI), so the same tools
//! power the `katsu://tools` page, the CLI, and any future Android UI.
//!
//! * Base64 + percent coding for quick debugging.
//! * SHA-256 (from scratch) for file/hash checks.
//! * Reader mode: turn a messy article page into clean, readable text.
//! * Speed-dial tiles built from history and bookmarks.
//! * Password generator and a configurable mouse-gesture map (Via-style).
//! * Text statistics (word count, reading time).

use crate::bookmarks::BookmarkNode;
use crate::history::History;
use crate::url_util::domain_of;

// ---------------------------------------------------------------------------
// Text statistics
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextStats {
    pub words: usize,
    pub characters: usize,
    pub sentences: usize,
    /// Estimated reading time at ~200 words per minute, rounded up.
    pub reading_minutes: u32,
}

pub fn text_stats(text: &str) -> TextStats {
    let words = text.split_whitespace().count();
    let sentences = text
        .chars()
        .filter(|c| matches!(c, '.' | '!' | '?'))
        .count();
    TextStats {
        words,
        characters: text.chars().count(),
        sentences,
        reading_minutes: if words == 0 {
            0
        } else {
            ((words as f64) / 200.0).ceil() as u32
        },
    }
}

// ---------------------------------------------------------------------------
// Base64
// ---------------------------------------------------------------------------

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const B64_URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub fn base64_encode(data: &[u8]) -> String {
    encode_with(data, B64_ALPHABET)
}

/// URL-safe variant (`-` / `_`, still padded).
pub fn base64_url_encode(data: &[u8]) -> String {
    encode_with(data, B64_URL_ALPHABET)
}

fn encode_with(data: &[u8], alphabet: &[u8; 64]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(alphabet[((n >> 18) & 63) as usize] as char);
        out.push(alphabet[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            alphabet[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            alphabet[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn b64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

/// Decode standard or URL-safe Base64. Padding is optional.
pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        if chunk.len() < 2 {
            return Err("truncated base64 input".to_string());
        }
        let mut vals = [0u8; 4];
        for (i, &b) in chunk.iter().enumerate() {
            vals[i] = if b == b'=' {
                0
            } else {
                b64_value(b).ok_or_else(|| format!("invalid base64 byte: {}", b as char))?
            };
        }
        let n = ((vals[0] as u32) << 18)
            | ((vals[1] as u32) << 12)
            | ((vals[2] as u32) << 6)
            | (vals[3] as u32);
        out.push((n >> 16) as u8);
        if chunk.len() > 2 && chunk[2] != b'=' {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 && chunk[3] != b'=' {
            out.push(n as u8);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// SHA-256 (FIPS 180-4), implemented with only the standard library
// ---------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn sha256_compress(state: &mut [u32; 8], block: &[u8]) {
    let mut w = [0u32; 64];
    for i in 0..16 {
        w[i] = u32::from_be_bytes([
            block[i * 4],
            block[i * 4 + 1],
            block[i * 4 + 2],
            block[i * 4 + 3],
        ]);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h) = (
        state[0], state[1], state[2], state[3], state[4], state[5], state[6], state[7],
    );
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(SHA256_K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

fn sha256_digest(data: &[u8]) -> [u8; 32] {
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in padded.chunks_exact(64) {
        sha256_compress(&mut state, chunk);
    }
    let mut digest = [0u8; 32];
    for (i, word) in state.iter().enumerate() {
        digest[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

pub fn sha256_hex(data: &[u8]) -> String {
    sha256_digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Convenience wrapper: SHA-256 of a UTF-8 string.
pub fn sha256_hex_str(text: &str) -> String {
    sha256_hex(text.as_bytes())
}

// ---------------------------------------------------------------------------
// Random bytes + password generator
// ---------------------------------------------------------------------------

/// Best-effort random bytes. On Unix this reads `/dev/urandom` (the
/// cryptographically sound source); elsewhere it falls back to a
/// time/pid-seeded xorshift, which is fine for a convenience generator but
/// is not a substitute for a real CSPRNG.
pub fn random_bytes(count: usize) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
            let mut buffer = vec![0u8; count];
            if file.read_exact(&mut buffer).is_ok() {
                return buffer;
            }
        }
    }
    let mut state = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15)
        ^ (std::process::id() as u64).wrapping_mul(0x2545_F491_4F6C_dd1D);
    if state == 0 {
        state = 0x1234_5678_9ABC_DEF1;
    }
    (0..count)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        })
        .collect()
}

/// Generate a password. Always includes at least one letter and one digit
/// when `length >= 2`; symbols are added when requested.
pub fn generate_password(length: usize, use_symbols: bool) -> String {
    if length == 0 {
        return String::new();
    }
    let mut charset =
        String::from("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789");
    if use_symbols {
        charset.push_str("!@#$%^&*()-_=+[]{}<>?.,;");
    }
    let bytes = random_bytes(length);
    let mut password: String = bytes
        .iter()
        .map(|b| charset.as_bytes()[*b as usize % charset.len()] as char)
        .collect();
    if length >= 2 {
        if !password.chars().any(|c| c.is_ascii_alphabetic()) {
            password.replace_range(0..1, "a");
        }
        if !password.chars().any(|c| c.is_ascii_digit()) {
            password.replace_range(1..2, "7");
        }
    }
    password
}

// ---------------------------------------------------------------------------
// Reader mode
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderArticle {
    pub title: String,
    pub text: String,
}

/// Extract readable text from an HTML document: drops scripts, styles,
/// navigation, and footers, then keeps headings and paragraphs. Returns
/// `None` when there is no meaningful content.
pub fn extract_reader(html: &str) -> Option<ReaderArticle> {
    let mut title = String::new();
    if let Some(start) = html.to_ascii_lowercase().find("<title") {
        let after = &html[start..];
        if let Some(open_end) = after.find('>') {
            if let Some(close) = after[open_end + 1..].find("</title") {
                title = unescape_entities(&strip_tags(&after[open_end + 1..open_end + 1 + close]))
                    .trim()
                    .to_string();
            }
        }
    }
    let mut kept = String::new();
    let mut skipping: Option<&str> = None;
    let mut in_block = false;
    for token in split_html_tokens(html) {
        let lower = token.to_ascii_lowercase();
        if let Some(close) = skipping {
            if lower.starts_with(&format!("</{close}")) {
                skipping = None;
            }
            continue;
        }
        if lower.starts_with("<script") || lower.starts_with("<style") {
            skipping = Some(if lower.starts_with("<script") {
                "script"
            } else {
                "style"
            });
            continue;
        }
        if lower.starts_with("<nav") || lower.starts_with("<footer") || lower.starts_with("<header")
        {
            skipping = Some(if lower.starts_with("<nav") {
                "nav"
            } else if lower.starts_with("<footer") {
                "footer"
            } else {
                "header"
            });
            continue;
        }
        if is_block_tag(&lower) {
            in_block = true;
            // Text after the opening tag (e.g. `<p>Hello`).
            if let Some(open_end) = token.find('>') {
                let inner = &token[open_end + 1..];
                let cleaned = unescape_entities(&strip_tags(inner));
                let text = cleaned.trim();
                if !text.is_empty() {
                    kept.push_str(text);
                    kept.push(' ');
                }
            }
            continue;
        }
        if lower.starts_with("</h") || lower.starts_with("</p") || lower.starts_with("</li") {
            if in_block && !kept.ends_with("\n\n") {
                kept.push_str("\n\n");
            }
            in_block = false;
            continue;
        }
        if in_block && !lower.starts_with('<') {
            // Plain text inside a block tag (including nested formatting).
            let cleaned = unescape_entities(&token);
            let text = cleaned.trim();
            if !text.is_empty() {
                kept.push_str(text);
                kept.push(' ');
            }
        }
        // Other markup and stray text outside blocks is ignored.
    }
    let text = kept.trim().to_string();
    if text.len() < 40 {
        return None;
    }
    Some(ReaderArticle { title, text })
}

fn is_block_tag(lower_tag: &str) -> bool {
    lower_tag.starts_with("<h1")
        || lower_tag.starts_with("<h2")
        || lower_tag.starts_with("<h3")
        || lower_tag.starts_with("<p")
        || lower_tag.starts_with("<li")
}

fn split_html_tokens(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => {
                if !current.trim().is_empty() {
                    out.push(std::mem::take(&mut current));
                }
                in_tag = true;
                current.push(ch);
            }
            '>' => {
                in_tag = false;
                current.push(ch);
                out.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
        let _ = in_tag;
    }
    if !current.trim().is_empty() {
        out.push(current);
    }
    out
}

fn strip_tags(text: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Decode the common HTML entities found in article text.
pub fn unescape_entities(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&#160;", " ")
}

pub fn is_image_url(url: &str) -> bool {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or(url)
        .to_ascii_lowercase();
    [
        ".jpg", ".jpeg", ".png", ".gif", ".webp", ".avif", ".svg", ".bmp",
    ]
    .iter()
    .any(|ext| path.ends_with(ext))
}

// ---------------------------------------------------------------------------
// Speed dial
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeedDialTile {
    pub title: String,
    pub url: String,
    pub domain: String,
}

/// Build speed-dial tiles: most-visited history first, then bookmarks,
/// deduplicated by URL.
pub fn speed_dial_tiles(
    history: &History,
    bookmarks: &crate::bookmarks::Bookmarks,
    limit: usize,
) -> Vec<SpeedDialTile> {
    let mut tiles = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for entry in history.most_visited(limit) {
        if seen.contains(&entry.url.as_str()) {
            continue;
        }
        seen.push(&entry.url);
        tiles.push(SpeedDialTile {
            title: if entry.title.is_empty() {
                domain_of(&entry.url).unwrap_or_else(|| entry.url.clone())
            } else {
                entry.title.clone()
            },
            domain: domain_of(&entry.url).unwrap_or_default(),
            url: entry.url.clone(),
        });
    }
    for node in bookmarks.all_items() {
        if let BookmarkNode::Item { title, url, .. } = node {
            if seen.contains(&url.as_str()) || tiles.len() >= limit {
                continue;
            }
            seen.push(url.as_str());
            tiles.push(SpeedDialTile {
                title: title.clone(),
                domain: domain_of(url).unwrap_or_default(),
                url: url.clone(),
            });
        }
    }
    tiles
}

// ---------------------------------------------------------------------------
// Mouse gestures (Via-style, modelled for desktop key + gesture bindings)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserAction {
    Back,
    Forward,
    NewTab,
    CloseTab,
    Reload,
    Stop,
    NextTab,
    PreviousTab,
    Home,
    ToggleAdblock,
}

impl BrowserAction {
    pub fn label(&self) -> &'static str {
        match self {
            BrowserAction::Back => "Back",
            BrowserAction::Forward => "Forward",
            BrowserAction::NewTab => "New tab",
            BrowserAction::CloseTab => "Close tab",
            BrowserAction::Reload => "Reload",
            BrowserAction::Stop => "Stop loading",
            BrowserAction::NextTab => "Next tab",
            BrowserAction::PreviousTab => "Previous tab",
            BrowserAction::Home => "Home / new tab",
            BrowserAction::ToggleAdblock => "Toggle ad-block",
        }
    }
}

/// A named gesture sequence, e.g. `left` = swipe/drag to the left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GestureBinding {
    pub gesture: String,
    pub action: BrowserAction,
}

impl Default for GestureBinding {
    fn default() -> Self {
        GestureBinding {
            gesture: String::new(),
            action: BrowserAction::Back,
        }
    }
}

/// Default gesture map inspired by Via: horizontal drags navigate,
/// vertical drags open/close tabs.
pub fn default_gestures() -> Vec<GestureBinding> {
    vec![
        GestureBinding {
            gesture: "drag-left".into(),
            action: BrowserAction::Back,
        },
        GestureBinding {
            gesture: "drag-right".into(),
            action: BrowserAction::Forward,
        },
        GestureBinding {
            gesture: "drag-up".into(),
            action: BrowserAction::NewTab,
        },
        GestureBinding {
            gesture: "drag-down".into(),
            action: BrowserAction::CloseTab,
        },
        GestureBinding {
            gesture: "drag-left-right".into(),
            action: BrowserAction::Reload,
        },
        GestureBinding {
            gesture: "drag-right-left".into(),
            action: BrowserAction::Stop,
        },
        GestureBinding {
            gesture: "wheel-up".into(),
            action: BrowserAction::PreviousTab,
        },
        GestureBinding {
            gesture: "wheel-down".into(),
            action: BrowserAction::NextTab,
        },
    ]
}

pub fn action_for_gesture(gestures: &[GestureBinding], gesture: &str) -> Option<BrowserAction> {
    gestures
        .iter()
        .find(|g| g.gesture == gesture)
        .map(|g| g.action)
}

// ---------------------------------------------------------------------------
// JSON pretty-print (via the built-in parser)
// ---------------------------------------------------------------------------

pub fn json_pretty(input: &str) -> Result<String, String> {
    let value = crate::json::parse(input).map_err(|e| e.to_string())?;
    Ok(crate::json::to_string_pretty(&value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bookmarks::Bookmarks;

    #[test]
    fn base64_known_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"hello world"), "aGVsbG8gd29ybGQ=");
        assert_eq!(base64_decode("aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
        assert_eq!(base64_decode("Zg").unwrap(), b"f");
        assert!(base64_decode("!!").is_err());
    }

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256_hex_str(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex_str("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex_str("hello world"),
            "b94d27b9934d3e08a52e52d7da7dabfac484efe37a5380ee9088f7ace2efcde9"
        );
    }

    #[test]
    fn password_has_letters_and_digits() {
        let password = generate_password(16, true);
        assert_eq!(password.len(), 16);
        assert!(password.chars().any(|c| c.is_ascii_alphabetic()));
        assert!(password.chars().any(|c| c.is_ascii_digit()));
        assert_eq!(generate_password(0, false), "");
    }

    #[test]
    fn reader_extracts_article_text() {
        let html = "<html><head><title>Contoh Artikel</title></head><body>\
                    <nav>Menu navigasi</nav><script>var x=1;</script>\
                    <h1>Judul</h1><p>Paragraf pertama artikel ini cukup panjang agar lolos filter.</p>\
                    <p>Paragraf kedua juga panjang dan berisi isi yang berguna.</p>\
                    <footer>Copyright</footer></body></html>";
        let article = extract_reader(html).expect("reader should find content");
        assert_eq!(article.title, "Contoh Artikel");
        assert!(article.text.contains("Paragraf pertama"));
        assert!(!article.text.contains("Menu navigasi"));
        assert!(!article.text.contains("Copyright"));
    }

    #[test]
    fn reader_rejects_thin_pages() {
        assert!(extract_reader("<p>hi</p>").is_none());
    }

    #[test]
    fn text_stats_and_gestures() {
        let stats = text_stats("Satu dua tiga. Empat lima!");
        assert_eq!(stats.words, 5);
        assert_eq!(stats.sentences, 2);
        let gestures = default_gestures();
        assert_eq!(
            action_for_gesture(&gestures, "drag-left"),
            Some(BrowserAction::Back)
        );
        assert_eq!(action_for_gesture(&gestures, "nope"), None);
    }

    #[test]
    fn speed_dial_dedupes_history_and_bookmarks() {
        let mut history = History::new();
        history.record("https://example.com/", "Example");
        let mut bookmarks = Bookmarks::new();
        bookmarks.add("Example", "https://example.com/", None, 1);
        bookmarks.add("Rust", "https://www.rust-lang.org/", None, 1);
        let tiles = speed_dial_tiles(&history, &bookmarks, 8);
        assert_eq!(tiles.len(), 2);
        assert_eq!(tiles[0].url, "https://example.com/");
    }

    #[test]
    fn json_pretty_works() {
        let pretty = json_pretty(r#"{"a":1}"#).unwrap();
        assert!(pretty.contains('\n'));
        assert!(json_pretty("{bad").is_err());
    }
}
