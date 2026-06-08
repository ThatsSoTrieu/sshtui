//! Running external commands that need the real terminal (ssh, ssh-copy-id,
//! ssh-keygen, ssh-add). The caller suspends the TUI first via the
//! [`crate::tui::TerminalGuard`], so here we just spawn the child with inherited
//! stdio and wait for it.

use std::io::{self, Write};
use std::process::Command;

/// Outcome of a handoff command.
pub struct HandoffResult {
    pub success: bool,
}

/// Run a command with inherited stdio (the child takes over the terminal) and
/// wait for it to finish. After it exits we print a short prompt and wait for
/// Enter so transient output (errors, "Connection closed") stays readable
/// before the TUI repaints.
pub fn run_interactive(program: &str, args: &[&str]) -> io::Result<HandoffResult> {
    let status = Command::new(program).args(args).status();

    let result = match status {
        Ok(s) => HandoffResult {
            success: s.success(),
        },
        Err(e) => {
            eprintln!("\nFailed to run `{program}`: {e}");
            HandoffResult { success: false }
        }
    };

    print!("\n[sshtui] press Enter to return…");
    let _ = io::stdout().flush();
    let mut buf = String::new();
    let _ = io::stdin().read_line(&mut buf);
    Ok(result)
}

/// Connect to a host by its config alias. Plain `ssh <alias>` so `~/.ssh/config`
/// fully drives identity, port, ProxyJump, etc.
pub fn ssh(alias: &str) -> io::Result<HandoffResult> {
    run_interactive("ssh", &[alias])
}

/// Install a public key on a host via `ssh-copy-id -i <pub> <alias>`.
pub fn copy_id(pub_key_path: &str, alias: &str) -> io::Result<HandoffResult> {
    run_interactive("ssh-copy-id", &["-i", pub_key_path, alias])
}
