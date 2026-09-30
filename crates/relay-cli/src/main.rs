//! The `relay` binary. Commands are ported slice by slice
//! (docs/plans/native-rewrite-plan.md §9); until a command's slice lands it
//! reports itself as unavailable instead of guessing at behavior.

mod render;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Arg, Command};
use relay_api::StatusReport;
use relay_domain::vocab::AgentRole;
use relay_ops::{OpsError, ProcessEnv};

use crate::render::{BOLD, DIM, GREEN, RED, YELLOW, agent_table, panel, short_id, styled};

/// Slice that ports each not-yet-ported reference command.
const COMMAND_SLICES: &[(&str, &str)] = &[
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
        .subcommand(
            Command::new("ask")
                .about("Run one agent on one prompt; persist the run crash-safely.")
                .arg(
                    Arg::new("provider")
                        .required(true)
                        .help("Agent name from relay.yaml, e.g. 'gpt'."),
                )
                .arg(
                    Arg::new("prompt")
                        .required(true)
                        .help("What to ask, in quotes."),
                )
                .arg(
                    Arg::new("role")
                        .long("role")
                        .default_value("researcher")
                        .value_parser(
                            AgentRole::ALL
                                .iter()
                                .map(|r| r.as_str())
                                .collect::<Vec<_>>(),
                        )
                        .help("Agent role for this run."),
                )
                .arg(
                    Arg::new("model")
                        .long("model")
                        .help("Model override (CLI wins)."),
                ),
        )
        .allow_external_subcommands(true)
}

fn main() -> ExitCode {
    let matches = cli().get_matches();
    let outcome = match matches.subcommand() {
        Some(("init", _)) => init(),
        Some(("status", _)) => status(),
        Some(("ask", args)) => ask(args),
        Some((command, _)) => return unported(command),
        None => {
            eprintln!("usage: relay <COMMAND>");
            return ExitCode::from(2);
        }
    };
    match outcome {
        Ok(code) => code,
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

fn init() -> Result<ExitCode, OpsError> {
    let report = relay_ops::init(&cwd()?, &ProcessEnv)?;
    anstream::println!("{} initialized {}", styled(GREEN, "OK"), report.root);
    anstream::println!("{}", agent_table(&report.agents));
    anstream::println!(
        "Workspace: {} ({}...)",
        styled(BOLD, &report.workspace.name),
        short_id(&report.workspace.id)
    );
    Ok(ExitCode::SUCCESS)
}

fn status() -> Result<ExitCode, OpsError> {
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
    Ok(ExitCode::SUCCESS)
}

fn ask(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    let provider = args
        .get_one::<String>("provider")
        .map(String::as_str)
        .unwrap_or_default();
    let prompt = args
        .get_one::<String>("prompt")
        .map(String::as_str)
        .unwrap_or_default();
    let role = args
        .get_one::<String>("role")
        .and_then(|r| AgentRole::parse(r))
        .unwrap_or(AgentRole::Researcher);
    let model = args.get_one::<String>("model").map(String::as_str);
    let root = cwd()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| OpsError::Io(format!("cannot start runtime: {err}")))?;
    let report = runtime.block_on(relay_ops::ask(
        &root,
        &ProcessEnv,
        provider,
        prompt,
        role,
        model,
    ))?;

    if let Some(error) = &report.error {
        anstream::println!(
            "{} {error}",
            styled(RED, &format!("ERROR {} failed:", report.provider))
        );
        return Ok(ExitCode::FAILURE);
    }
    let output = report
        .output
        .as_deref()
        .filter(|o| !o.is_empty())
        .unwrap_or("(empty response)");
    let title = format!(
        "{} | {}",
        report.provider,
        report.model.as_deref().unwrap_or("default")
    );
    anstream::println!("{}", panel(&title, output));
    let usage = if report.run.input_size.is_some() || report.run.output_size.is_some() {
        let show = |v: Option<i64>| v.map_or_else(|| "None".to_owned(), |n| n.to_string());
        format!(
            "in {} | out {}",
            show(report.run.input_size),
            show(report.run.output_size)
        )
    } else {
        "no usage data".to_owned()
    };
    anstream::println!(
        "{}",
        styled(
            DIM,
            &format!(
                "run {}... | {} | {usage}",
                short_id(&report.run.id),
                report.run.status
            )
        )
    );
    Ok(ExitCode::SUCCESS)
}
