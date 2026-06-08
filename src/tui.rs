//! Terminal setup/teardown and the suspend/resume dance around external
//! commands that need the real terminal.

use std::io::{self, Stdout};

use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;

pub type Tui = Terminal<CrosstermBackend<Stdout>>;

/// Put the terminal into raw mode + alternate screen and return a ratatui
/// terminal. The matching [`restore`] must be called before exit.
pub fn init() -> io::Result<Tui> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;
    Ok(terminal)
}

/// Restore the terminal to its normal state.
pub fn restore() -> io::Result<()> {
    disable_raw_mode()?;
    execute!(io::stdout(), LeaveAlternateScreen)?;
    Ok(())
}

/// Suspend the TUI, run `f` against the real terminal (e.g. spawn ssh), then
/// resume. The closure's result is propagated.
pub fn with_suspended<T>(terminal: &mut Tui, f: impl FnOnce() -> T) -> io::Result<T> {
    restore()?;
    let result = f();
    // Re-enter raw mode + alt screen and force a full repaint.
    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen)?;
    terminal.clear()?;
    Ok(result)
}
