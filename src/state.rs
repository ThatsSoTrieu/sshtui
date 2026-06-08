//! Lightweight metadata sshtui keeps alongside (not inside) `~/.ssh/config`:
//! last-used timestamps and favourites, stored at `~/.config/sshtui/state.toml`.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// How the Hosts list is ordered (favourites are always pinned on top first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortMode {
    /// Alphabetical by alias.
    #[default]
    Alias,
    /// By HostName/IP (numeric when both are IP addresses).
    Host,
}

impl SortMode {
    /// The next mode in the cycle.
    pub fn next(self) -> Self {
        match self {
            SortMode::Alias => SortMode::Host,
            SortMode::Host => SortMode::Alias,
        }
    }

    /// Short label for the UI.
    pub fn label(self) -> &'static str {
        match self {
            SortMode::Alias => "alias",
            SortMode::Host => "host/ip",
        }
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct State {
    /// alias -> unix seconds of last successful connect.
    #[serde(default)]
    pub last_used: HashMap<String, u64>,
    /// favourite aliases (sorted to the top of the host list).
    #[serde(default)]
    pub favorites: Vec<String>,
    /// Current host-list sort order.
    #[serde(default)]
    pub sort: SortMode,
}

impl State {
    fn path() -> PathBuf {
        if let Ok(p) = std::env::var("SSHTUI_STATE") {
            return PathBuf::from(p);
        }
        let mut p = dirs::config_dir().unwrap_or_else(|| {
            let mut h = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
            h.push(".config");
            h
        });
        p.push("sshtui");
        p.push("state.toml");
        p
    }

    /// Load state, returning defaults on any error (missing file, parse error).
    pub fn load() -> Self {
        let path = Self::path();
        match fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Persist state. Errors are swallowed: metadata is best-effort and must
    /// never block a connection.
    pub fn save(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(text) = toml::to_string_pretty(self) {
            let _ = fs::write(&path, text);
        }
    }

    /// Stamp `alias` as used now and persist.
    pub fn mark_used(&mut self, alias: &str) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.last_used.insert(alias.to_string(), now);
        self.save();
    }

    pub fn last_used(&self, alias: &str) -> Option<u64> {
        self.last_used.get(alias).copied()
    }

    pub fn is_favorite(&self, alias: &str) -> bool {
        self.favorites.iter().any(|a| a == alias)
    }

    pub fn toggle_favorite(&mut self, alias: &str) {
        if let Some(pos) = self.favorites.iter().position(|a| a == alias) {
            self.favorites.remove(pos);
        } else {
            self.favorites.push(alias.to_string());
        }
        self.save();
    }
}

/// Format a unix timestamp as a short relative age (e.g. `3d`, `2h`, `now`).
pub fn relative_age(secs: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(secs);
    let delta = now.saturating_sub(secs);
    match delta {
        0..=59 => "now".to_string(),
        60..=3599 => format!("{}m", delta / 60),
        3600..=86399 => format!("{}h", delta / 3600),
        86400..=2591999 => format!("{}d", delta / 86400),
        _ => format!("{}mo", delta / 2592000),
    }
}
