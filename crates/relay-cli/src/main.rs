//! The `relay` binary. Commands are ported slice by slice
//! (docs/plans/native-rewrite-plan.md §9); until a command's slice lands it
//! reports itself as unavailable instead of guessing at behavior.

use std::process::ExitCode;

use clap::Command;

/// Slice that ports each reference command to the native build.
const COMMAND_SLICES: &[(&str, &str)] = &[
    ("init", "R1"),
    ("status", "R1"),
    ("ask", "R2"),
    ("build", "R3"),
    ("approve", "R3"),
    ("continue", "R4"),
    ("history", "R4"),
    ("inspect", "R4"),
    ("discuss", "R5"),
    ("task-create", "R5"),
    ("message-send", "R5"),
    ("room", "R6"),
    ("why", "R7"),
    ("serve", "R7"),
];

fn cli() -> Command {
    Command::new("relay")
        .about("Local-first AI orchestration runtime.")
        .version(env!("CARGO_PKG_VERSION"))
        .allow_external_subcommands(true)
}

fn main() -> ExitCode {
    let matches = cli().get_matches();
    let Some((command, _)) = matches.subcommand() else {
        eprintln!("usage: relay <COMMAND> (native build: only --version is available yet)");
        return ExitCode::from(2);
    };
    match COMMAND_SLICES.iter().find(|(name, _)| *name == command) {
        Some((name, slice)) => {
            eprintln!(
                "error: 'relay {name}' is not ported to the native build yet (slice {slice})"
            );
        }
        None => eprintln!("error: unknown command '{command}'"),
    }
    ExitCode::from(2)
}
