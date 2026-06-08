//! Thin wrappers over `ssh-add` for ssh-agent interaction.

use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::process::Command;

use crate::ssh::connect::{self, HandoffResult};

/// Fingerprints (`SHA256:…`) of keys currently loaded in the agent. Empty if no
/// agent is running or none are loaded.
pub fn loaded_fingerprints() -> HashSet<String> {
    let mut set = HashSet::new();
    let out = Command::new("ssh-add").arg("-l").output();
    let Ok(out) = out else { return set };
    // `ssh-add -l` exits 1 when the agent has no identities, 2 when it can't
    // contact an agent. Either way stdout is empty and we return an empty set.
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        // Format: `<bits> SHA256:<fp> <comment> (<type>)`
        if let Some(fp) = line.split_whitespace().nth(1) {
            if fp.starts_with("SHA256:") || fp.starts_with("MD5:") {
                set.insert(fp.to_string());
            }
        }
    }
    set
}

/// Whether an ssh-agent appears reachable (exit status 0 or 1, not 2). Uses
/// `output()` so ssh-add's "Could not open a connection…" stderr never leaks
/// onto the TUI.
pub fn agent_available() -> bool {
    match Command::new("ssh-add").arg("-l").output() {
        Ok(out) => out.status.code() != Some(2),
        Err(_) => false,
    }
}

/// Add a key to the agent. Runs interactively because the key may be
/// passphrase-protected and ssh-add must prompt for it.
pub fn add(key_path: &Path) -> io::Result<HandoffResult> {
    let path = key_path.to_string_lossy();
    connect::run_interactive("ssh-add", &[path.as_ref()])
}

/// Remove a key from the agent (no prompt, so no handoff needed). Returns true
/// on success.
pub fn remove(key_path: &Path) -> bool {
    Command::new("ssh-add")
        .arg("-d")
        .arg(key_path)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
