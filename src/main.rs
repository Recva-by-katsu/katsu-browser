//! Katsu Browser command-line entry point.
//!
//! With `--features gui`, running `katsu` with no arguments opens the
//! native window. Everything else is a CLI that drives the same engine:
//!
//! * `katsu proxy` — run the filtering HTTP proxy (ad-blocking at the
//!   network layer).
//! * `katsu check <url>` — explain whether a URL would be blocked.
//! * `katsu rules` — manage user filter rules.
//! * `katsu history` / `katsu bookmarks` / `katsu settings` — profile data.
//! * `katsu tools` — base64, SHA-256, JSON, password, reader, word count.

use katsu::adblock::{FilterEngine, ResourceType};
use katsu::bookmarks::Bookmarks;
use katsu::history::History;
use katsu::pages::escape_html;
use katsu::profile::{data_file, profile_dir, user_rules_file};
use katsu::proxy::{FilteringProxy, ProxyConfig};
use katsu::settings::Settings;
use katsu::tools;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("katsu: {message}");
            ExitCode::from(2)
        }
    }
}

#[cfg(feature = "gui")]
fn run(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        katsu::gui::run().map_err(|e| format!("GUI error: {e}"))?;
        return Ok(());
    }
    run_cli(args)
}

#[cfg(not(feature = "gui"))]
fn run(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        print_help();
        return Ok(());
    }
    run_cli(args)
}

fn run_cli(args: &[String]) -> Result<(), String> {
    let Some(command) = args.first() else {
        print_help();
        return Ok(());
    };
    let rest = &args[1..];
    match command.as_str() {
        "version" | "--version" | "-V" => {
            println!(
                "Katsu Browser {}",
                option_env!("CARGO_PKG_VERSION").unwrap_or("0.1.0")
            );
            Ok(())
        }
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        "proxy" => cmd_proxy(rest),
        "check" => cmd_check(rest),
        "rules" => cmd_rules(rest),
        "history" => cmd_history(rest),
        "bookmarks" => cmd_bookmarks(rest),
        "settings" => cmd_settings(rest),
        "tools" => cmd_tools(rest),
        other => Err(format!(
            "unknown command: {other}\nRun `katsu help` for usage."
        )),
    }
}

fn print_help() {
    println!(
        "Katsu Browser {} — native Rust browser inspired by Via\n",
        option_env!("CARGO_PKG_VERSION").unwrap_or("0.1.0")
    );
    println!("Usage:");
    println!("  katsu                        Open the GUI (build with --features gui)");
    println!("  katsu proxy [--bind 127.0.0.1:8080] [--no-adblock]");
    println!("                               Run the filtering HTTP proxy");
    println!("  katsu check <url> [--type image|script|...] [--page <url>]");
    println!("                               Explain a blocking decision");
    println!("  katsu rules <list|stats|add|remove|enable|disable>");
    println!("  katsu history <list|search|clear> [query]");
    println!("  katsu bookmarks <list|add|remove|export|import> ...");
    println!("  katsu settings <show|set> [key value]");
    println!("  katsu tools <base64|sha256|json|password|wordcount|reader> ...");
    println!("  katsu version");
    println!(
        "\nProfile directory: {} (override with $KATSU_PROFILE)",
        profile_dir().display()
    );
}

fn load_engine() -> FilterEngine {
    let mut engine = FilterEngine::default_engine();
    let _ = engine.load_file(&user_rules_file());
    engine
}

fn save_settings(settings: &Settings) -> Result<(), String> {
    settings
        .save(&data_file("settings.json"))
        .map_err(|e| format!("cannot save settings: {e}"))
}

fn cmd_proxy(args: &[String]) -> Result<(), String> {
    let mut config = ProxyConfig::default();
    let mut adblock = true;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" => {
                let value = args.get(i + 1).ok_or("missing value for --bind")?;
                config.bind = value
                    .parse()
                    .map_err(|_| format!("invalid --bind address: {value}"))?;
                i += 2;
            }
            "--no-adblock" => {
                adblock = false;
                i += 1;
            }
            other => return Err(format!("unknown proxy option: {other}")),
        }
    }
    let mut engine = load_engine();
    engine.enabled = adblock;
    FilteringProxy::new(config, engine)
        .run()
        .map_err(|e| format!("proxy error: {e}"))
}

fn cmd_check(args: &[String]) -> Result<(), String> {
    let Some(url) = args.first() else {
        return Err("usage: katsu check <url> [--type <resource>] [--page <url>]".to_string());
    };
    let mut resource = ResourceType::MainFrame;
    let mut page_url: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--type" => {
                let value = args.get(i + 1).ok_or("missing value for --type")?;
                resource = ResourceType::from_token(&value.to_ascii_lowercase())
                    .ok_or_else(|| format!("unknown resource type: {value}"))?;
                i += 2;
            }
            "--page" => {
                page_url = Some(args.get(i + 1).cloned().ok_or("missing value for --page")?);
                i += 2;
            }
            other => return Err(format!("unknown check option: {other}")),
        }
    }
    let engine = load_engine();
    let decision = engine.check(url, resource, page_url.as_deref());
    if decision.blocked {
        println!("BLOCKED  {url}");
        println!("reason: {:?}", decision.reason);
        if let Some(rule) = decision.matched_rule {
            println!("rule:   {rule}");
        }
    } else {
        println!("ALLOWED  {url}");
        if let Some(rule) = decision.matched_rule {
            println!("exception: {rule}");
        }
    }
    Ok(())
}

fn cmd_rules(args: &[String]) -> Result<(), String> {
    let Some(sub) = args.first() else {
        return Err("usage: katsu rules <list|stats|add|remove|enable|disable>".to_string());
    };
    match sub.as_str() {
        "list" => {
            let engine = load_engine();
            println!(
                "{} rules loaded ({} host domains)",
                engine.rule_count(),
                engine.domain_count()
            );
            if let Ok(text) = std::fs::read_to_string(user_rules_file()) {
                println!(
                    "\n--- user rules ({}) ---\n{text}",
                    user_rules_file().display()
                );
            } else {
                println!("No user rules file yet: {}", user_rules_file().display());
            }
            Ok(())
        }
        "stats" => {
            let engine = load_engine();
            println!("rules:          {}", engine.rule_count());
            println!("host domains:   {}", engine.domain_count());
            println!("adblock:        {}", engine.enabled);
            println!("strict mode:    {}", engine.strict);
            Ok(())
        }
        "add" => {
            let Some(rule) = args.get(1) else {
                return Err("usage: katsu rules add <domain-or-rule>".to_string());
            };
            let line = if rule.starts_with("||") || rule.starts_with('|') || rule.starts_with("@@")
            {
                rule.clone()
            } else if rule.contains('.') {
                format!("0.0.0.0 {rule}")
            } else {
                return Err(format!("not a domain or rule: {rule}"));
            };
            let mut engine = FilterEngine::new();
            if !engine.add_rule_line(&line) {
                return Err(format!("could not parse rule: {rule}"));
            }
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(user_rules_file())
                .map_err(|e| format!("cannot open user rules: {e}"))?;
            use std::io::Write;
            writeln!(file, "{line}").map_err(|e| format!("cannot write rule: {e}"))?;
            println!("Added rule: {line}");
            Ok(())
        }
        "remove" => {
            let Some(domain) = args.get(1) else {
                return Err("usage: katsu rules remove <domain>".to_string());
            };
            let text = std::fs::read_to_string(user_rules_file()).map_err(|_| {
                format!(
                    "no user rules file to edit: {}",
                    user_rules_file().display()
                )
            })?;
            let mut kept = Vec::new();
            let mut removed = 0;
            for line in text.lines() {
                if line.contains(domain) {
                    removed += 1;
                } else {
                    kept.push(line);
                }
            }
            if removed == 0 {
                return Err(format!("no user rule mentions {domain}"));
            }
            std::fs::write(user_rules_file(), kept.join("\n") + "\n")
                .map_err(|e| format!("cannot write user rules: {e}"))?;
            println!("Removed {removed} rule(s) mentioning {domain}");
            Ok(())
        }
        "enable" | "disable" => {
            let mut settings = Settings::load(&data_file("settings.json"));
            settings.adblock_enabled = sub == "enable";
            save_settings(&settings)?;
            println!(
                "Ad-blocker {}",
                if sub == "enable" {
                    "enabled"
                } else {
                    "disabled"
                }
            );
            Ok(())
        }
        other => Err(format!("unknown rules subcommand: {other}")),
    }
}

fn cmd_history(args: &[String]) -> Result<(), String> {
    let path = data_file("history.json");
    let mut history = History::load(&path);
    match args.first().map(String::as_str) {
        None | Some("list") => {
            let limit = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(20);
            for entry in history.recent(limit) {
                println!("{:<22} {:<48} {}", entry.visits, entry.url, entry.title);
            }
            Ok(())
        }
        Some("search") => {
            let query = args.get(1).ok_or("usage: katsu history search <query>")?;
            for entry in history.search(query) {
                println!("{:<22} {:<48} {}", entry.visits, entry.url, entry.title);
            }
            Ok(())
        }
        Some("clear") => {
            history.clear();
            history
                .save(&path)
                .map_err(|e| format!("cannot save history: {e}"))?;
            println!("History cleared.");
            Ok(())
        }
        Some(other) => Err(format!("unknown history subcommand: {other}")),
    }
}

fn cmd_bookmarks(args: &[String]) -> Result<(), String> {
    let path = data_file("bookmarks.json");
    let mut bookmarks = Bookmarks::load(&path);
    match args.first().map(String::as_str) {
        None | Some("list") => {
            for node in bookmarks.all_items() {
                if let katsu::bookmarks::BookmarkNode::Item { title, url, .. } = node {
                    println!("{title:<40} {url}");
                }
            }
            Ok(())
        }
        Some("add") => {
            let url = args
                .get(1)
                .ok_or("usage: katsu bookmarks add <url> [title]")?;
            let title = args.get(2).cloned().unwrap_or_else(|| url.clone());
            bookmarks.add(title, url.clone(), None, katsu::history::now_unix());
            bookmarks
                .save(&path)
                .map_err(|e| format!("cannot save bookmarks: {e}"))?;
            println!("Bookmarked {url}");
            Ok(())
        }
        Some("remove") => {
            let url = args.get(1).ok_or("usage: katsu bookmarks remove <url>")?;
            if bookmarks.remove(url) {
                bookmarks
                    .save(&path)
                    .map_err(|e| format!("cannot save bookmarks: {e}"))?;
                println!("Removed {url}");
                Ok(())
            } else {
                Err(format!("bookmark not found: {url}"))
            }
        }
        Some("export") => {
            let out = args
                .get(1)
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("bookmarks.html"));
            std::fs::write(&out, bookmarks.export_html())
                .map_err(|e| format!("cannot write {}: {e}", out.display()))?;
            println!(
                "Exported {} bookmark(s) to {}",
                bookmarks.len(),
                out.display()
            );
            Ok(())
        }
        Some("import") => {
            let file = args
                .get(1)
                .ok_or("usage: katsu bookmarks import <file.html>")?;
            let text =
                std::fs::read_to_string(file).map_err(|e| format!("cannot read {file}: {e}"))?;
            let count = bookmarks.import_html(&text);
            bookmarks
                .save(&path)
                .map_err(|e| format!("cannot save bookmarks: {e}"))?;
            println!("Imported {count} bookmark(s) from {file}");
            Ok(())
        }
        Some(other) => Err(format!("unknown bookmarks subcommand: {other}")),
    }
}

fn cmd_settings(args: &[String]) -> Result<(), String> {
    let path = data_file("settings.json");
    let mut settings = Settings::load(&path);
    match args.first().map(String::as_str) {
        None | Some("show") => {
            println!(
                "search_engine:            {}",
                settings.search_engine.name()
            );
            println!("homepage:                 {}", settings.homepage);
            println!("dark_mode:                {}", settings.dark_mode);
            println!("adblock_enabled:          {}", settings.adblock_enabled);
            println!("strict_mode:              {}", settings.strict_mode);
            println!("font_size:                {}", settings.font_size);
            println!("download_dir:             {}", settings.download_dir);
            println!("clear_on_exit:            {}", settings.clear_on_exit);
            println!("data_saver:               {}", settings.data_saver);
            println!("incognito_default:        {}", settings.incognito_default);
            println!(
                "block_third_party_cookies: {}",
                settings.block_third_party_cookies
            );
            println!("proxy_port:               {:?}", settings.proxy_port);
            Ok(())
        }
        Some("set") => {
            let key = args
                .get(1)
                .ok_or("usage: katsu settings set <key> <value>")?;
            let value = args
                .get(2)
                .ok_or("usage: katsu settings set <key> <value>")?;
            settings.set(key, value)?;
            save_settings(&settings)?;
            println!("{key} = {value}");
            Ok(())
        }
        Some(other) => Err(format!("unknown settings subcommand: {other}")),
    }
}

fn cmd_tools(args: &[String]) -> Result<(), String> {
    let Some(sub) = args.first() else {
        return Err(
            "usage: katsu tools <base64|sha256|json|password|wordcount|reader> ...".to_string(),
        );
    };
    let rest = &args[1..];
    match sub.as_str() {
        "base64" => match rest.first().map(String::as_str) {
            Some("encode") => {
                let text = rest
                    .get(1)
                    .ok_or("usage: katsu tools base64 encode <text>")?;
                println!("{}", tools::base64_encode(text.as_bytes()));
                Ok(())
            }
            Some("decode") => {
                let text = rest
                    .get(1)
                    .ok_or("usage: katsu tools base64 decode <text>")?;
                let bytes = tools::base64_decode(text).map_err(|e| e.to_string())?;
                println!("{}", String::from_utf8_lossy(&bytes));
                Ok(())
            }
            _ => Err("usage: katsu tools base64 <encode|decode> <text>".to_string()),
        },
        "sha256" => {
            let text = rest.first().ok_or("usage: katsu tools sha256 <text>")?;
            println!("{}", tools::sha256_hex_str(text));
            Ok(())
        }
        "json" => {
            let text = rest.first().ok_or("usage: katsu tools json <text>")?;
            print!("{}", tools::json_pretty(text).map_err(|e| e.to_string())?);
            Ok(())
        }
        "password" => {
            let length = rest
                .first()
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(16);
            println!("{}", tools::generate_password(length, true));
            Ok(())
        }
        "wordcount" => {
            let text = rest.first().ok_or("usage: katsu tools wordcount <text>")?;
            let stats = tools::text_stats(text);
            println!(
                "words: {}  characters: {}  sentences: {}  reading time: ~{} min",
                stats.words, stats.characters, stats.sentences, stats.reading_minutes
            );
            Ok(())
        }
        "reader" => {
            let file = rest
                .first()
                .ok_or("usage: katsu tools reader <file.html>")?;
            let html =
                std::fs::read_to_string(file).map_err(|e| format!("cannot read {file}: {e}"))?;
            match tools::extract_reader(&html) {
                Some(article) => {
                    println!("# {}\n\n{}", article.title, article.text);
                    Ok(())
                }
                None => Err(format!("no readable article content found in {file}")),
            }
        }
        "url-encode" => {
            let text = rest.first().ok_or("usage: katsu tools url-encode <text>")?;
            println!("{}", katsu::url_util::percent_encode(text));
            Ok(())
        }
        "url-decode" => {
            let text = rest.first().ok_or("usage: katsu tools url-decode <text>")?;
            println!("{}", katsu::url_util::percent_decode(text));
            Ok(())
        }
        other => Err(format!("unknown tools subcommand: {other}")),
    }
}

// Keep the escape helper referenced even when only the CLI is built.
#[allow(dead_code)]
fn _unused_escape_check() -> String {
    escape_html("<katsu>")
}
