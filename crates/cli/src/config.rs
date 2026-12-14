//! CLI settings: environment variables first, then the config file.
//!
//! The config file is a dotenv file at `$ENVPASTE_CONFIG`, or `~/.config/envpaste/env`
//! (`%APPDATA%\envpaste\env` on Windows), holding the same `ENVPASTE_*` names.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::dotenv;

#[derive(Debug, Clone)]
pub struct Settings {
    /// Server base URL for API calls.
    pub url: Option<String>,
    /// Agent token for creating requests.
    pub token: Option<String>,
    /// Webhook that gets the fill link.
    pub notify: Option<String>,
    pub notify_format: Option<String>,
    pub state_dir: PathBuf,
    pub config_path: PathBuf,
}

pub fn load() -> Settings {
    load_from(|k| std::env::var(k).ok())
}

pub fn load_from(get: impl Fn(&str) -> Option<String>) -> Settings {
    let env = |k: &str| get(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let config_path =
        env("ENVPASTE_CONFIG").map(PathBuf::from).unwrap_or_else(|| base_dir(&env, Kind::Config).join("env"));
    let file: HashMap<String, String> =
        std::fs::read_to_string(&config_path).map(|t| dotenv::parse(&t).into_iter().collect()).unwrap_or_default();
    let pick = |k: &str| env(k).or_else(|| file.get(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()));
    Settings {
        url: pick("ENVPASTE_URL").map(|u| u.trim_end_matches('/').to_string()),
        token: pick("ENVPASTE_TOKEN"),
        notify: pick("ENVPASTE_NOTIFY"),
        notify_format: pick("ENVPASTE_NOTIFY_FORMAT"),
        state_dir: pick("ENVPASTE_STATE_DIR").map(PathBuf::from).unwrap_or_else(|| base_dir(&env, Kind::State)),
        config_path,
    }
}

enum Kind {
    Config,
    State,
}

fn base_dir(env: &impl Fn(&str) -> Option<String>, kind: Kind) -> PathBuf {
    let home = || env("HOME").or_else(|| env("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let dir = match kind {
        Kind::Config => env("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| env("APPDATA").map(PathBuf::from)),
        Kind::State => env("XDG_STATE_HOME").map(PathBuf::from).or_else(|| env("LOCALAPPDATA").map(PathBuf::from)),
    };
    let dir = dir.unwrap_or_else(|| match kind {
        Kind::Config => home().join(".config"),
        Kind::State => home().join(".local").join("state"),
    });
    dir.join("envpaste")
}

impl Settings {
    pub fn url(&self) -> crate::Result<&str> {
        self.url.as_deref().ok_or_else(|| {
            crate::Failure::usage(format!(
                "no server: set ENVPASTE_URL, or put ENVPASTE_URL=https://... in {}",
                self.config_path.display()
            ))
        })
    }

    pub fn token(&self) -> crate::Result<&str> {
        self.token.as_deref().ok_or_else(|| {
            crate::Failure::usage(format!(
                "no agent token: set ENVPASTE_TOKEN, or put ENVPASTE_TOKEN=... in {}",
                self.config_path.display()
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_wins_over_file_and_defaults_follow_xdg() {
        let d = crate::files::temp_dir("config");
        let cfg = d.join("env");
        std::fs::write(&cfg, "ENVPASTE_URL=https://file.example/\nENVPASTE_TOKEN=file-token\n").unwrap();
        let vars: HashMap<&str, String> = HashMap::from([
            ("ENVPASTE_CONFIG", cfg.display().to_string()),
            ("ENVPASTE_TOKEN", "env-token".to_string()),
            ("HOME", "/home/u".to_string()),
        ]);
        let s = load_from(|k| vars.get(k).cloned());
        assert_eq!(s.url.as_deref(), Some("https://file.example"));
        assert_eq!(s.token.as_deref(), Some("env-token"));
        assert_eq!(s.state_dir, PathBuf::from("/home/u/.local/state/envpaste"));
        std::fs::remove_dir_all(d).unwrap();

        let vars: HashMap<&str, String> = HashMap::from([("HOME", "/h".into()), ("XDG_CONFIG_HOME", "/x".into())]);
        let s = load_from(|k| vars.get(k).cloned());
        assert_eq!(s.config_path, PathBuf::from("/x/envpaste/env"));
        assert!(s.url.is_none() && s.url().is_err());
    }
}
