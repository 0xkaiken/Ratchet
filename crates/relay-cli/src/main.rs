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

use crate::render::{
    BOLD, DIM, GREEN, RED, YELLOW, active_task_panel, agent_table, build_result, panel, short_id,
    styled, task_table,
};

/// Slice that ports each not-yet-ported reference command.
const COMMAND_SLICES: &[(&str, &str)] = &[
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
        .subcommand(
            Command::new("build")
                .about("Implement a change via a configured harness agent; persist diff + evidence.")
                .arg(Arg::new("prompt").required(true).help("What to implement, in quotes."))
                .arg(Arg::new("agent").long("agent").help(
                    "Configured harness agent to implement with (default: auto-select).",
                ))
                .arg(Arg::new("model").long("model").help("Model override (CLI wins).")),
        )
        .subcommand(
            Command::new("continue")
                .about("Resume a parked build from durable ledger state.")
                .arg(Arg::new("task_id").help(
                    "Task id (or unique prefix). Omitted: most recent non-done task.",
                ))
                .arg(
                    Arg::new("settle_interrupted")
                        .long("settle-interrupted")
                        .action(clap::ArgAction::SetTrue)
                        .help("Mark build-owned interrupted runs CANCELLED before resuming."),
                ),
        )
        .subcommand(
            Command::new("approve")
                .about("Record the human approval that closes a task.")
                .arg(Arg::new("task_id").required(true).help("The task awaiting completion approval."))
                .arg(Arg::new("by").long("by").required(true).help(
                    "Human identity recorded as provenance (human:<name>) - explicit, never inferred.",
                )),
        )
        .allow_external_subcommands(true)
}

fn main() -> ExitCode {
    let matches = cli().get_matches();
    let outcome = match matches.subcommand() {
        Some(("init", _)) => init(),
        Some(("status", _)) => status(),
        Some(("ask", args)) => ask(args),
        Some(("build", args)) => build(args),
        Some(("continue", args)) => continue_build(args),
        Some(("approve", args)) => approve(args),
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
        StatusReport::Ready {
            workspace,
            agents,
            tasks,
            active,
        } => {
            anstream::println!("Relay status - {}", styled(BOLD, &workspace.name));
            anstream::println!("{}", agent_table(&agents));
            if !tasks.is_empty() {
                anstream::println!("{}", task_table(&tasks));
            }
            if let Some(view) = &active {
                anstream::println!("{}", active_task_panel(view));
            }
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

fn arg<'a>(args: &'a clap::ArgMatches, name: &str) -> Option<&'a str> {
    args.get_one::<String>(name).map(String::as_str)
}

fn print_build(report: &relay_api::BuildReport) {
    for line in build_result(report) {
        anstream::println!("{line}");
    }
}

fn build(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    let report = relay_ops::build(
        &cwd()?,
        &ProcessEnv,
        arg(args, "prompt").unwrap_or_default(),
        arg(args, "agent"),
        arg(args, "model"),
    )?;
    print_build(&report);
    Ok(ExitCode::SUCCESS)
}

fn continue_build(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    let report = relay_ops::continue_build(
        &cwd()?,
        &ProcessEnv,
        arg(args, "task_id"),
        args.get_flag("settle_interrupted"),
    )?;
    print_build(&report);
    Ok(ExitCode::SUCCESS)
}

fn approve(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    let task_id = arg(args, "task_id").unwrap_or_default();
    let by = arg(args, "by").unwrap_or_default();
    relay_ops::approve(&cwd()?, task_id, by)?;
    anstream::println!(
        "{}",
        styled(
            GREEN,
            &format!("task {task_id} approved by human:{by} - DONE")
        )
    );
    Ok(ExitCode::SUCCESS)
}
