//! Interactive Ratchet terminal UI (SPEC §27 P12, App. E.3).
//!
//! Pure client of `ratchet-ops`. Launches when `ratchet tui` is invoked or
//! bare `ratchet` is started in an interactive terminal; refuses cleanly on
//! non-TTY pipes so scripts and CI never hang.

pub mod state;
pub mod ui;

#[cfg(test)]
mod tests;

use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::Duration;

use crossterm::cursor::{Hide, Show};
use crossterm::event::{self, Event, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::render::{RED, styled};
use crate::tui::state::{App, BgEvent};

/// Return true when both stdin and stdout are attached to an interactive TTY.
pub fn is_interactive_tty() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

/// Entrypoint for `ratchet tui` and bare interactive `ratchet`.
pub fn run_tui(root: PathBuf) -> ExitCode {
    if !is_interactive_tty() {
        anstream::eprintln!(
            "{} ratchet tui requires an interactive terminal (use subcommands like 'ratchet status' in scripts)",
            styled(RED, "ERROR")
        );
        return ExitCode::FAILURE;
    }

    match run_event_loop(root) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            anstream::eprintln!("{} TUI error: {err}", styled(RED, "ERROR"));
            ExitCode::FAILURE
        }
    }
}

struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> io::Result<TerminalGuard> {
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        if let Err(err) = execute!(stdout, EnterAlternateScreen, Hide) {
            let _ = disable_raw_mode();
            return Err(err);
        }
        Ok(TerminalGuard)
    }

    fn restore() {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(stdout, Show, LeaveAlternateScreen);
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        TerminalGuard::restore();
    }
}

fn run_event_loop(root: PathBuf) -> io::Result<()> {
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        TerminalGuard::restore();
        prev_hook(info);
    }));

    let guard = TerminalGuard::enter()?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    let mut app = App::new(root);
    app.reload();

    let (tx, rx) = mpsc::channel::<BgEvent>();
    let poll_interval = Duration::from_millis(80);

    let loop_result: io::Result<()> = loop {
        while let Ok(bg) = rx.try_recv() {
            app.handle_bg_event(bg);
        }

        if let Err(err) = terminal.draw(|frame| ui::render(frame, &app)) {
            break Err(err);
        }

        if app.should_quit {
            break Ok(());
        }

        match event::poll(poll_interval) {
            Ok(true) => match event::read() {
                Ok(Event::Key(key)) => {
                    // Windows emits both Press and Release for every key; act only on Press.
                    if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
                        app.handle_key(key, Some(&tx));
                    }
                }
                Ok(Event::Resize(_, _)) => {}
                Ok(_) => {}
                Err(err) => break Err(err),
            },
            Ok(false) => {
                app.tick_spinner();
            }
            Err(err) => break Err(err),
        }
    };

    drop(terminal);
    drop(guard);

    if app.busy.is_some()
        && let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
    {
        rt.block_on(ratchet_ops::shut_down_runners(Duration::from_secs(3)));
    }

    loop_result
}
