//! SSH key discovery and lifecycle (list, fingerprint, generate, delete).

pub mod agent;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::ssh::connect::{self, HandoffResult};

/// Information about a single discovered keypair.
#[derive(Debug, Clone, Default)]
pub struct KeyInfo {
    /// Base filename of the private key (e.g. `id_ed25519`).
    pub name: String,
    /// Path to the private key.
    pub path: PathBuf,
    /// Path to the public key (`<path>.pub`).
    pub pub_path: PathBuf,
    /// Key type as reported by ssh-keygen (e.g. `ED25519`, `RSA`).
    pub kind: String,
    /// Bit size.
    pub bits: u32,
    /// `SHA256:…` fingerprint.
    pub fingerprint: String,
    /// Trailing comment on the public key.
    pub comment: String,
    /// Whether this key is currently loaded in the running ssh-agent.
    pub in_agent: bool,
    /// Host aliases whose `IdentityFile` points at this key.
    pub used_by: Vec<String>,
}

/// The directory keys live in (always `~/.ssh`).
pub fn ssh_dir() -> PathBuf {
    let mut p = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    p.push(".ssh");
    p
}

/// Discover keypairs in `~/.ssh` by scanning for `*.pub` files that have a
/// matching private key alongside them.
pub fn discover() -> Vec<KeyInfo> {
    let dir = ssh_dir();
    let mut keys = Vec::new();
    let entries = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return keys,
    };
    let loaded = agent::loaded_fingerprints();

    for entry in entries.flatten() {
        let pub_path = entry.path();
        if pub_path.extension().and_then(|e| e.to_str()) != Some("pub") {
            continue;
        }
        // Private key is the same path without the `.pub` suffix.
        let priv_path = pub_path.with_extension("");
        if !priv_path.exists() {
            continue;
        }
        let name = priv_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();

        let mut info = KeyInfo {
            name,
            path: priv_path,
            pub_path: pub_path.clone(),
            ..Default::default()
        };
        fill_fingerprint(&mut info);
        info.comment = read_pub_comment(&pub_path);
        info.in_agent = !info.fingerprint.is_empty() && loaded.contains(&info.fingerprint);
        keys.push(info);
    }

    keys.sort_by(|a, b| a.name.cmp(&b.name));
    keys
}

/// Run `ssh-keygen -lf <pub>` and parse `<bits> <fingerprint> <comment> (<type>)`.
fn fill_fingerprint(info: &mut KeyInfo) {
    let out = Command::new("ssh-keygen")
        .arg("-lf")
        .arg(&info.pub_path)
        .output();
    let Ok(out) = out else { return };
    if !out.status.success() {
        return;
    }
    let line = String::from_utf8_lossy(&out.stdout);
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    // Example: `256 SHA256:abc123… user@host (ED25519)`
    let mut parts = line.splitn(3, ' ');
    if let Some(bits) = parts.next() {
        info.bits = bits.trim().parse().unwrap_or(0);
    }
    if let Some(fp) = parts.next() {
        info.fingerprint = fp.trim().to_string();
    }
    if let Some(rest) = parts.next() {
        // Trailing `(TYPE)`; comment is whatever precedes it.
        if let Some(open) = rest.rfind('(') {
            if let Some(close) = rest[open..].find(')') {
                info.kind = rest[open + 1..open + close].to_string();
            }
        }
    }
}

/// Read the comment field from a public key file (`<type> <base64> <comment>`).
fn read_pub_comment(pub_path: &Path) -> String {
    let Ok(text) = fs::read_to_string(pub_path) else {
        return String::new();
    };
    let line = text.trim();
    let mut parts = line.splitn(3, char::is_whitespace);
    parts.nth(2).unwrap_or("").trim().to_string()
}

/// Key type choices offered by the generator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyType {
    Ed25519,
    Rsa4096,
    Ecdsa,
}

impl KeyType {
    pub fn label(self) -> &'static str {
        match self {
            KeyType::Ed25519 => "ed25519",
            KeyType::Rsa4096 => "rsa (4096)",
            KeyType::Ecdsa => "ecdsa",
        }
    }

    pub fn all() -> [KeyType; 3] {
        [KeyType::Ed25519, KeyType::Rsa4096, KeyType::Ecdsa]
    }

    /// Short token used in default key filenames (`id_<token>_<purpose>`).
    pub fn file_token(self) -> &'static str {
        match self {
            KeyType::Ed25519 => "ed25519",
            KeyType::Rsa4096 => "rsa",
            KeyType::Ecdsa => "ecdsa",
        }
    }

    fn keygen_args(self, comment: &str, path: &str) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();
        match self {
            KeyType::Ed25519 => args.extend(["-t".into(), "ed25519".into()]),
            KeyType::Rsa4096 => {
                args.extend(["-t".into(), "rsa".into(), "-b".into(), "4096".into()])
            }
            KeyType::Ecdsa => args.extend(["-t".into(), "ecdsa".into()]),
        }
        if !comment.trim().is_empty() {
            args.extend(["-C".into(), comment.trim().to_string()]);
        }
        args.extend(["-f".into(), path.to_string()]);
        args
    }
}

/// Generate a new keypair by handing off to `ssh-keygen` interactively. Running
/// it interactively (rather than passing `-N`) keeps the passphrase off the
/// process command line and lets ssh-keygen do its own overwrite/passphrase
/// prompts. `path` may use `~`.
pub fn generate(kind: KeyType, comment: &str, path: &str) -> io::Result<HandoffResult> {
    let expanded = expand_tilde(path);
    let args = kind.keygen_args(comment, &expanded);
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    connect::run_interactive("ssh-keygen", &arg_refs)
}

/// Delete a keypair (private + public). Returns the paths removed.
pub fn delete(info: &KeyInfo) -> io::Result<()> {
    if info.path.exists() {
        fs::remove_file(&info.path)?;
    }
    if info.pub_path.exists() {
        fs::remove_file(&info.pub_path)?;
    }
    Ok(())
}

/// Replace a leading home-directory prefix with `~` for portable config values.
pub fn tildify(path: &str) -> String {
    if let Some(home) = dirs::home_dir() {
        let home = home.to_string_lossy();
        if let Some(rest) = path.strip_prefix(home.as_ref()) {
            let rest = rest.trim_start_matches('/');
            return if rest.is_empty() {
                "~".to_string()
            } else {
                format!("~/{rest}")
            };
        }
    }
    path.to_string()
}

/// Expand a leading `~` to the home directory.
pub fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest).to_string_lossy().into_owned();
        }
    } else if path == "~" {
        if let Some(home) = dirs::home_dir() {
            return home.to_string_lossy().into_owned();
        }
    }
    path.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keygen_args_ed25519() {
        let args = KeyType::Ed25519.keygen_args("me@host", "/tmp/k");
        assert_eq!(args, vec!["-t", "ed25519", "-C", "me@host", "-f", "/tmp/k"]);
    }

    #[test]
    fn keygen_args_rsa_has_bits() {
        let args = KeyType::Rsa4096.keygen_args("", "/tmp/k");
        assert_eq!(args, vec!["-t", "rsa", "-b", "4096", "-f", "/tmp/k"]);
    }
}
