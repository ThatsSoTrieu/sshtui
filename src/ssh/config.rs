//! Comment- and layout-preserving model of `~/.ssh/config`.
//!
//! The file is modelled as an ordered list of [`ConfigItem`]s. Everything that
//! is not part of a `Host` block (top-of-file comments, blank lines, global
//! options, `Match` blocks) is kept verbatim as a [`ConfigItem::Raw`] line so a
//! round-trip of an unmodified file is byte-identical. `Host` blocks are parsed
//! into [`HostBlock`]s we can edit in place while keeping their leading comments.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// A single entry in the config file: either a parsed host block or a verbatim
/// line we leave untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigItem {
    Host(HostBlock),
    /// A line preserved exactly as-is (comments, blanks, globals, `Match`...).
    Raw(String),
}

/// A parsed `Host` block.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostBlock {
    /// Comment / blank lines that sit directly above the `Host` line and belong
    /// to it. Preserved verbatim (without trailing newline).
    pub leading: Vec<String>,
    /// The patterns on the `Host` line (usually a single alias).
    pub patterns: Vec<String>,
    /// Option lines as `(keyword, value)` in file order. Keyword casing is
    /// preserved as written.
    pub options: Vec<(String, String)>,
}

impl HostBlock {
    /// First pattern, treated as the primary alias.
    pub fn alias(&self) -> &str {
        self.patterns.first().map(|s| s.as_str()).unwrap_or("")
    }

    /// Case-insensitive lookup of the first matching option value.
    pub fn get(&self, keyword: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(keyword))
            .map(|(_, v)| v.as_str())
    }

    /// Set (or insert) an option, preserving position of an existing key. An
    /// empty value removes the option.
    pub fn set(&mut self, keyword: &str, value: &str) {
        let value = value.trim();
        if let Some(pos) = self
            .options
            .iter()
            .position(|(k, _)| k.eq_ignore_ascii_case(keyword))
        {
            if value.is_empty() {
                self.options.remove(pos);
            } else {
                self.options[pos].1 = value.to_string();
            }
        } else if !value.is_empty() {
            self.options.push((keyword.to_string(), value.to_string()));
        }
    }
}

/// The whole parsed config file.
#[derive(Debug, Clone, Default)]
pub struct SshConfig {
    pub items: Vec<ConfigItem>,
    /// Whether the source file ended with a trailing newline (so we can round
    /// trip exactly).
    trailing_newline: bool,
}

impl SshConfig {
    /// Parse a config file. A missing file yields an empty config.
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Parse config text into the model.
    pub fn parse(text: &str) -> Self {
        let trailing_newline = text.is_empty() || text.ends_with('\n');
        let mut items: Vec<ConfigItem> = Vec::new();
        // Comment/blank lines buffered as potential `leading` for the next host.
        let mut pending: Vec<String> = Vec::new();
        let mut current: Option<HostBlock> = None;

        for raw_line in text.lines() {
            let trimmed = raw_line.trim();
            let is_host = {
                let mut parts = trimmed.splitn(2, char::is_whitespace);
                matches!(parts.next(), Some(k) if k.eq_ignore_ascii_case("Host"))
                    && parts.next().is_some()
            };

            if is_host {
                // Close any open block first.
                if let Some(block) = current.take() {
                    items.push(ConfigItem::Host(block));
                }
                let value = trimmed
                    .split_once(char::is_whitespace)
                    .map(|x| x.1)
                    .unwrap_or("")
                    .trim();
                let patterns = value
                    .split_whitespace()
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                // Only the contiguous run of comment lines directly above the
                // `Host` line (no blank-line gap) belongs to this host. Anything
                // before that gap is emitted verbatim so unrelated top-of-file
                // comments survive a host deletion.
                let leading = take_leading(&mut pending);
                for line in pending.drain(..) {
                    items.push(ConfigItem::Raw(line));
                }
                current = Some(HostBlock {
                    leading,
                    patterns,
                    options: Vec::new(),
                });
                continue;
            }

            let is_blank_or_comment = trimmed.is_empty() || trimmed.starts_with('#');

            if let Some(block) = current.as_mut() {
                if is_blank_or_comment {
                    // A blank/comment line ends the run of options that clearly
                    // belong to this host: buffer it as pending so it can become
                    // the leading of the *next* host (or flush as Raw at the end).
                    // But to keep ordering correct, flush the block now and emit
                    // the buffered lines as Raw — this keeps comments anchored.
                    items.push(ConfigItem::Host(current.take().unwrap()));
                    pending.push(raw_line.to_string());
                } else if let Some((k, v)) = split_option(trimmed) {
                    block.options.push((k, v));
                } else {
                    // Unrecognisable line inside a block: keep verbatim by
                    // flushing the block and storing the line as Raw.
                    items.push(ConfigItem::Host(current.take().unwrap()));
                    items.push(ConfigItem::Raw(raw_line.to_string()));
                }
                continue;
            }

            // Not inside a host block.
            if is_blank_or_comment {
                pending.push(raw_line.to_string());
            } else {
                // Global option / Match line: flush buffered comments, keep raw.
                for line in pending.drain(..) {
                    items.push(ConfigItem::Raw(line));
                }
                items.push(ConfigItem::Raw(raw_line.to_string()));
            }
        }

        if let Some(block) = current.take() {
            items.push(ConfigItem::Host(block));
        }
        for line in pending.drain(..) {
            items.push(ConfigItem::Raw(line));
        }

        SshConfig {
            items,
            trailing_newline,
        }
    }

    /// Render the model back to text.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for item in &self.items {
            match item {
                ConfigItem::Raw(line) => {
                    out.push_str(line);
                    out.push('\n');
                }
                ConfigItem::Host(block) => {
                    for line in &block.leading {
                        out.push_str(line);
                        out.push('\n');
                    }
                    out.push_str("Host ");
                    out.push_str(&block.patterns.join(" "));
                    out.push('\n');
                    for (k, v) in &block.options {
                        out.push_str("    ");
                        out.push_str(k);
                        out.push(' ');
                        out.push_str(v);
                        out.push('\n');
                    }
                }
            }
        }
        if !self.trailing_newline && out.ends_with('\n') {
            out.pop();
        }
        out
    }

    /// Iterator over the host blocks in file order.
    pub fn hosts(&self) -> impl Iterator<Item = &HostBlock> {
        self.items.iter().filter_map(|i| match i {
            ConfigItem::Host(h) => Some(h),
            _ => None,
        })
    }

    /// Find the index in `items` of the host with the given primary alias.
    fn host_index(&self, alias: &str) -> Option<usize> {
        self.items.iter().position(|i| match i {
            ConfigItem::Host(h) => h.patterns.iter().any(|p| p == alias),
            _ => false,
        })
    }

    /// Insert a new host block or replace an existing one matching its alias.
    /// When replacing, the existing block's `leading` comments are preserved
    /// unless the incoming block supplies its own.
    pub fn upsert_host(&mut self, mut block: HostBlock) {
        if let Some(idx) = self.host_index(block.alias()) {
            if block.leading.is_empty() {
                if let ConfigItem::Host(existing) = &self.items[idx] {
                    block.leading = existing.leading.clone();
                }
            }
            self.items[idx] = ConfigItem::Host(block);
        } else {
            // Append with a separating blank line if the file isn't empty and
            // doesn't already end on one.
            if !self.items.is_empty()
                && !matches!(self.items.last(), Some(ConfigItem::Raw(l)) if l.trim().is_empty())
            {
                self.items.push(ConfigItem::Raw(String::new()));
            }
            self.items.push(ConfigItem::Host(block));
        }
    }

    /// Remove the host block with the given primary alias. Returns true if a
    /// block was removed.
    pub fn remove_host(&mut self, alias: &str) -> bool {
        if let Some(idx) = self.host_index(alias) {
            self.items.remove(idx);
            true
        } else {
            false
        }
    }

    /// Write the config back to `path`, backing up the previous contents to
    /// `<path>.bak` first. The file is written with mode 0600.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            set_dir_mode(parent);
        }
        if path.exists() {
            let backup: PathBuf = with_extension_suffix(path, "bak");
            fs::copy(path, &backup)?;
        }
        fs::write(path, self.render())?;
        set_file_mode(path);
        Ok(())
    }
}

/// Remove and return the maximal suffix of `pending` consisting solely of
/// comment lines (no blank lines), leaving the prefix behind. These attach to
/// the following `Host` block as its leading comments.
fn take_leading(pending: &mut Vec<String>) -> Vec<String> {
    let mut split = pending.len();
    while split > 0 {
        let line = pending[split - 1].trim();
        if line.starts_with('#') {
            split -= 1;
        } else {
            break;
        }
    }
    pending.split_off(split)
}

/// Split an option line into `(keyword, value)`. OpenSSH accepts either
/// `Keyword value` or `Keyword=value`.
fn split_option(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    // Handle `key=value` (optionally spaced) and `key value`.
    let (key, rest) = if let Some(eq) = line.find('=') {
        let space = line.find(char::is_whitespace).unwrap_or(usize::MAX);
        if eq < space {
            (line[..eq].trim(), line[eq + 1..].trim())
        } else {
            split_ws(line)?
        }
    } else {
        split_ws(line)?
    };
    if key.is_empty() {
        return None;
    }
    Some((key.to_string(), rest.trim().to_string()))
}

fn split_ws(line: &str) -> Option<(&str, &str)> {
    let mut parts = line.splitn(2, char::is_whitespace);
    let key = parts.next()?;
    let rest = parts.next().unwrap_or("");
    Some((key, rest))
}

/// Produce `<path>.<suffix>` (e.g. `config` -> `config.bak`).
fn with_extension_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_default();
    name.push(".");
    name.push(suffix);
    path.with_file_name(name)
}

#[cfg(unix)]
fn set_file_mode(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(unix)]
fn set_dir_mode(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn set_file_mode(_path: &Path) {}
#[cfg(not(unix))]
fn set_dir_mode(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# Top of file comment

# Hermes Agent tunnel — used by the trieu-brain Obsidian plugin's
# HERMES tab to embed Magnus's local dashboard.
Host hermes-mac
    HostName 192.168.1.50
    User magnus
    IdentityFile ~/.ssh/id_ed25519_hermes_tunnel
    IdentitiesOnly yes

Host other
    HostName example.com
    User root
";

    #[test]
    fn round_trip_is_byte_identical() {
        let cfg = SshConfig::parse(SAMPLE);
        assert_eq!(cfg.render(), SAMPLE);
    }

    #[test]
    fn round_trip_no_trailing_newline() {
        let text = "Host a\n    HostName x";
        let cfg = SshConfig::parse(text);
        assert_eq!(cfg.render(), text);
    }

    #[test]
    fn parses_host_fields() {
        let cfg = SshConfig::parse(SAMPLE);
        let hermes = cfg.hosts().find(|h| h.alias() == "hermes-mac").unwrap();
        assert_eq!(hermes.get("HostName"), Some("192.168.1.50"));
        assert_eq!(hermes.get("User"), Some("magnus"));
        assert_eq!(hermes.leading.len(), 2); // the two comment lines
    }

    #[test]
    fn upsert_edits_only_target_block() {
        let mut cfg = SshConfig::parse(SAMPLE);
        let mut block = cfg
            .hosts()
            .find(|h| h.alias() == "hermes-mac")
            .unwrap()
            .clone();
        block.set("User", "newuser");
        cfg.upsert_host(block);
        let rendered = cfg.render();
        assert!(rendered.contains("User newuser"));
        assert!(rendered.contains("Host other")); // untouched
        assert!(rendered.contains("# Top of file comment"));
        // The other block's user is intact.
        let other = cfg.hosts().find(|h| h.alias() == "other").unwrap();
        assert_eq!(other.get("User"), Some("root"));
    }

    #[test]
    fn remove_keeps_surrounding() {
        let mut cfg = SshConfig::parse(SAMPLE);
        assert!(cfg.remove_host("other"));
        let rendered = cfg.render();
        assert!(!rendered.contains("example.com"));
        assert!(rendered.contains("Host hermes-mac"));
        assert!(rendered.contains("# Top of file comment"));
    }

    #[test]
    fn upsert_new_appends_block() {
        let mut cfg = SshConfig::parse(SAMPLE);
        let mut block = HostBlock {
            patterns: vec!["brand-new".to_string()],
            ..Default::default()
        };
        block.set("HostName", "10.0.0.1");
        cfg.upsert_host(block);
        let aliases: Vec<&str> = cfg.hosts().map(|h| h.alias()).collect();
        assert_eq!(aliases, vec!["hermes-mac", "other", "brand-new"]);
    }

    #[test]
    fn handles_equals_syntax() {
        let cfg = SshConfig::parse("Host a\n    Port=2222\n");
        let h = cfg.hosts().next().unwrap();
        assert_eq!(h.get("Port"), Some("2222"));
    }
}
