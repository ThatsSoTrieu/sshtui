//! SSH host config handling and connection handoff.

pub mod config;
pub mod connect;

use std::path::PathBuf;

/// Resolve the ssh config path, honouring the `SSHTUI_CONFIG` override (used by
/// tests and for safe experimentation against a throwaway file).
pub fn config_path() -> PathBuf {
    if let Ok(p) = std::env::var("SSHTUI_CONFIG") {
        return PathBuf::from(p);
    }
    let mut p = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    p.push(".ssh");
    p.push("config");
    p
}
