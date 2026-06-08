//! Application state, view model, and input handling.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use fuzzy_matcher::skim::SkimMatcherV2;
use fuzzy_matcher::FuzzyMatcher;

use crate::keys::{self, KeyInfo, KeyType};
use crate::ssh::config::{HostBlock, SshConfig};
use crate::state::{SortMode, State};

/// Top-level / modal view currently shown.
pub enum View {
    Hosts,
    Keys,
    HostForm(HostForm),
    KeyGen(KeyGenForm),
    Confirm(Confirm),
    Picker(Picker),
    Help,
    /// A dismissible informational panel (e.g. post-keygen next steps).
    Info(InfoModal),
}

/// A simple titled, dismissible message panel.
pub struct InfoModal {
    pub title: String,
    pub lines: Vec<String>,
}

/// A side-effect the UI cannot perform while the alternate screen is active.
/// The main loop drains this, suspends the TUI, runs it, then resumes.
pub enum PendingAction {
    Connect(String),
    CopyId {
        pub_path: String,
        alias: String,
    },
    GenerateKey {
        kind: KeyType,
        comment: String,
        path: String,
    },
    AgentAdd(PathBuf),
}

/// A derived, display-ready host row.
#[derive(Clone)]
pub struct HostRow {
    pub alias: String,
    pub hostname: String,
    pub user: String,
    pub identity: String,
    pub proxy: String,
    pub last_used: Option<u64>,
    pub favorite: bool,
}

pub struct App {
    pub config_path: PathBuf,
    pub config: SshConfig,
    pub state: State,
    pub hosts: Vec<HostRow>,
    pub keys: Vec<KeyInfo>,
    pub view: View,
    pub host_sel: usize,
    pub key_sel: usize,
    pub filter: String,
    pub filtering: bool,
    pub status: String,
    pub should_quit: bool,
    pub pending: Option<PendingAction>,
    /// A host form set aside while a sub-picker (e.g. IdentityFile) is open.
    pub parked_form: Option<HostForm>,
}

impl App {
    pub fn new(config_path: PathBuf) -> Self {
        let config = SshConfig::load(&config_path).unwrap_or_default();
        let state = State::load();
        let mut app = App {
            config_path,
            config,
            state,
            hosts: Vec::new(),
            keys: Vec::new(),
            view: View::Hosts,
            host_sel: 0,
            key_sel: 0,
            filter: String::new(),
            filtering: false,
            status: String::new(),
            should_quit: false,
            pending: None,
            parked_form: None,
        };
        app.reload_hosts();
        app.reload_keys();
        app
    }

    // ---- model refresh -------------------------------------------------

    pub fn reload_config(&mut self) {
        self.config = SshConfig::load(&self.config_path).unwrap_or_default();
        self.reload_hosts();
    }

    pub fn reload_hosts(&mut self) {
        let mut rows: Vec<HostRow> = self
            .config
            .hosts()
            .filter(|h| !h.patterns.is_empty())
            // skip wildcard-only blocks like `Host *`
            .filter(|h| !h.alias().contains('*') && !h.alias().contains('?'))
            .map(|h| HostRow {
                alias: h.alias().to_string(),
                hostname: h.get("HostName").unwrap_or("").to_string(),
                user: h.get("User").unwrap_or("").to_string(),
                identity: h.get("IdentityFile").unwrap_or("").to_string(),
                proxy: h.get("ProxyJump").unwrap_or("").to_string(),
                last_used: self.state.last_used(h.alias()),
                favorite: self.state.is_favorite(h.alias()),
            })
            .collect();
        // Favourites pinned on top, then by the active sort mode. Alias is the
        // final tiebreak so order is always deterministic.
        let sort = self.state.sort;
        rows.sort_by(|a, b| {
            let primary = match sort {
                SortMode::Alias => std::cmp::Ordering::Equal,
                SortMode::Host => host_cmp(&a.hostname, &b.hostname),
            };
            b.favorite
                .cmp(&a.favorite)
                .then(primary)
                .then_with(|| a.alias.to_lowercase().cmp(&b.alias.to_lowercase()))
        });
        self.hosts = rows;
        self.clamp_selection();
    }

    pub fn reload_keys(&mut self) {
        self.keys = keys::discover();
        // Annotate which hosts use each key.
        for k in &mut self.keys {
            let expanded = keys::expand_tilde(&k.path.to_string_lossy());
            k.used_by = self
                .config
                .hosts()
                .filter(|h| {
                    h.get("IdentityFile")
                        .map(|p| keys::expand_tilde(p) == expanded)
                        .unwrap_or(false)
                })
                .map(|h| h.alias().to_string())
                .collect();
        }
        if self.key_sel >= self.keys.len() {
            self.key_sel = self.keys.len().saturating_sub(1);
        }
    }

    fn clamp_selection(&mut self) {
        let n = self.filtered_hosts().len();
        if self.host_sel >= n {
            self.host_sel = n.saturating_sub(1);
        }
    }

    /// Select the key whose private path matches `path` (used after generating
    /// a key so it's highlighted when the next-steps panel is dismissed).
    pub fn select_key_by_path(&mut self, path: &str) {
        let target = keys::expand_tilde(path);
        if let Some(idx) = self
            .keys
            .iter()
            .position(|k| keys::expand_tilde(&k.path.to_string_lossy()) == target)
        {
            self.key_sel = idx;
        }
    }

    /// Show the post-generation next-steps panel for a key at `path`.
    pub fn show_key_next_steps(&mut self, path: &str) {
        let name = std::path::Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(path)
            .to_string();
        self.view = View::Info(InfoModal {
            title: " Key generated — next steps ".to_string(),
            lines: vec![
                format!("Created {name} (+ {name}.pub) in ~/.ssh."),
                String::new(),
                "The key does nothing until it's on the server and a host uses it:".to_string(),
                String::new(),
                "  1.  c       copy it to a server (ssh-copy-id; asks for the".to_string(),
                "              server password once if that's how you log in)".to_string(),
                "  2.  e       edit that host, Ctrl+K to set it as IdentityFile".to_string(),
                "  3.  Space   load it into ssh-agent (optional, for passphrases)".to_string(),
                "  4.  Enter   connect to the host — now key-based".to_string(),
                String::new(),
                "Press any key to dismiss.".to_string(),
            ],
        });
    }

    // ---- filtered views ------------------------------------------------

    pub fn filtered_hosts(&self) -> Vec<&HostRow> {
        if self.filter.is_empty() {
            return self.hosts.iter().collect();
        }
        let matcher = SkimMatcherV2::default();
        let mut scored: Vec<(i64, &HostRow)> = self
            .hosts
            .iter()
            .filter_map(|h| {
                let hay = format!("{} {} {}", h.alias, h.hostname, h.user);
                matcher.fuzzy_match(&hay, &self.filter).map(|s| (s, h))
            })
            .collect();
        scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
        scored.into_iter().map(|(_, h)| h).collect()
    }

    pub fn selected_host(&self) -> Option<&HostRow> {
        self.filtered_hosts().get(self.host_sel).copied()
    }

    pub fn selected_key(&self) -> Option<&KeyInfo> {
        self.keys.get(self.key_sel)
    }

    // ---- input ---------------------------------------------------------

    pub fn on_key(&mut self, key: KeyEvent) {
        // Filter input intercepts everything while active (hosts view only).
        if self.filtering {
            self.handle_filter_key(key);
            return;
        }
        match &mut self.view {
            View::Hosts => self.handle_hosts_key(key),
            View::Keys => self.handle_keys_key(key),
            View::HostForm(_) => self.handle_form_key(key),
            View::KeyGen(_) => self.handle_keygen_key(key),
            View::Confirm(_) => self.handle_confirm_key(key),
            View::Picker(_) => self.handle_picker_key(key),
            View::Help => {
                self.view = View::Hosts;
            }
            View::Info(_) => {
                self.view = View::Keys;
            }
        }
    }

    fn handle_filter_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.filter.clear();
                self.filtering = false;
            }
            KeyCode::Enter => self.filtering = false,
            KeyCode::Backspace => {
                self.filter.pop();
                self.host_sel = 0;
            }
            KeyCode::Char(c) => {
                self.filter.push(c);
                self.host_sel = 0;
            }
            _ => {}
        }
    }

    fn handle_hosts_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('?') => self.view = View::Help,
            KeyCode::Tab | KeyCode::Char('k') => self.view = View::Keys,
            KeyCode::Char('/') => self.filtering = true,
            KeyCode::Down | KeyCode::Char('j') => self.move_host(1),
            KeyCode::Up => self.move_host(-1),
            KeyCode::Enter => self.connect_selected(),
            KeyCode::Char('a') => self.view = View::HostForm(HostForm::new_blank()),
            KeyCode::Char('e') => self.edit_selected_host(),
            KeyCode::Char('d') => self.confirm_delete_host(),
            KeyCode::Char('c') => self.pick_key_for_host(),
            KeyCode::Char('f') => self.toggle_favorite(),
            KeyCode::Char('s') => self.cycle_sort(),
            KeyCode::Char('r') => {
                self.reload_config();
                self.reload_keys();
                self.status = "Reloaded".into();
            }
            _ => {}
        }
    }

    fn handle_keys_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('?') => self.view = View::Help,
            KeyCode::Tab | KeyCode::Esc => self.view = View::Hosts,
            KeyCode::Down | KeyCode::Char('j') => self.move_key(1),
            KeyCode::Up => self.move_key(-1),
            KeyCode::Char('g') => self.view = View::KeyGen(KeyGenForm::new()),
            KeyCode::Char('d') => self.confirm_delete_key(),
            KeyCode::Char('c') => self.pick_host_for_key(),
            KeyCode::Char(' ') => self.toggle_agent(),
            KeyCode::Char('r') => {
                self.reload_keys();
                self.status = "Reloaded keys".into();
            }
            _ => {}
        }
    }

    fn handle_form_key(&mut self, key: KeyEvent) {
        let View::HostForm(form) = &mut self.view else {
            return;
        };
        // Ctrl+K: pick the IdentityFile from discovered keys.
        if matches!(key.code, KeyCode::Char('k')) && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.pick_identity_for_form();
            return;
        }
        match key.code {
            KeyCode::Esc => self.view = View::Hosts,
            KeyCode::Tab | KeyCode::Down => form.field = (form.field + 1) % HostForm::FIELDS,
            KeyCode::BackTab | KeyCode::Up => {
                form.field = (form.field + HostForm::FIELDS - 1) % HostForm::FIELDS
            }
            KeyCode::Enter => {
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    || form.field == HostForm::FIELDS - 1
                {
                    self.save_form();
                } else {
                    form.field = (form.field + 1) % HostForm::FIELDS;
                }
            }
            KeyCode::Backspace => {
                form.current_mut().pop();
            }
            KeyCode::Char(c) => form.current_mut().push(c),
            _ => {}
        }
    }

    fn handle_keygen_key(&mut self, key: KeyEvent) {
        let View::KeyGen(form) = &mut self.view else {
            return;
        };
        match key.code {
            KeyCode::Esc => self.view = View::Keys,
            KeyCode::Tab | KeyCode::Down => form.field = (form.field + 1) % KeyGenForm::FIELDS,
            KeyCode::BackTab | KeyCode::Up => {
                form.field = (form.field + KeyGenForm::FIELDS - 1) % KeyGenForm::FIELDS
            }
            KeyCode::Left | KeyCode::Right if form.field == 0 => form.cycle_kind(),
            KeyCode::Char(' ') if form.field == 0 => form.cycle_kind(),
            KeyCode::Enter => self.submit_keygen(),
            KeyCode::Backspace if form.field != 0 => {
                form.current_mut().pop();
            }
            KeyCode::Char(c) if form.field != 0 => form.current_mut().push(c),
            _ => {}
        }
    }

    fn handle_confirm_key(&mut self, key: KeyEvent) {
        let View::Confirm(confirm) = &self.view else {
            return;
        };
        match key.code {
            KeyCode::Char('y') | KeyCode::Enter => {
                let action = confirm.action.clone();
                self.run_confirmed(action);
            }
            _ => {
                // any other key cancels
                self.view = if matches!(confirm.action, ConfirmAction::DeleteKey(_)) {
                    View::Keys
                } else {
                    View::Hosts
                };
            }
        }
    }

    fn handle_picker_key(&mut self, key: KeyEvent) {
        let View::Picker(picker) = &mut self.view else {
            return;
        };
        match key.code {
            KeyCode::Esc => {
                if matches!(picker.purpose, PickerPurpose::IdentityForForm) {
                    self.view = match self.parked_form.take() {
                        Some(form) => View::HostForm(form),
                        None => View::Hosts,
                    };
                } else {
                    self.view = picker.return_view();
                }
            }
            KeyCode::Down | KeyCode::Char('j') if picker.sel + 1 < picker.items.len() => {
                picker.sel += 1;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                picker.sel = picker.sel.saturating_sub(1);
            }
            KeyCode::Enter => self.confirm_picker(),
            _ => {}
        }
    }

    // ---- actions -------------------------------------------------------

    fn move_host(&mut self, delta: i32) {
        let n = self.filtered_hosts().len();
        if n == 0 {
            return;
        }
        let cur = self.host_sel as i32;
        self.host_sel = (cur + delta).clamp(0, n as i32 - 1) as usize;
    }

    fn move_key(&mut self, delta: i32) {
        let n = self.keys.len();
        if n == 0 {
            return;
        }
        let cur = self.key_sel as i32;
        self.key_sel = (cur + delta).clamp(0, n as i32 - 1) as usize;
    }

    fn connect_selected(&mut self) {
        if let Some(host) = self.selected_host() {
            self.pending = Some(PendingAction::Connect(host.alias.clone()));
        }
    }

    fn toggle_favorite(&mut self) {
        if let Some(host) = self.selected_host() {
            let alias = host.alias.clone();
            self.state.toggle_favorite(&alias);
            self.reload_hosts();
        }
    }

    fn cycle_sort(&mut self) {
        self.state.sort = self.state.sort.next();
        self.state.save();
        self.reload_hosts();
        self.status = format!("Sort: {}", self.state.sort.label());
    }

    fn edit_selected_host(&mut self) {
        if let Some(host) = self.selected_host() {
            if let Some(block) = self.config.hosts().find(|h| h.alias() == host.alias) {
                self.view = View::HostForm(HostForm::from_block(block));
            }
        }
    }

    fn confirm_delete_host(&mut self) {
        if let Some(host) = self.selected_host() {
            let alias = host.alias.clone();
            self.view = View::Confirm(Confirm {
                message: format!("Delete host '{alias}' from ssh config?"),
                action: ConfirmAction::DeleteHost(alias),
            });
        }
    }

    fn confirm_delete_key(&mut self) {
        if let Some(key) = self.selected_key() {
            let name = key.name.clone();
            self.view = View::Confirm(Confirm {
                message: format!("Delete keypair '{name}' (private + .pub)?"),
                action: ConfirmAction::DeleteKey(self.key_sel),
            });
        }
    }

    fn run_confirmed(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::DeleteHost(alias) => {
                self.config.remove_host(&alias);
                match self.config.save(&self.config_path) {
                    Ok(()) => self.status = format!("Deleted host '{alias}'"),
                    Err(e) => self.status = format!("Save failed: {e}"),
                }
                self.reload_config();
                self.view = View::Hosts;
            }
            ConfirmAction::DeleteKey(idx) => {
                if let Some(key) = self.keys.get(idx) {
                    // Remove from agent first (best effort), then delete files.
                    if key.in_agent {
                        crate::keys::agent::remove(&key.path);
                    }
                    match keys::delete(key) {
                        Ok(()) => self.status = format!("Deleted key '{}'", key.name),
                        Err(e) => self.status = format!("Delete failed: {e}"),
                    }
                }
                self.reload_keys();
                self.view = View::Keys;
            }
        }
    }

    fn save_form(&mut self) {
        let View::HostForm(form) = &self.view else {
            return;
        };
        let alias = form.alias.trim();
        if alias.is_empty() {
            self.status = "Alias is required".into();
            return;
        }
        let mut block = HostBlock {
            patterns: vec![alias.to_string()],
            ..Default::default()
        };
        block.set("HostName", &form.hostname);
        block.set("User", &form.user);
        block.set("Port", &form.port);
        block.set("IdentityFile", &form.identity);
        block.set("ProxyJump", &form.proxy);

        // If renaming, drop the old block.
        if let Some(old) = &form.editing_alias {
            if old != alias {
                self.config.remove_host(old);
            }
        }
        self.config.upsert_host(block);
        match self.config.save(&self.config_path) {
            Ok(()) => self.status = format!("Saved host '{alias}'"),
            Err(e) => self.status = format!("Save failed: {e}"),
        }
        self.reload_config();
        self.view = View::Hosts;
    }

    fn submit_keygen(&mut self) {
        let View::KeyGen(form) = &self.view else {
            return;
        };
        let name = form.filename.trim();
        if name.is_empty() {
            self.status = "Filename is required".into();
            return;
        }
        // Nudge: the field is pre-filled with `id_<type>_`; ask for a purpose
        // rather than generating a key literally named `id_ed25519_`.
        if name.ends_with('_') {
            self.status = "Add a purpose after the prefix (e.g. id_ed25519_pihole)".into();
            return;
        }
        // Bare names land in ~/.ssh; anything with a slash or ~ is taken as-is.
        let path = if name.contains('/') || name.starts_with('~') {
            name.to_string()
        } else {
            keys::ssh_dir().join(name).to_string_lossy().into_owned()
        };
        self.pending = Some(PendingAction::GenerateKey {
            kind: form.kind,
            comment: form.comment.trim().to_string(),
            path,
        });
        self.view = View::Keys;
    }

    fn toggle_agent(&mut self) {
        let Some(key) = self.selected_key() else {
            return;
        };
        if key.in_agent {
            let removed = crate::keys::agent::remove(&key.path);
            self.status = if removed {
                format!("Removed '{}' from agent", key.name)
            } else {
                "ssh-add -d failed".into()
            };
            self.reload_keys();
        } else {
            // Adding may prompt for a passphrase -> handoff.
            self.pending = Some(PendingAction::AgentAdd(key.path.clone()));
        }
    }

    fn pick_key_for_host(&mut self) {
        let Some(host) = self.selected_host() else {
            return;
        };
        if self.keys.is_empty() {
            self.status = "No keys found in ~/.ssh".into();
            return;
        }
        let items: Vec<String> = self
            .keys
            .iter()
            .map(|k| format!("{}  [{}]", k.name, k.kind))
            .collect();
        self.view = View::Picker(Picker {
            title: format!("Copy which key to '{}'?", host.alias),
            items,
            sel: 0,
            purpose: PickerPurpose::KeyForHost {
                alias: host.alias.clone(),
            },
        });
    }

    fn pick_identity_for_form(&mut self) {
        if self.keys.is_empty() {
            self.status = "No keys in ~/.ssh to pick from".into();
            return;
        }
        // Park the in-progress form while the picker is open.
        if let View::HostForm(form) = std::mem::replace(&mut self.view, View::Hosts) {
            self.parked_form = Some(form);
        } else {
            return;
        }
        let items: Vec<String> = self
            .keys
            .iter()
            .map(|k| format!("{}  [{}]", k.name, k.kind))
            .collect();
        self.view = View::Picker(Picker {
            title: "Pick IdentityFile".into(),
            items,
            sel: 0,
            purpose: PickerPurpose::IdentityForForm,
        });
    }

    fn pick_host_for_key(&mut self) {
        let Some(key) = self.selected_key() else {
            return;
        };
        if self.hosts.is_empty() {
            self.status = "No hosts in ssh config".into();
            return;
        }
        let pub_path = key.pub_path.to_string_lossy().into_owned();
        let items: Vec<String> = self.hosts.iter().map(|h| h.alias.clone()).collect();
        self.view = View::Picker(Picker {
            title: format!("Install '{}' on which host?", key.name),
            items,
            sel: 0,
            purpose: PickerPurpose::HostForKey { pub_path },
        });
    }

    fn confirm_picker(&mut self) {
        let View::Picker(picker) = &self.view else {
            return;
        };
        match &picker.purpose {
            PickerPurpose::KeyForHost { alias } => {
                if let Some(key) = self.keys.get(picker.sel) {
                    self.pending = Some(PendingAction::CopyId {
                        pub_path: key.pub_path.to_string_lossy().into_owned(),
                        alias: alias.clone(),
                    });
                }
                self.view = View::Hosts;
            }
            PickerPurpose::HostForKey { pub_path } => {
                if let Some(alias) = self.hosts.get(picker.sel).map(|h| h.alias.clone()) {
                    self.pending = Some(PendingAction::CopyId {
                        pub_path: pub_path.clone(),
                        alias,
                    });
                }
                self.view = View::Keys;
            }
            PickerPurpose::IdentityForForm => {
                let sel = picker.sel;
                let key_path = self.keys.get(sel).map(|k| k.path.clone());
                match (self.parked_form.take(), key_path) {
                    (Some(mut form), Some(path)) => {
                        form.identity = keys::tildify(&path.to_string_lossy());
                        form.field = 4; // IdentityFile field
                        self.view = View::HostForm(form);
                    }
                    _ => self.view = View::Hosts,
                }
            }
        }
    }
}

// ---- form / modal types ------------------------------------------------

pub struct HostForm {
    pub editing_alias: Option<String>,
    pub alias: String,
    pub hostname: String,
    pub user: String,
    pub port: String,
    pub identity: String,
    pub proxy: String,
    pub field: usize,
}

impl HostForm {
    pub const FIELDS: usize = 6;
    pub const LABELS: [&'static str; 6] = [
        "Alias",
        "HostName/IP",
        "User",
        "Port",
        "IdentityFile",
        "ProxyJump",
    ];

    fn new_blank() -> Self {
        HostForm {
            editing_alias: None,
            alias: String::new(),
            hostname: String::new(),
            user: String::new(),
            port: String::new(),
            identity: String::new(),
            proxy: String::new(),
            field: 0,
        }
    }

    fn from_block(block: &HostBlock) -> Self {
        HostForm {
            editing_alias: Some(block.alias().to_string()),
            alias: block.alias().to_string(),
            hostname: block.get("HostName").unwrap_or("").to_string(),
            user: block.get("User").unwrap_or("").to_string(),
            port: block.get("Port").unwrap_or("").to_string(),
            identity: block.get("IdentityFile").unwrap_or("").to_string(),
            proxy: block.get("ProxyJump").unwrap_or("").to_string(),
            field: 0,
        }
    }

    pub fn value(&self, idx: usize) -> &str {
        match idx {
            0 => &self.alias,
            1 => &self.hostname,
            2 => &self.user,
            3 => &self.port,
            4 => &self.identity,
            5 => &self.proxy,
            _ => "",
        }
    }

    fn current_mut(&mut self) -> &mut String {
        match self.field {
            0 => &mut self.alias,
            1 => &mut self.hostname,
            2 => &mut self.user,
            3 => &mut self.port,
            4 => &mut self.identity,
            _ => &mut self.proxy,
        }
    }
}

pub struct KeyGenForm {
    pub kind: KeyType,
    pub filename: String,
    pub comment: String,
    pub field: usize,
}

impl KeyGenForm {
    pub const FIELDS: usize = 3;
    pub const LABELS: [&'static str; 3] = ["Type", "Filename", "Comment"];

    fn new() -> Self {
        // A sensible default comment of user@host.
        let comment = default_comment();
        let kind = KeyType::Ed25519;
        KeyGenForm {
            kind,
            // Pre-fill the recommended prefix so the user only types the purpose,
            // e.g. `id_ed25519_` -> `id_ed25519_pihole`.
            filename: Self::prefix_for(kind),
            comment,
            // Start on the Filename field: type defaults to ed25519, so the
            // purpose is the thing you usually need to type.
            field: 1,
        }
    }

    /// The `id_<type>_` filename prefix for a key type.
    fn prefix_for(kind: KeyType) -> String {
        format!("id_{}_", kind.file_token())
    }

    fn cycle_kind(&mut self) {
        let all = KeyType::all();
        let idx = all.iter().position(|k| *k == self.kind).unwrap_or(0);
        let old_prefix = Self::prefix_for(self.kind);
        self.kind = all[(idx + 1) % all.len()];
        let new_prefix = Self::prefix_for(self.kind);
        // Swap the prefix in place, preserving whatever purpose was typed. Leave
        // a custom filename (one not using the recommended prefix) untouched.
        if let Some(purpose) = self.filename.strip_prefix(&old_prefix) {
            self.filename = format!("{new_prefix}{purpose}");
        } else if self.filename.is_empty() {
            self.filename = new_prefix;
        }
    }

    pub fn value(&self, idx: usize) -> String {
        match idx {
            0 => self.kind.label().to_string(),
            1 => self.filename.clone(),
            2 => self.comment.clone(),
            _ => String::new(),
        }
    }

    fn current_mut(&mut self) -> &mut String {
        match self.field {
            1 => &mut self.filename,
            _ => &mut self.comment,
        }
    }
}

fn default_comment() -> String {
    let user = std::env::var("USER").unwrap_or_default();
    let host = std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if user.is_empty() || host.is_empty() {
        String::new()
    } else {
        format!("{user}@{host}")
    }
}

/// Compare two HostName values: numerically when both parse as IP addresses
/// (so 10.0.0.2 sorts before 10.0.0.11), otherwise case-insensitive string order.
fn host_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::net::IpAddr;
    match (a.trim().parse::<IpAddr>(), b.trim().parse::<IpAddr>()) {
        (Ok(ia), Ok(ib)) => ia.cmp(&ib),
        _ => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

#[derive(Clone)]
pub enum ConfirmAction {
    DeleteHost(String),
    DeleteKey(usize),
}

pub struct Confirm {
    pub message: String,
    pub action: ConfirmAction,
}

impl Confirm {
    /// Whether this confirmation relates to the Keys view (for background draw).
    pub fn is_key(&self) -> bool {
        matches!(self.action, ConfirmAction::DeleteKey(_))
    }
}

pub struct Picker {
    pub title: String,
    pub items: Vec<String>,
    pub sel: usize,
    pub purpose: PickerPurpose,
}

impl Picker {
    fn return_view(&self) -> View {
        match self.purpose {
            PickerPurpose::KeyForHost { .. } => View::Hosts,
            PickerPurpose::HostForKey { .. } => View::Keys,
            // IdentityForForm cancellation is handled before this is called.
            PickerPurpose::IdentityForForm => View::Hosts,
        }
    }

    /// Whether the picker is shown over the Keys view (for background draw).
    pub fn over_keys(&self) -> bool {
        matches!(self.purpose, PickerPurpose::HostForKey { .. })
    }
}

pub enum PickerPurpose {
    KeyForHost {
        alias: String,
    },
    HostForKey {
        pub_path: String,
    },
    /// Choosing a key to fill the IdentityFile field of a parked host form.
    IdentityForForm,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEvent;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn test_app() -> App {
        // Point at fixtures so we never touch the real ~/.ssh or ~/.config.
        std::env::set_var("SSHTUI_CONFIG", "/tmp/sshtui_test_config");
        std::env::set_var("SSHTUI_STATE", "/tmp/sshtui_test_state.toml");
        App::new(crate::ssh::config_path())
    }

    fn render(app: &App) {
        let backend = TestBackend::new(100, 30);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| crate::ui::draw(f, app)).unwrap();
    }

    #[test]
    fn parses_fixture_hosts() {
        let app = test_app();
        let aliases: Vec<String> = app.hosts.iter().map(|h| h.alias.clone()).collect();
        assert!(aliases.contains(&"bastion".to_string()));
        assert!(aliases.contains(&"web1".to_string()));
    }

    /// Renders the hosts view to text and prints it. Run with:
    ///   cargo test dump_layout -- --ignored --nocapture
    #[test]
    #[ignore]
    fn dump_layout() {
        let app = test_app();
        let backend = TestBackend::new(78, 16);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();
        println!();
        for y in 0..buf.area.height {
            let mut line = String::new();
            for x in 0..buf.area.width {
                line.push_str(buf[(x, y)].symbol());
            }
            println!("{line}");
        }
    }

    #[test]
    #[ignore]
    fn dump_next_steps() {
        let mut app = test_app();
        app.show_key_next_steps("/home/u/.ssh/id_ed25519_pihole");
        let backend = TestBackend::new(80, 18);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();
        println!();
        for y in 0..buf.area.height {
            let mut line = String::new();
            for x in 0..buf.area.width {
                line.push_str(buf[(x, y)].symbol());
            }
            println!("{line}");
        }
    }

    #[test]
    #[ignore]
    fn dump_form() {
        let mut app = test_app();
        app.on_key(key('a'));
        for c in "myserver".chars() {
            app.on_key(key(c));
        }
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        for c in "10.0.0.99".chars() {
            app.on_key(key(c));
        }
        let backend = TestBackend::new(78, 16);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| crate::ui::draw(f, &app)).unwrap();
        let buf = terminal.backend().buffer();
        println!();
        for y in 0..buf.area.height {
            let mut line = String::new();
            for x in 0..buf.area.width {
                line.push_str(buf[(x, y)].symbol());
            }
            println!("|{line}|");
        }
    }

    #[test]
    fn renders_all_views_without_panic() {
        let mut app = test_app();
        render(&app); // hosts
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        render(&app); // keys
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)); // back to hosts
        app.on_key(key('a'));
        render(&app); // host form
        app.on_key(key('x'));
        app.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        app.on_key(key('?'));
        render(&app); // help
        app.on_key(key(' '));
        app.on_key(key('/'));
        app.on_key(key('w'));
        render(&app); // filtered
    }

    #[test]
    fn filter_narrows_hosts() {
        let mut app = test_app();
        app.on_key(key('/'));
        for c in "web".chars() {
            app.on_key(key(c));
        }
        let filtered = app.filtered_hosts();
        assert!(filtered.iter().any(|h| h.alias == "web1"));
        assert!(!filtered.iter().any(|h| h.alias == "bastion"));
    }

    #[test]
    fn cycle_sort_orders_by_host_ip_numerically() {
        // Fixture: bastion=bastion.example.com, web1=10.0.0.11. Add a numeric
        // check by relying on host_cmp directly for IP ordering.
        assert_eq!(host_cmp("10.0.0.2", "10.0.0.11"), std::cmp::Ordering::Less);
        assert_eq!(
            host_cmp("10.0.0.11", "10.0.0.2"),
            std::cmp::Ordering::Greater
        );

        let mut app = test_app();
        // Default sort is alias: bastion before web1.
        let first = app.hosts.first().map(|h| h.alias.clone());
        assert_eq!(first.as_deref(), Some("bastion"));
        // Cycle to host/ip sort and back.
        app.on_key(key('s'));
        assert_eq!(app.state.sort, SortMode::Host);
        app.on_key(key('s'));
        assert_eq!(app.state.sort, SortMode::Alias);
    }

    #[test]
    fn connect_enqueues_pending() {
        let mut app = test_app();
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(matches!(app.pending, Some(PendingAction::Connect(_))));
    }

    #[test]
    fn identity_picker_parks_and_restores_form() {
        let mut app = test_app();
        app.on_key(key('a')); // open form
        for c in "pickbox".chars() {
            app.on_key(key(c));
        }
        // Ctrl+K opens the identity picker (if any keys exist in ~/.ssh).
        app.on_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
        if app.keys.is_empty() {
            // No keys to pick from: form stays, nothing parked.
            assert!(matches!(app.view, View::HostForm(_)));
            return;
        }
        assert!(matches!(app.view, View::Picker(_)));
        assert!(app.parked_form.is_some());
        // Select the first key -> form restored with identity filled.
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        match &app.view {
            View::HostForm(form) => {
                assert_eq!(form.alias, "pickbox"); // preserved
                assert!(!form.identity.is_empty()); // filled
            }
            _ => panic!("expected form restored"),
        }
        assert!(app.parked_form.is_none());
    }

    #[test]
    fn add_host_form_writes_config_with_backup() {
        // Unique config path so this test doesn't race the shared fixture.
        let cfg = std::env::temp_dir().join("sshtui_addtest_config");
        std::fs::write(&cfg, "Host existing\n    HostName old.example\n").unwrap();
        std::env::set_var("SSHTUI_STATE", "/tmp/sshtui_test_state.toml");
        let mut app = App::new(cfg.clone());

        app.on_key(key('a')); // open form
        for c in "newbox".chars() {
            app.on_key(key(c));
        }
        app.on_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE)); // -> HostName
        for c in "1.2.3.4".chars() {
            app.on_key(key(c));
        }
        // Ctrl+Enter saves from any field.
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL));

        let written = std::fs::read_to_string(&cfg).unwrap();
        assert!(written.contains("Host newbox"), "got:\n{written}");
        assert!(written.contains("HostName 1.2.3.4"));
        assert!(written.contains("Host existing")); // untouched
                                                    // Backup of the pre-save contents exists.
        let bak = cfg.with_file_name("sshtui_addtest_config.bak");
        assert!(bak.exists());
        assert!(std::fs::read_to_string(&bak)
            .unwrap()
            .contains("old.example"));

        let _ = std::fs::remove_file(&cfg);
        let _ = std::fs::remove_file(&bak);
    }
}
