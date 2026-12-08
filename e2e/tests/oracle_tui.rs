//! Phase 12 TUI entrypoints (SPEC §27 P12, App. E.3):
//! * `ratchet tui` launches the interactive terminal UI when connected to a
//!   real terminal, and refuses cleanly in non-interactive pipes.
//! * Bare `ratchet` opens the TUI on an interactive terminal, and prints full
//!   command help (exit 2) when stdin/stdout is not a terminal so scripts and
//!   CI never hang.

use ratchet_e2e::{Oracle, Slice};

#[test]
fn tui_non_interactive_refusal_and_help() {
    let Some(mut o) = Oracle::native("tui_non_interactive_refusal_and_help", Slice::R8(6)) else {
        return;
    };

    // `ratchet tui --help` documents the interactive UI.
    let help = o.ratchet(&["tui", "--help"]);
    assert_eq!(help.exit_code, 0, "{help:?}");
    assert!(
        help.stdout.to_lowercase().contains("terminal"),
        "expected terminal UI description: {help:?}"
    );

    // `ratchet tui` in a piped/non-TTY subprocess refuses cleanly instead of hanging.
    let non_tty = o.ratchet(&["tui"]);
    assert_eq!(non_tty.exit_code, 1, "{non_tty:?}");
    assert!(
        non_tty.stdout.contains("interactive terminal")
            || non_tty.stderr.contains("interactive terminal"),
        "expected clear non-TTY message: {non_tty:?}"
    );
    assert!(
        !non_tty.stdout.contains("\x1b[?1049h"),
        "must not emit alternate-screen escape codes on a non-TTY"
    );

    // Bare `ratchet` in a non-TTY prints full subcommand help and exits 2.
    let bare = o.ratchet(&[]);
    assert_eq!(bare.exit_code, 2, "{bare:?}");
    let combined = format!("{}\n{}", bare.stdout, bare.stderr);
    for command in ["init", "status", "build", "room", "discuss", "why", "tui"] {
        assert!(
            combined.contains(command),
            "bare non-TTY help missing '{command}': {bare:?}"
        );
    }

    o.finish();
}
