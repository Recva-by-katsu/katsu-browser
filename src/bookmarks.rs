//! Bookmarks as a folder tree, with JSON and Netscape HTML import/export.
//!
//! The HTML format is the de-facto standard shared by Chrome, Firefox, and
//! Edge (`<DT><A HREF="...">title</A>` inside `<DL>` blocks), so a user's
//! bookmarks move between browsers without loss.

use crate::json::Value;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookmarkNode {
    Folder {
        name: String,
        children: Vec<BookmarkNode>,
    },
    Item {
        title: String,
        url: String,
        added: u64,
    },
}

impl BookmarkNode {
    pub fn is_folder(&self) -> bool {
        matches!(self, BookmarkNode::Folder { .. })
    }

    pub fn name(&self) -> &str {
        match self {
            BookmarkNode::Folder { name, .. } => name,
            BookmarkNode::Item { title, .. } => title,
        }
    }

    pub fn folder(name: impl Into<String>) -> BookmarkNode {
        BookmarkNode::Folder {
            name: name.into(),
            children: Vec::new(),
        }
    }

    pub fn item(title: impl Into<String>, url: impl Into<String>, added: u64) -> BookmarkNode {
        BookmarkNode::Item {
            title: title.into(),
            url: url.into(),
            added,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmarks {
    root: BookmarkNode,
}

impl Bookmarks {
    pub fn new() -> Self {
        Bookmarks {
            root: BookmarkNode::folder("Bookmarks bar"),
        }
    }

    /// Add (or move) a bookmark. `parent` is a `/`-separated folder path
    /// relative to the root, e.g. `News/Tech`. Missing folders are created.
    /// Returns `true` when a new entry was created.
    pub fn add(
        &mut self,
        title: impl Into<String>,
        url: impl Into<String>,
        parent: Option<&str>,
        added: u64,
    ) -> bool {
        let title = title.into();
        let url = url.into();
        // Remove any existing entry for this URL so re-adding moves it.
        self.remove(&url);
        let folder = self.ensure_folder(parent.unwrap_or(""));
        folder.push(BookmarkNode::item(title, url, added));
        true
    }

    fn ensure_folder<'a>(&'a mut self, path: &str) -> &'a mut Vec<BookmarkNode> {
        // The root is always a folder in practice; normalize defensively.
        if !matches!(self.root, BookmarkNode::Folder { .. }) {
            self.root = BookmarkNode::folder("Bookmarks bar");
        }
        let children = match &mut self.root {
            BookmarkNode::Folder { children, .. } => children,
            BookmarkNode::Item { .. } => unreachable!("root normalized above"),
        };
        let mut current = children;
        for segment in path.split('/').filter(|s| !s.is_empty()) {
            let idx = current.iter().position(|n| match n {
                BookmarkNode::Folder { name, .. } => name == segment,
                _ => false,
            });
            let idx = match idx {
                Some(i) => i,
                None => {
                    current.push(BookmarkNode::folder(segment));
                    current.len() - 1
                }
            };
            if !matches!(&current[idx], BookmarkNode::Folder { .. }) {
                return current;
            }
            current = match &mut current[idx] {
                BookmarkNode::Folder { children, .. } => children,
                _ => unreachable!("folder check above"),
            };
        }
        current
    }

    /// Remove the bookmark for `url`. Returns `true` when something was
    /// removed.
    pub fn remove(&mut self, url: &str) -> bool {
        remove_from(&mut self.root, url)
    }

    pub fn find(&self, url: &str) -> Option<&BookmarkNode> {
        find_in(&self.root, url)
    }

    /// All leaf items, flattened (folder order preserved).
    pub fn all_items(&self) -> Vec<&BookmarkNode> {
        let mut out = Vec::new();
        collect_items(&self.root, &mut out);
        out
    }

    pub fn search(&self, query: &str) -> Vec<&BookmarkNode> {
        let needle = query.trim().to_ascii_lowercase();
        self.all_items()
            .into_iter()
            .filter(|n| {
                needle.is_empty()
                    || n.name().to_ascii_lowercase().contains(&needle)
                    || match n {
                        BookmarkNode::Item { url, .. } => {
                            url.to_ascii_lowercase().contains(&needle)
                        }
                        _ => false,
                    }
            })
            .collect()
    }

    pub fn len(&self) -> usize {
        self.all_items().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Toggle a bookmark: remove it if present, add it otherwise. Returns
    /// `true` when the bookmark now exists.
    pub fn toggle(&mut self, title: impl Into<String>, url: impl Into<String>) -> bool {
        let title = title.into();
        let url = url.into();
        if self.find(&url).is_some() {
            self.remove(&url);
            false
        } else {
            let added = crate::history::now_unix();
            self.add(title, url, None, added);
            true
        }
    }

    // ---- persistence -------------------------------------------------

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::json::save_file(path, &node_to_value(&self.root))
    }

    pub fn load(path: &Path) -> Bookmarks {
        match crate::json::load_file(path) {
            Ok(Some(value)) => match node_from_value(&value) {
                Some(root) => Bookmarks { root },
                None => Bookmarks::new(),
            },
            _ => Bookmarks::new(),
        }
    }

    // ---- Netscape HTML import/export ---------------------------------

    pub fn export_html(&self) -> String {
        let mut out = String::from(
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<!-- This is a Netscape Bookmark file -->\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
        );
        write_folder_html(&self.root, &mut out);
        out.push_str("</DL><p>\n");
        out
    }

    /// Import the Netscape bookmark HTML format. Unknown markup is ignored;
    /// the parser never fails hard on a partial file.
    pub fn import_html(&mut self, html: &str) -> usize {
        let mut count = 0;
        let mut folder_path: Vec<String> = Vec::new();
        let mut lines = html.lines().peekable();
        while let Some(line) = lines.next() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed
                .strip_prefix("<H3")
                .and_then(|r| r.split('>').nth(1))
            {
                let name = strip_tags(rest.trim_end_matches("</H3>").trim());
                folder_path.push(name);
            } else if trimmed.contains("</DL>") {
                folder_path.pop();
            } else if let Some(url) = extract_href(trimmed) {
                let title = extract_anchor_text(trimmed);
                let path = if folder_path.is_empty() {
                    None
                } else {
                    Some(folder_path.join("/"))
                };
                self.add(title, url, path.as_deref(), crate::history::now_unix());
                count += 1;
            }
        }
        count
    }
}

fn remove_from(node: &mut BookmarkNode, url: &str) -> bool {
    if let BookmarkNode::Folder { children, .. } = node {
        if let Some(pos) = children.iter().position(|n| match n {
            BookmarkNode::Item { url: u, .. } => u == url,
            _ => false,
        }) {
            children.remove(pos);
            return true;
        }
        return children.iter_mut().any(|child| remove_from(child, url));
    }
    false
}

fn find_in<'a>(node: &'a BookmarkNode, url: &str) -> Option<&'a BookmarkNode> {
    match node {
        BookmarkNode::Item { url: u, .. } if u == url => Some(node),
        BookmarkNode::Folder { children, .. } => children.iter().find_map(|c| find_in(c, url)),
        _ => None,
    }
}

fn collect_items<'a>(node: &'a BookmarkNode, out: &mut Vec<&'a BookmarkNode>) {
    match node {
        BookmarkNode::Folder { children, .. } => {
            for child in children {
                collect_items(child, out);
            }
        }
        BookmarkNode::Item { .. } => out.push(node),
    }
}

fn node_to_value(node: &BookmarkNode) -> Value {
    match node {
        BookmarkNode::Folder { name, children } => Value::object(vec![
            ("type".into(), Value::string("folder")),
            ("name".into(), Value::string(name)),
            (
                "children".into(),
                Value::array(children.iter().map(node_to_value).collect()),
            ),
        ]),
        BookmarkNode::Item { title, url, added } => Value::object(vec![
            ("type".into(), Value::string("item")),
            ("title".into(), Value::string(title)),
            ("url".into(), Value::string(url)),
            ("added".into(), Value::int(*added as i64)),
        ]),
    }
}

fn node_from_value(value: &Value) -> Option<BookmarkNode> {
    match value.get("type")?.as_str()? {
        "folder" => Some(BookmarkNode::Folder {
            name: value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            children: value
                .get("children")?
                .as_array()?
                .iter()
                .filter_map(node_from_value)
                .collect(),
        }),
        "item" => Some(BookmarkNode::Item {
            title: value
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            url: value.get("url")?.as_str()?.to_string(),
            added: value
                .get("added")
                .and_then(Value::as_int)
                .unwrap_or(0)
                .max(0) as u64,
        }),
        _ => None,
    }
}

fn write_folder_html(folder: &BookmarkNode, out: &mut String) {
    if let BookmarkNode::Folder { children, .. } = folder {
        for child in children {
            match child {
                BookmarkNode::Folder { name, .. } => {
                    out.push_str(&format!("<DT><H3>{}</H3>\n<DL><p>\n", escape_html(name)));
                    write_folder_html(child, out);
                    out.push_str("</DL><p>\n");
                }
                BookmarkNode::Item { title, url, .. } => {
                    out.push_str(&format!(
                        "<DT><A HREF=\"{}\" ADD_DATE=\"0\">{}</A>\n",
                        escape_attr(url),
                        escape_html(title)
                    ));
                }
            }
        }
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_attr(text: &str) -> String {
    escape_html(text).replace('"', "&quot;")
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
    out.trim().to_string()
}

fn extract_href(line: &str) -> Option<String> {
    let upper = line.to_ascii_uppercase();
    let start = upper.find("HREF=\"")? + 6;
    let end = line[start..].find('"')?;
    Some(line[start..start + end].to_string())
}

fn extract_anchor_text(line: &str) -> String {
    let start = match line.find('>') {
        Some(i) => i + 1,
        None => return String::new(),
    };
    let rest = &line[start..];
    match rest.find("</A>") {
        Some(end) => rest[..end].to_string(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_find_remove() {
        let mut bookmarks = Bookmarks::new();
        bookmarks.add("Rust", "https://www.rust-lang.org/", None, 1);
        assert!(bookmarks.find("https://www.rust-lang.org/").is_some());
        assert_eq!(bookmarks.len(), 1);
        assert!(bookmarks.remove("https://www.rust-lang.org/"));
        assert!(bookmarks.is_empty());
    }

    #[test]
    fn folders_created_from_path() {
        let mut bookmarks = Bookmarks::new();
        bookmarks.add("MDN", "https://developer.mozilla.org/", Some("Dev/Web"), 1);
        assert_eq!(bookmarks.len(), 1);
        // Re-adding the same URL moves it instead of duplicating.
        bookmarks.add("MDN", "https://developer.mozilla.org/", None, 2);
        assert_eq!(bookmarks.len(), 1);
    }

    #[test]
    fn toggle_adds_then_removes() {
        let mut bookmarks = Bookmarks::new();
        assert!(bookmarks.toggle("Example", "https://example.com/"));
        assert!(!bookmarks.toggle("Example", "https://example.com/"));
        assert!(bookmarks.is_empty());
    }

    #[test]
    fn html_round_trip() {
        let mut bookmarks = Bookmarks::new();
        bookmarks.add("Example", "https://example.com/", Some("News"), 1);
        let html = bookmarks.export_html();
        let mut imported = Bookmarks::new();
        assert_eq!(imported.import_html(&html), 1);
        assert_eq!(imported.len(), 1);
        assert!(imported.find("https://example.com/").is_some());
    }

    #[test]
    fn imports_chrome_style_html() {
        let html = "<DL><p>\n<DT><H3>Bookmarks bar</H3>\n<DL><p>\n<DT><A HREF=\"https://example.com/\">Example</A>\n</DL><p>\n</DL><p>\n";
        let mut bookmarks = Bookmarks::new();
        assert_eq!(bookmarks.import_html(html), 1);
        assert_eq!(bookmarks.len(), 1);
    }

    #[test]
    fn json_round_trip() {
        let dir = std::env::temp_dir().join(format!("katsu-bookmarks-{}", std::process::id()));
        let path = dir.join("bookmarks.json");
        let mut bookmarks = Bookmarks::new();
        bookmarks.add("Example", "https://example.com/", Some("News"), 42);
        bookmarks.save(&path).unwrap();
        let loaded = Bookmarks::load(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded.all_items()[0].name(), "Example");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
