//! Central colour palette and shared style helpers.

use ratatui::style::{Color, Modifier, Style};

pub const ACCENT: Color = Color::Cyan;
pub const ACCENT_ALT: Color = Color::Magenta;
pub const DIM: Color = Color::DarkGray;
pub const WARN: Color = Color::Yellow;
pub const DANGER: Color = Color::Red;
pub const OK: Color = Color::Green;

pub fn title() -> Style {
    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
}

pub fn selected() -> Style {
    // Reverse video + bold for a selection bar that stays readable on every
    // terminal palette (a fixed accent background can wash out on themes where
    // ANSI cyan is dark).
    Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
}

pub fn header() -> Style {
    Style::default().fg(ACCENT_ALT).add_modifier(Modifier::BOLD)
}

pub fn dim() -> Style {
    Style::default().fg(DIM)
}

pub fn field_active() -> Style {
    // Reverse video instead of hard-coded fg/bg: guarantees contrast on any
    // terminal palette (some themes render ANSI "black"/"cyan" with too little
    // contrast, which made typed text invisible).
    Style::default().add_modifier(Modifier::REVERSED)
}

pub fn field_inactive() -> Style {
    // Use the terminal's default foreground so it's readable on light or dark
    // themes alike.
    Style::default()
}
