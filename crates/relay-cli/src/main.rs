//! The `relay` binary. Commands are ported slice by slice
//! (docs/plans/native-rewrite-plan.md §9); until a command's slice lands it
//! reports itself as unavailable instead of guessing at behavior.

mod render;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Command;
use relay_api::StatusReport;
use relay_ops::{OpsError, ProcessEnv};

use crate::render::{BOLD, GREEN, RED, YELLOW, agent_table, short_id, styled};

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
        .subcommand(
            Command::new("init").about(
                "Discover this project, write .relay/profile.yaml + relay.yaml, open the DB.",
            ),
        )
        .subcommand(
            Command::new("status")
                .about("Show workspace state, agent configuration, and task positions."),
        )
        .allow_external_subcommands(true)
}

fn main() -> ExitCode {
    let matches = cli().get_matches();
    let outcome = match matches.subcommand() {
        Some(("init", _)) => init(),
        Some(("status", _)) => status(),
        Some((command, _)) => return unported(command),
        None => {
            eprintln!("usage: relay <COMMAND>");
            return ExitCode::from(2);
        }
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(OpsError::Unported { what, slice }) => {
            eprintln!("error: {what} is not ported to the native build yet (slice {slice})");
            ExitCode::from(2)
        }
        Err(err) => {
            anstream::println!("{} {err}", styled(RED, "ERROR"));
            ExitCode::FAILURE
        }
    }
}

fn unported(command: &str) -> ExitCode {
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

fn cwd() -> Result<PathBuf, OpsError> {
    std::env::current_dir()
        .map_err(|err| OpsError::Io(format!("cannot read working directory: {err}")))
}

fn init() -> Result<(), OpsError> {
    let report = relay_ops::init(&cwd()?, &ProcessEnv)?;
    anstream::println!("{} initialized {}", styled(GREEN, "OK"), report.root);
    anstream::println!("{}", agent_table(&report.agents));
    anstream::println!(
        "Workspace: {} ({}...)",
        styled(BOLD, &report.workspace.name),
        short_id(&report.workspace.id)
    );
    Ok(())
}

fn status() -> Result<(), OpsError> {
    match relay_ops::status(&cwd()?, &ProcessEnv)? {
        StatusReport::NotInitialized => {
            anstream::println!(
                "{}",
                styled(YELLOW, "not initialized - run 'relay init' first")
            );
        }
        StatusReport::Ready { workspace, agents } => {
            anstream::println!("Relay status - {}", styled(BOLD, &workspace.name));
            anstream::println!("{}", agent_table(&agents));
        }
    }
    Ok(())
}
