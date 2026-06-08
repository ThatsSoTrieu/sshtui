//! sshtui — a focused TUI for connecting to SSH hosts and managing SSH keys.

mod app;
mod keys;
mod ssh;
mod state;
mod tui;
mod ui;

use std::io;

use crossterm::event::{self, Event};

use app::{App, PendingAction};

fn main() -> io::Result<()> {
    // Handle --help / --version without touching the terminal.
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return Ok(());
            }
            "-V" | "--version" => {
                println!("sshtui {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "-l" | "--list" => {
                list_hosts();
                return Ok(());
            }
            _ => {}
        }
    }

    let mut app = App::new(ssh::config_path());
    let mut terminal = tui::init()?;
    let result = run(&mut terminal, &mut app);
    tui::restore()?;
    result
}

fn run(terminal: &mut tui::Tui, app: &mut App) -> io::Result<()> {
    while !app.should_quit {
        terminal.draw(|f| ui::draw(f, app))?;

        if let Event::Key(key) = event::read()? {
            if key.kind == event::KeyEventKind::Press {
                app.on_key(key);
            }
        }

        // Anything that needs the real terminal runs with the TUI suspended.
        if let Some(action) = app.pending.take() {
            tui::with_suspended(terminal, || dispatch(action, app))?;
        }
    }
    Ok(())
}

/// Run a pending action against the bare terminal, then refresh state.
fn dispatch(action: PendingAction, app: &mut App) {
    match action {
        PendingAction::Connect(alias) => {
            let _ = ssh::connect::ssh(&alias);
            app.state.mark_used(&alias);
            app.reload_hosts();
            app.status = format!("Returned from '{alias}'");
        }
        PendingAction::CopyId { pub_path, alias } => {
            match ssh::connect::copy_id(&pub_path, &alias) {
                Ok(r) if r.success => app.status = format!("Installed key on '{alias}'"),
                _ => app.status = format!("ssh-copy-id to '{alias}' did not complete"),
            }
        }
        PendingAction::GenerateKey {
            kind,
            comment,
            path,
        } => match keys::generate(kind, &comment, &path) {
            Ok(r) if r.success => {
                app.reload_keys();
                app.select_key_by_path(&path);
                app.show_key_next_steps(&path);
                app.status = format!("Generated {path}");
            }
            _ => {
                app.reload_keys();
                app.status = "Key generation cancelled".into();
            }
        },
        PendingAction::AgentAdd(path) => {
            let _ = keys::agent::add(&path);
            app.reload_keys();
            app.status = "Updated agent".into();
        }
    }
}

/// Print host aliases from the config (non-interactive; handy for scripting and
/// as a quick sanity check that parsing works against the real config).
fn list_hosts() {
    let app = App::new(ssh::config_path());
    for host in &app.hosts {
        if host.hostname.is_empty() {
            println!("{}", host.alias);
        } else {
            println!("{}\t{}", host.alias, host.hostname);
        }
    }
}

fn print_help() {
    println!(
        "sshtui {} — connect to SSH hosts and manage SSH keys\n\n\
         USAGE:\n    sshtui            launch the TUI\n    sshtui --list     print host aliases and exit\n    sshtui --version\n    sshtui --help\n\n\
         ENV:\n    SSHTUI_CONFIG     path to ssh config (default ~/.ssh/config)\n    \
         SSHTUI_STATE      path to state file (default ~/.config/sshtui/state.toml)\n\n\
         Inside the app press ? for the keybinding reference.",
        env!("CARGO_PKG_VERSION")
    );
}
