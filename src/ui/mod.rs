//! All rendering. `draw` is the single entry point called each frame.

mod theme;

use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Wrap};
use ratatui::Frame;

use crate::app::{App, Confirm, HostForm, InfoModal, KeyGenForm, Picker, View};
use crate::state::relative_age;

pub fn draw(f: &mut Frame, app: &App) {
    // Outer: body + a one-line footer.
    let outer = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).split(f.area());
    // Body: left nav rail + main content pane (servonaut-style).
    let body = Layout::horizontal([Constraint::Length(14), Constraint::Min(0)]).split(outer[0]);

    draw_sidebar(f, app, body[0]);

    let content = body[1];
    // Draw the relevant content pane, then any modal centred over the body.
    match &app.view {
        View::Hosts => draw_hosts(f, app, content),
        View::Keys => draw_keys(f, app, content),
        View::HostForm(form) => {
            draw_hosts(f, app, content);
            draw_host_form(f, form, outer[0]);
        }
        View::KeyGen(form) => {
            draw_keys(f, app, content);
            draw_keygen(f, form, outer[0]);
        }
        View::Confirm(c) => {
            draw_keys_or_hosts_bg(f, app, content, c.is_key());
            draw_confirm(f, c, outer[0]);
        }
        View::Picker(p) => {
            draw_keys_or_hosts_bg(f, app, content, p.over_keys());
            draw_picker(f, p, outer[0]);
        }
        View::Help => {
            draw_hosts(f, app, content);
            draw_help(f, outer[0]);
        }
        View::Info(info) => {
            draw_keys(f, app, content);
            draw_info(f, info, outer[0]);
        }
    }

    draw_footer(f, app, outer[1]);
}

fn draw_keys_or_hosts_bg(f: &mut Frame, app: &App, area: Rect, keys: bool) {
    if keys {
        draw_keys(f, app, area);
    } else {
        draw_hosts(f, app, area);
    }
}

/// Returns whether the current view belongs to the Keys section.
fn on_keys_section(app: &App) -> bool {
    matches!(app.view, View::Keys)
        || matches!(&app.view, View::KeyGen(_))
        || matches!(&app.view, View::Info(_))
        || matches!(&app.view, View::Confirm(c) if c.is_key())
        || matches!(&app.view, View::Picker(p) if p.over_keys())
}

fn draw_sidebar(f: &mut Frame, app: &App, area: Rect) {
    let on_keys = on_keys_section(app);
    let inner = (area.width as usize).saturating_sub(2);

    let nav_item = |marker: &str, label: &str, active: bool| -> Line<'static> {
        let text = format!(" {marker} {label}");
        let padded = format!("{text:<inner$}");
        let style = if active {
            theme::selected()
        } else {
            Style::default()
        };
        Line::from(Span::styled(padded, style))
    };

    let lines = vec![
        Line::from(""),
        nav_item(if on_keys { " " } else { "\u{25b8}" }, "Hosts", !on_keys),
        nav_item(if on_keys { "\u{25b8}" } else { " " }, "Keys", on_keys),
        Line::from(""),
        Line::from(Span::styled(
            " \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}",
            theme::dim(),
        )),
        Line::from(Span::styled("  ? Help", theme::dim())),
        Line::from(Span::styled("  q Quit", theme::dim())),
    ];

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme::dim())
        .title(Span::styled(" sshtui ", theme::title()));
    f.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_footer(f: &mut Frame, app: &App, area: Rect) {
    // (key, description) pairs for the current view. The key is highlighted in
    // the accent colour and the description uses the default fg, so the whole
    // bar stays readable on any terminal theme.
    let pairs: &[(&str, &str)] = match &app.view {
        View::Hosts => &[
            ("↵", "connect"),
            ("a", "add"),
            ("e", "edit"),
            ("d", "delete"),
            ("f", "fav"),
            ("s", "sort"),
            ("?", "more"),
            ("q", "quit"),
        ],
        View::Keys => &[
            ("g", "generate"),
            ("d", "delete"),
            ("c", "copy to host"),
            ("?", "more"),
            ("q", "quit"),
        ],
        View::HostForm(_) => &[
            ("Tab", "next field"),
            ("^K", "pick key"),
            ("^↵", "save"),
            ("Esc", "cancel"),
        ],
        View::KeyGen(_) => &[
            ("Tab", "next field"),
            ("←→", "type"),
            ("↵", "generate"),
            ("Esc", "cancel"),
        ],
        View::Confirm(_) => &[("y", "yes"), ("Esc", "no")],
        View::Picker(_) => &[("↑↓", "choose"), ("↵", "select"), ("Esc", "cancel")],
        View::Help => &[("any key", "close")],
        View::Info(_) => &[("any key", "close")],
    };

    let key_style = Style::default()
        .fg(theme::ACCENT)
        .add_modifier(Modifier::BOLD);
    let mut spans: Vec<Span> = Vec::new();
    for (k, d) in pairs {
        spans.push(Span::styled(format!(" {k} "), key_style));
        spans.push(Span::raw(format!("{d} ")));
    }
    // Append any transient status message on the right.
    if !app.status.is_empty() {
        spans.push(Span::styled(
            format!("  {}", app.status),
            Style::default().fg(theme::OK),
        ));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

// ---- hosts -------------------------------------------------------------

fn draw_hosts(f: &mut Frame, app: &App, area: Rect) {
    let rows_data = app.filtered_hosts();
    let mut title = vec![
        Span::styled(format!(" Hosts ({}) ", rows_data.len()), theme::header()),
        Span::styled(format!("· sort: {} ", app.state.sort.label()), theme::dim()),
    ];
    if app.filtering || !app.filter.is_empty() {
        title.push(Span::styled(
            format!("/{} ", app.filter),
            Style::default().fg(theme::WARN),
        ));
        if app.filtering {
            title.push(Span::styled("\u{2588} ", Style::default().fg(theme::WARN)));
        }
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme::dim())
        .title(Line::from(title));

    if rows_data.is_empty() {
        let msg = if app.hosts.is_empty() {
            "No hosts in ssh config yet. Press 'a' to add one."
        } else {
            "No hosts match the filter."
        };
        f.render_widget(Paragraph::new(msg).style(theme::dim()).block(block), area);
        return;
    }

    let header =
        Row::new(["", "ALIAS", "HOSTNAME/IP", "USER", "IDENTITY", "USED"]).style(theme::header());

    let rows: Vec<Row> = rows_data
        .iter()
        .map(|h| {
            let fav = if h.favorite { "★" } else { " " };
            let (identity, ident_default) = identity_display(&h.identity, &app.keys);
            let ident_cell = if ident_default {
                Cell::from(identity).style(theme::dim())
            } else {
                Cell::from(identity)
            };
            let used = h.last_used.map(relative_age).unwrap_or_else(|| "—".into());
            let host_disp = if h.proxy.is_empty() {
                h.hostname.clone()
            } else {
                format!("{} ⤳{}", h.hostname, h.proxy)
            };
            Row::new(vec![
                Cell::from(fav).style(Style::default().fg(theme::WARN)),
                Cell::from(h.alias.clone()),
                Cell::from(host_disp),
                Cell::from(h.user.clone()),
                ident_cell,
                Cell::from(used).style(theme::dim()),
            ])
        })
        .collect();

    // Fixed columns get exact widths; the text columns share the remainder via
    // Fill so nothing (esp. the trailing USED column) gets clipped.
    let widths = [
        Constraint::Length(2), // favourite star
        Constraint::Fill(2),   // ALIAS
        Constraint::Fill(3),   // HOSTNAME/IP
        Constraint::Fill(2),   // USER
        Constraint::Fill(3),   // IDENTITY
        Constraint::Length(7), // USED
    ];
    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(theme::selected())
        .highlight_symbol("");

    let mut st = TableState::default();
    st.select(Some(app.host_sel.min(rows_data.len().saturating_sub(1))));
    f.render_stateful_widget(table, area, &mut st);
}

// ---- keys --------------------------------------------------------------

fn draw_keys(f: &mut Frame, app: &App, area: Rect) {
    let agent_note = if crate::keys::agent::agent_available() {
        ""
    } else {
        " · no ssh-agent"
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme::dim())
        .title(Span::styled(
            format!(" Keys ({}){} ", app.keys.len(), agent_note),
            theme::header(),
        ));

    if app.keys.is_empty() {
        f.render_widget(
            Paragraph::new("No keypairs in ~/.ssh. Press 'g' to generate one.")
                .style(theme::dim())
                .block(block),
            area,
        );
        return;
    }

    let header = Row::new(["NAME", "TYPE", "BITS", "AGENT", "USED BY", "FINGERPRINT"])
        .style(theme::header());

    let rows: Vec<Row> = app
        .keys
        .iter()
        .map(|k| {
            let agent = if k.in_agent { "yes" } else { "—" };
            let agent_style = if k.in_agent {
                Style::default().fg(theme::OK)
            } else {
                theme::dim()
            };
            let used = if k.used_by.is_empty() {
                "—".to_string()
            } else {
                k.used_by.join(",")
            };
            Row::new(vec![
                Cell::from(k.name.clone()),
                Cell::from(k.kind.clone()),
                Cell::from(k.bits.to_string()),
                Cell::from(agent).style(agent_style),
                Cell::from(used),
                Cell::from(short_fp(&k.fingerprint)).style(theme::dim()),
            ])
        })
        .collect();

    let widths = [
        Constraint::Fill(3),   // NAME
        Constraint::Length(8), // TYPE
        Constraint::Length(5), // BITS
        Constraint::Length(6), // AGENT
        Constraint::Fill(2),   // USED BY
        Constraint::Fill(4),   // FINGERPRINT
    ];
    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(theme::selected());

    let mut st = TableState::default();
    st.select(Some(app.key_sel.min(app.keys.len().saturating_sub(1))));
    f.render_stateful_widget(table, area, &mut st);
}

// ---- modals ------------------------------------------------------------

fn draw_host_form(f: &mut Frame, form: &HostForm, area: Rect) {
    let title = if form.editing_alias.is_some() {
        " Edit host "
    } else {
        " New host "
    };
    let popup = centered(area, 60, HostForm::FIELDS as u16 + 4);
    f.render_widget(Clear, popup);

    let mut lines: Vec<Line> = Vec::new();
    for i in 0..HostForm::FIELDS {
        lines.push(field_line(
            HostForm::LABELS[i],
            form.value(i),
            i == form.field,
        ));
    }
    let para = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme::ACCENT))
            .title(Span::styled(title, theme::header())),
    );
    f.render_widget(para, popup);
}

fn draw_keygen(f: &mut Frame, form: &KeyGenForm, area: Rect) {
    let popup = centered(area, 60, KeyGenForm::FIELDS as u16 + 4);
    f.render_widget(Clear, popup);
    let mut lines: Vec<Line> = Vec::new();
    for i in 0..KeyGenForm::FIELDS {
        let value = if i == 1 && form.value(1).is_empty() {
            "(name -> ~/.ssh/<name>)".to_string()
        } else {
            form.value(i)
        };
        lines.push(field_line(KeyGenForm::LABELS[i], &value, i == form.field));
    }
    let para = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme::ACCENT))
            .title(Span::styled(" Generate key ", theme::header())),
    );
    f.render_widget(para, popup);
}

fn draw_confirm(f: &mut Frame, c: &Confirm, area: Rect) {
    let popup = centered(area, 56, 5);
    f.render_widget(Clear, popup);
    let para = Paragraph::new(vec![
        Line::from(Span::raw(c.message.clone())),
        Line::from(""),
        Line::from(Span::styled(
            "y / Enter = yes   ·   any other key = no",
            theme::dim(),
        )),
    ])
    .wrap(Wrap { trim: true })
    .block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme::DANGER))
            .title(Span::styled(
                " Confirm ",
                Style::default().fg(theme::DANGER),
            )),
    );
    f.render_widget(para, popup);
}

fn draw_picker(f: &mut Frame, p: &Picker, area: Rect) {
    let height = (p.items.len() as u16 + 4)
        .min(area.height.saturating_sub(2))
        .max(5);
    let popup = centered(area, 60, height);
    f.render_widget(Clear, popup);

    let items: Vec<Row> = p
        .items
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let style = if i == p.sel {
                theme::selected()
            } else {
                Style::default()
            };
            Row::new(vec![Cell::from(label.clone())]).style(style)
        })
        .collect();
    let table = Table::new(items, [Constraint::Percentage(100)]).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme::ACCENT))
            .title(Span::styled(format!(" {} ", p.title), theme::header())),
    );
    f.render_widget(table, popup);
}

fn draw_help(f: &mut Frame, area: Rect) {
    let popup = centered(area, 66, 24);
    f.render_widget(Clear, popup);
    let lines = vec![
        Line::from(Span::styled("Hosts", theme::header())),
        Line::from("  ↑/↓ or j/k   move          Enter   connect (ssh <alias>)"),
        Line::from("  a            add host       e       edit host"),
        Line::from("               (in form: Ctrl+K picks IdentityFile from your keys)"),
        Line::from("  d            delete host    c       copy a key to host"),
        Line::from("  f            favourite      /       fuzzy filter"),
        Line::from("  s            cycle sort (alias / host-ip)"),
        Line::from(""),
        Line::from(Span::styled("Keys", theme::header())),
        Line::from("  g            generate       d       delete keypair"),
        Line::from("  c            copy to host   Space   toggle in ssh-agent"),
        Line::from(""),
        Line::from(Span::styled("Global", theme::header())),
        Line::from("  Tab          switch Hosts/Keys      r   reload"),
        Line::from("  ?            this help              q   quit"),
        Line::from(""),
        Line::from(Span::styled(
            "Hosts live in ~/.ssh/config (edited in place, comments kept,",
            theme::dim(),
        )),
        Line::from(Span::styled(
            "backed up to config.bak). Keys are read from ~/.ssh.",
            theme::dim(),
        )),
    ];
    let para = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme::ACCENT))
            .title(Span::styled(" Help ", theme::header())),
    );
    f.render_widget(para, popup);
}

fn draw_info(f: &mut Frame, info: &InfoModal, area: Rect) {
    let height = (info.lines.len() as u16 + 2)
        .min(area.height.saturating_sub(2))
        .max(5);
    let popup = centered(area, 68, height);
    f.render_widget(Clear, popup);
    let lines: Vec<Line> = info.lines.iter().map(|l| Line::from(l.clone())).collect();
    let para = Paragraph::new(lines).wrap(Wrap { trim: false }).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme::OK))
            .title(Span::styled(info.title.clone(), theme::header())),
    );
    f.render_widget(para, popup);
}

// ---- helpers -----------------------------------------------------------

fn field_line(label: &str, value: &str, active: bool) -> Line<'static> {
    // Labels use the terminal's default foreground (always readable); the
    // focused field's label is highlighted so you can tell which one you're in.
    let label_style = if active {
        theme::header()
    } else {
        Style::default()
    };
    let label_span = Span::styled(format!(" {label:>13}: "), label_style);
    let value_span = if active {
        Span::styled(format!("{value}\u{2588}"), theme::field_active())
    } else {
        Span::styled(value.to_string(), theme::field_inactive())
    };
    Line::from(vec![label_span, value_span])
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    let [h] = Layout::horizontal([Constraint::Length(width)])
        .flex(Flex::Center)
        .areas(area);
    let [v] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(h);
    v
}

/// Shorten `~/.ssh/id_ed25519_hermes_tunnel` style paths for table display.
fn short_path(p: &str) -> String {
    p.rsplit('/').next().unwrap_or(p).to_string()
}

/// How to show a host's identity: the key *type* (ed25519/rsa/…) when the
/// `IdentityFile` resolves to one of the discovered keys, the filename as a
/// fallback, or a dim "password" when no key is pinned (ssh would fall back to
/// password auth). The bool is true for the no-key case so the caller can dim it.
fn identity_display(identity: &str, keys: &[crate::keys::KeyInfo]) -> (String, bool) {
    if identity.trim().is_empty() {
        return ("password".to_string(), true);
    }
    let expanded = crate::keys::expand_tilde(identity);
    if let Some(k) = keys
        .iter()
        .find(|k| crate::keys::expand_tilde(&k.path.to_string_lossy()) == expanded)
    {
        if !k.kind.is_empty() {
            return (k.kind.to_lowercase(), false);
        }
    }
    (short_path(identity), false)
}

/// Trim a `SHA256:...` fingerprint to keep tables tidy.
fn short_fp(fp: &str) -> String {
    if fp.chars().count() > 26 {
        let truncated: String = fp.chars().take(25).collect();
        format!("{truncated}…")
    } else {
        fp.to_string()
    }
}
