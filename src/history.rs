//! Browsing history: one entry per URL, with visit counts and timestamps.
//!
//! Kept in memory and flushed to a JSON file on demand — same pattern as
//! Chrome's on-disk history, minus the SQLite overhead.

use crate::json::Value;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch, or `0` if the system clock is before it.
pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub visits: u32,
    pub first_visited: u64,
    pub last_visited: u64,
}

impl HistoryEntry {
    fn to_value(&self) -> Value {
        Value::object(vec![
            ("url".into(), Value::string(&self.url)),
            ("title".into(), Value::string(&self.title)),
            ("visits".into(), Value::int(self.visits as i64)),
            (
                "first_visited".into(),
                Value::int(self.first_visited as i64),
            ),
            ("last_visited".into(), Value::int(self.last_visited as i64)),
        ])
    }

    fn from_value(value: &Value) -> Option<HistoryEntry> {
        Some(HistoryEntry {
            url: value.get("url")?.as_str()?.to_string(),
            title: value
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            visits: value
                .get("visits")
                .and_then(Value::as_int)
                .unwrap_or(1)
                .max(0) as u32,
            first_visited: value
                .get("first_visited")
                .and_then(Value::as_int)
                .unwrap_or(0)
                .max(0) as u64,
            last_visited: value
                .get("last_visited")
                .and_then(Value::as_int)
                .unwrap_or(0)
                .max(0) as u64,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    entries: Vec<HistoryEntry>,
}

impl History {
    pub fn new() -> Self {
        History::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Record a visit. Re-visiting a URL bumps its counter and updates
    /// `last_visited` instead of duplicating the entry.
    pub fn record(&mut self, url: impl Into<String>, title: impl Into<String>) {
        let url = url.into();
        if url.is_empty() {
            return;
        }
        let title = title.into();
        let now = now_unix();
        if let Some(entry) = self.entries.iter_mut().find(|e| e.url == url) {
            entry.visits = entry.visits.saturating_add(1);
            entry.last_visited = now;
            if !title.is_empty() && entry.title.is_empty() {
                entry.title = title;
            }
            return;
        }
        self.entries.push(HistoryEntry {
            url,
            title,
            visits: 1,
            first_visited: now,
            last_visited: now,
        });
    }

    /// Case-insensitive substring search over URL and title, most recent
    /// visits first.
    pub fn search(&self, query: &str) -> Vec<&HistoryEntry> {
        let needle = query.trim().to_ascii_lowercase();
        let mut hits: Vec<&HistoryEntry> = self
            .entries
            .iter()
            .filter(|e| {
                needle.is_empty()
                    || e.url.to_ascii_lowercase().contains(&needle)
                    || e.title.to_ascii_lowercase().contains(&needle)
            })
            .collect();
        hits.sort_by_key(|e| std::cmp::Reverse(e.last_visited));
        hits
    }

    /// Most-visited entries first (ties broken by recency).
    pub fn most_visited(&self, limit: usize) -> Vec<&HistoryEntry> {
        let mut sorted: Vec<&HistoryEntry> = self.entries.iter().collect();
        sorted.sort_by(|a, b| {
            b.visits
                .cmp(&a.visits)
                .then(b.last_visited.cmp(&a.last_visited))
        });
        sorted.truncate(limit);
        sorted
    }

    /// Entries in reverse-chronological order.
    pub fn recent(&self, limit: usize) -> Vec<&HistoryEntry> {
        let mut sorted: Vec<&HistoryEntry> = self.entries.iter().collect();
        sorted.sort_by_key(|e| std::cmp::Reverse(e.last_visited));
        sorted.truncate(limit);
        sorted
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let value = Value::array(self.entries.iter().map(|e| e.to_value()).collect());
        crate::json::save_file(path, &value)
    }

    pub fn load(path: &Path) -> History {
        match crate::json::load_file(path) {
            Ok(Some(Value::Array(items))) => History {
                entries: items.iter().filter_map(HistoryEntry::from_value).collect(),
            },
            _ => History::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_merges_duplicates() {
        let mut history = History::new();
        history.record("https://example.com/", "Example");
        history.record("https://example.com/", "Example");
        history.record("https://other.com/", "");
        assert_eq!(history.len(), 2);
        assert_eq!(history.most_visited(1)[0].visits, 2);
    }

    #[test]
    fn search_is_case_insensitive() {
        let mut history = History::new();
        history.record("https://rust-lang.org/", "Rust");
        history.record("https://example.com/", "Example");
        assert_eq!(history.search("RUST").len(), 1);
        assert_eq!(history.search("").len(), 2);
    }

    #[test]
    fn save_load_round_trip() {
        let dir = std::env::temp_dir().join(format!("katsu-history-{}", std::process::id()));
        let path = dir.join("history.json");
        let mut history = History::new();
        history.record("https://example.com/", "Example");
        history.save(&path).unwrap();
        let loaded = History::load(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded.entries[0].url, "https://example.com/");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_missing_file_is_empty() {
        assert!(History::load(Path::new("/nonexistent/katsu-history.json")).is_empty());
    }
}
