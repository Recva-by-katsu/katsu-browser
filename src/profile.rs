//! Profile directory resolution: where Katsu keeps its data.
//!
//! Priority: `$KATSU_PROFILE`, then `$XDG_CONFIG_HOME/katsu` (or
//! `~/.config/katsu`), falling back to `./.katsu` in the current directory
//! when no home directory can be determined. This keeps the browser fully
//! usable in containers and CI without a `$HOME`.

use std::path::PathBuf;

pub fn profile_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("KATSU_PROFILE") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("katsu");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join(".config").join("katsu");
        }
    }
    PathBuf::from(".katsu")
}

pub fn data_file(name: &str) -> PathBuf {
    profile_dir().join(name)
}

pub fn user_rules_file() -> PathBuf {
    profile_dir().join("rules.txt")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_override_wins() {
        std::env::set_var("KATSU_PROFILE", "/tmp/katsu-test-profile");
        assert_eq!(profile_dir(), PathBuf::from("/tmp/katsu-test-profile"));
        std::env::remove_var("KATSU_PROFILE");
    }
}
