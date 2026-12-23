//! User settings: search engine, homepage, ad-block toggles, and friends.
//! Persisted as JSON in the profile directory.

use crate::json::Value;
use std::path::Path;

/// Search engines offered by the omnibox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchEngine {
    Google,
    DuckDuckGo,
    Bing,
    Brave,
    Startpage,
    Ecosia,
    Qwant,
}

impl SearchEngine {
    pub const ALL: &[SearchEngine] = &[
        SearchEngine::Google,
        SearchEngine::DuckDuckGo,
        SearchEngine::Bing,
        SearchEngine::Brave,
        SearchEngine::Startpage,
        SearchEngine::Ecosia,
        SearchEngine::Qwant,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            SearchEngine::Google => "google",
            SearchEngine::DuckDuckGo => "duckduckgo",
            SearchEngine::Bing => "bing",
            SearchEngine::Brave => "brave",
            SearchEngine::Startpage => "startpage",
            SearchEngine::Ecosia => "ecosia",
            SearchEngine::Qwant => "qwant",
        }
    }

    pub fn from_name(name: &str) -> Option<SearchEngine> {
        Self::ALL
            .iter()
            .copied()
            .find(|e| e.name() == name.to_ascii_lowercase())
    }

    pub fn template(&self) -> &'static str {
        match self {
            SearchEngine::Google => "https://www.google.com/search?q={query}",
            SearchEngine::DuckDuckGo => "https://duckduckgo.com/?q={query}",
            SearchEngine::Bing => "https://www.bing.com/search?q={query}",
            SearchEngine::Brave => "https://search.brave.com/search?q={query}",
            SearchEngine::Startpage => "https://www.startpage.com/sp/search?query={query}",
            SearchEngine::Ecosia => "https://www.ecosia.org/search?q={query}",
            SearchEngine::Qwant => "https://www.qwant.com/?q={query}&t=web",
        }
    }

    /// Build a search URL, percent-encoding the query.
    pub fn build_query(&self, query: &str) -> String {
        self.template()
            .replace("{query}", &crate::url_util::percent_encode(query))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub search_engine: SearchEngine,
    pub homepage: String,
    pub dark_mode: bool,
    pub adblock_enabled: bool,
    pub strict_mode: bool,
    pub font_size: u32,
    pub download_dir: String,
    pub clear_on_exit: bool,
    pub data_saver: bool,
    pub incognito_default: bool,
    pub block_third_party_cookies: bool,
    /// If set, the GUI points the WebView at `katsu proxy` on this port.
    pub proxy_port: Option<u16>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            search_engine: SearchEngine::DuckDuckGo,
            homepage: "katsu://newtab".to_string(),
            dark_mode: true,
            adblock_enabled: true,
            strict_mode: false,
            font_size: 16,
            download_dir: String::new(),
            clear_on_exit: false,
            data_saver: false,
            incognito_default: false,
            block_third_party_cookies: true,
            proxy_port: None,
        }
    }
}

impl Settings {
    pub fn to_value(&self) -> Value {
        Value::object(vec![
            (
                "search_engine".into(),
                Value::string(self.search_engine.name()),
            ),
            ("homepage".into(), Value::string(&self.homepage)),
            ("dark_mode".into(), Value::bool_value(self.dark_mode)),
            (
                "adblock_enabled".into(),
                Value::bool_value(self.adblock_enabled),
            ),
            ("strict_mode".into(), Value::bool_value(self.strict_mode)),
            ("font_size".into(), Value::int(self.font_size as i64)),
            ("download_dir".into(), Value::string(&self.download_dir)),
            (
                "clear_on_exit".into(),
                Value::bool_value(self.clear_on_exit),
            ),
            ("data_saver".into(), Value::bool_value(self.data_saver)),
            (
                "incognito_default".into(),
                Value::bool_value(self.incognito_default),
            ),
            (
                "block_third_party_cookies".into(),
                Value::bool_value(self.block_third_party_cookies),
            ),
            (
                "proxy_port".into(),
                match self.proxy_port {
                    Some(port) => Value::int(port as i64),
                    None => Value::null(),
                },
            ),
        ])
    }

    fn from_value(value: &Value) -> Settings {
        let mut settings = Settings::default();
        if let Some(name) = value.get("search_engine").and_then(Value::as_str) {
            if let Some(engine) = SearchEngine::from_name(name) {
                settings.search_engine = engine;
            }
        }
        if let Some(s) = value.get("homepage").and_then(Value::as_str) {
            settings.homepage = s.to_string();
        }
        if let Some(b) = value.get("dark_mode").and_then(Value::as_bool) {
            settings.dark_mode = b;
        }
        if let Some(b) = value.get("adblock_enabled").and_then(Value::as_bool) {
            settings.adblock_enabled = b;
        }
        if let Some(b) = value.get("strict_mode").and_then(Value::as_bool) {
            settings.strict_mode = b;
        }
        if let Some(n) = value.get("font_size").and_then(Value::as_int) {
            settings.font_size = n.clamp(10, 28) as u32;
        }
        if let Some(s) = value.get("download_dir").and_then(Value::as_str) {
            settings.download_dir = s.to_string();
        }
        if let Some(b) = value.get("clear_on_exit").and_then(Value::as_bool) {
            settings.clear_on_exit = b;
        }
        if let Some(b) = value.get("data_saver").and_then(Value::as_bool) {
            settings.data_saver = b;
        }
        if let Some(b) = value.get("incognito_default").and_then(Value::as_bool) {
            settings.incognito_default = b;
        }
        if let Some(b) = value
            .get("block_third_party_cookies")
            .and_then(Value::as_bool)
        {
            settings.block_third_party_cookies = b;
        }
        if let Some(port) = value.get("proxy_port").and_then(Value::as_int) {
            if (1..=65535).contains(&port) {
                settings.proxy_port = Some(port as u16);
            }
        }
        settings
    }

    pub fn load(path: &Path) -> Settings {
        match crate::json::load_file(path) {
            Ok(Some(value)) => Settings::from_value(&value),
            _ => Settings::default(),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::json::save_file(path, &self.to_value())
    }

    /// Set one setting from the CLI. Boolean values accept `true/false`,
    /// `on/off`, `yes/no`, and `1/0`. Returns an error message on bad input.
    pub fn set(&mut self, key: &str, raw: &str) -> Result<(), String> {
        match key {
            "search_engine" => {
                self.search_engine = SearchEngine::from_name(raw)
                    .ok_or_else(|| format!("unknown search engine: {raw}"))?;
            }
            "homepage" => self.homepage = raw.to_string(),
            "dark_mode" => self.dark_mode = parse_bool(raw, key)?,
            "adblock" | "adblock_enabled" => self.adblock_enabled = parse_bool(raw, key)?,
            "strict_mode" => self.strict_mode = parse_bool(raw, key)?,
            "font_size" => {
                self.font_size = raw
                    .parse::<u32>()
                    .map_err(|_| format!("font_size must be a number, got: {raw}"))?
                    .clamp(10, 28);
            }
            "download_dir" => self.download_dir = raw.to_string(),
            "clear_on_exit" => self.clear_on_exit = parse_bool(raw, key)?,
            "data_saver" => self.data_saver = parse_bool(raw, key)?,
            "incognito_default" => self.incognito_default = parse_bool(raw, key)?,
            "block_third_party_cookies" => self.block_third_party_cookies = parse_bool(raw, key)?,
            "proxy_port" => {
                self.proxy_port =
                    if raw.eq_ignore_ascii_case("none") || raw.is_empty() {
                        None
                    } else {
                        Some(raw.parse::<u16>().map_err(|_| {
                            format!("proxy_port must be 1-65535 or `none`, got: {raw}")
                        })?)
                    };
            }
            _ => return Err(format!("unknown setting: {key}")),
        }
        Ok(())
    }
}

fn parse_bool(raw: &str, key: &str) -> Result<bool, String> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" => Ok(true),
        "false" | "off" | "no" | "0" => Ok(false),
        _ => Err(format!("{key} expects true/false, got: {raw}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_engine_builds_encoded_url() {
        assert_eq!(
            SearchEngine::DuckDuckGo.build_query("kucing lucu"),
            "https://duckduckgo.com/?q=kucing%20lucu"
        );
        assert!(SearchEngine::from_name("Brave").is_some());
        assert!(SearchEngine::from_name("nope").is_none());
    }

    #[test]
    fn set_and_save_round_trip() {
        let dir = std::env::temp_dir().join(format!("katsu-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        let mut settings = Settings::default();
        settings.set("search_engine", "bing").unwrap();
        settings.set("adblock", "off").unwrap();
        settings.set("font_size", "18").unwrap();
        settings.set("proxy_port", "8080").unwrap();
        settings.save(&path).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded.search_engine, SearchEngine::Bing);
        assert!(!loaded.adblock_enabled);
        assert_eq!(loaded.font_size, 18);
        assert_eq!(loaded.proxy_port, Some(8080));
        assert!(settings.set("bogus", "x").is_err());
        assert!(settings.set("dark_mode", "maybe").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
