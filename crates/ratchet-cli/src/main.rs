//! The `ratchet` binary. Commands are ported slice by slice
//! (docs/plans/native-rewrite-plan.md §9); until a command's slice lands it
//! reports itself as unavailable instead of guessing at behavior.

mod render;
mod server_client;
mod tui;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Arg, Command};
use ratchet_api::StatusReport;
use ratchet_domain::dump;
use ratchet_domain::json::Json;
use ratchet_domain::vocab::AgentRole;
use ratchet_ops::{OpsError, ProcessEnv};

use crate::render::{
    BOLD, DIM, GREEN, RED, YELLOW, active_task_panel, agent_table, build_result, panel, short_id,
    styled, task_table,
};

/// Slice that ports each not-yet-ported reference command.
const COMMAND_SLICES: &[(&str, &str)] = &[];

fn cli() -> Command {
    Command::new("ratchet")
        .about("Local-first AI orchestration runtime.")
        .version(env!("CARGO_PKG_VERSION"))
        .subcommand(
            Command::new("init").about(
                "Discover this project, write .ratchet/profile.yaml + ratchet.yaml, open the DB.",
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
                        .help("Agent name from ratchet.yaml, e.g. 'claude' or 'codex'."),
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
                .about("Implement a change via a configured runner agent; persist diff + evidence.")
                .arg(Arg::new("prompt").required(true).help("What to implement, in quotes."))
                .arg(Arg::new("agent").long("agent").help(
                    "Configured runner agent to implement with (default: auto-select).",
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
        .subcommand(
            Command::new("task-create")
                .about("Create a draft task without starting execution.")
                .arg(Arg::new("title").required(true)),
        )
        .subcommand(
            Command::new("message-send")
                .about("Persist an addressed human message without invoking an agent.")
                .arg(Arg::new("recipient").required(true))
                .arg(Arg::new("content").required(true))
                .arg(Arg::new("by").long("by").required(true))
                .arg(Arg::new("room").long("room"))
                .arg(Arg::new("task").long("task"))
                .arg(Arg::new("type").long("type").default_value("note")),
        )
        .subcommand(
            Command::new("history")
                .about("List persisted runs, or inspect one run in full detail.")
                .arg(
                    Arg::new("limit")
                        .long("limit")
                        .default_value("10")
                        .value_parser(clap::value_parser!(u32).range(1..))
                        .help("How many runs to list."),
                )
                .arg(
                    Arg::new("json")
                        .long("json")
                        .action(clap::ArgAction::SetTrue)
                        .help("Machine-readable output."),
                )
                .arg(
                    Arg::new("full")
                        .long("full")
                        .help("Run id to inspect in detail."),
                ),
        )
        .subcommand(
            Command::new("inspect")
                .about("Show one task's full ledger: transitions, evidence, approvals, artifacts.")
                .arg(
                    Arg::new("task_id")
                        .required(true)
                        .help("Task id (or unique prefix) as shown by status."),
                )
                .arg(
                    Arg::new("json")
                        .long("json")
                        .action(clap::ArgAction::SetTrue)
                        .help("Machine-readable task ledger."),
                ),
        )
        .subcommand(
            Command::new("discuss")
                .about("Run a bounded discussion, or explicitly resume its saved execution.")
                .arg(Arg::new("topic").help("Discussion topic, in quotes."))
                .arg(
                    Arg::new("protocol")
                        .long("protocol")
                        .help("Custom protocol YAML path."),
                )
                .arg(
                    Arg::new("resume")
                        .long("resume")
                        .help("Execution ID or unique prefix."),
                )
                .arg(
                    Arg::new("json")
                        .long("json")
                        .action(clap::ArgAction::SetTrue)
                        .help("Machine-readable discussion."),
                ),
        )
        .subcommand(
            Command::new("inspect-discussion")
                .about("Inspect persisted discussion records without invoking or recovering an agent.")
                .arg(
                    Arg::new("execution_id")
                        .required(true)
                        .help("Execution ID or unique prefix."),
                )
                .arg(
                    Arg::new("json")
                        .long("json")
                        .action(clap::ArgAction::SetTrue)
                        .help("Machine-readable discussion."),
                ),
        )
        .subcommand(
            Command::new("serve")
                .about("Serve the initialized workspace over an authenticated local API.")
                .arg(
                    Arg::new("host")
                        .long("host")
                        .default_value("127.0.0.1")
                        .help("Loopback interface only."),
                )
                .arg(
                    Arg::new("port")
                        .long("port")
                        .default_value("8765")
                        .value_parser(clap::value_parser!(u16).range(1..)),
                )
                .arg(
                    Arg::new("sidecar")
                        .long("sidecar")
                        .action(clap::ArgAction::SetTrue)
                        .requires("workspace")
                        .conflicts_with_all(["host", "port"])
                        .help("Desktop sidecar: token on stdin, ready line on stdout."),
                )
                .arg(
                    Arg::new("workspace")
                        .long("workspace")
                        .requires("sidecar")
                        .value_parser(clap::value_parser!(PathBuf))
                        .help("The workspace a sidecar serves."),
                ),
        )
        .subcommand(
            Command::new("why")
                .about("Explain a canonical Room or build decision from persisted records.")
                .arg(
                    Arg::new("decision_id")
                        .required(true)
                        .help("Decision ID or unique ID prefix."),
                )
                .arg(
                    Arg::new("json")
                        .long("json")
                        .action(clap::ArgAction::SetTrue)
                        .help("Versioned provenance JSON."),
                ),
        )
        .subcommand(
            Command::new("tui").about("Open the interactive terminal UI for this workspace."),
        )
        .subcommand(room_command())
        .allow_external_subcommands(true)
}

fn room_command() -> Command {
    let selector = || {
        Arg::new("selector")
            .required(true)
            .help("Room name, ID, or unique ID prefix.")
    };
    Command::new("room")
        .about("Create and manage persistent Ratchet Rooms.")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("create")
                .about("Create an open Room from configured role bindings.")
                .arg(
                    Arg::new("name")
                        .required(true)
                        .help("Workspace-local Room name."),
                ),
        )
        .subcommand(
            Command::new("list").about("List every Room belonging to the current workspace."),
        )
        .subcommand(
            Command::new("resume")
                .about("Reopen/select a Room and render its canonical persisted feed.")
                .arg(selector()),
        )
        .subcommand(
            Command::new("close")
                .about("Close a Room without deleting its history or changing its tasks.")
                .arg(selector()),
        )
        .subcommand(
            Command::new("ask")
                .about("Ask one persisted Room role and save the canonical request/reply pair.")
                .arg(
                    Arg::new("target")
                        .required(true)
                        .help("Persisted Room role in @role form."),
                )
                .arg(
                    Arg::new("prompt")
                        .required(true)
                        .help("Question for the addressed Room seat."),
                )
                .arg(
                    Arg::new("by")
                        .long("by")
                        .required(true)
                        .help("Bare human identity recorded as human:<id> provenance."),
                )
                .arg(
                    Arg::new("room")
                        .long("room")
                        .help("Room name, ID, or unique ID prefix; defaults to the active Room."),
                ),
        )
        .subcommand(
            Command::new("decide")
                .about("Ask the planner seat for a canonical Room decision (P7.3).")
                .arg(
                    Arg::new("target")
                        .required(true)
                        .help("Persisted Room role in @role form (must be @planner)."),
                )
                .arg(
                    Arg::new("question")
                        .required(true)
                        .help("Consequential question for the decision-maker seat."),
                )
                .arg(
                    Arg::new("by")
                        .long("by")
                        .required(true)
                        .help("Bare human identity recorded as human:<id> provenance."),
                )
                .arg(
                    Arg::new("room")
                        .long("room")
                        .help("Room name, ID, or unique ID prefix; defaults to the active Room."),
                ),
        )
        .subcommand(
            Command::new("freeze")
                .about("Freeze a planner-authored plan and bind execution (P7.3).")
                .arg(selector())
                .arg(
                    Arg::new("by")
                        .long("by")
                        .required(true)
                        .help("Bare human identity recorded as human:<id> — the freeze decision."),
                )
                .arg(
                    Arg::new("from_message")
                        .long("from-message")
                        .required(true)
                        .help("Canonical planner clarification-response reply to freeze."),
                )
                .arg(
                    Arg::new("supersedes").long("supersedes").help(
                        "Plan artifact id this freeze supersedes (must be the canonical tip).",
                    ),
                )
                .arg(
                    Arg::new("title").long("title").help(
                        "Task title for the new Room task (defaults to the plan's first line).",
                    ),
                ),
        )
        .subcommand(
            Command::new("graph")
                .about("Render the canonical Room plan/decision/finding graph (P7.3).")
                .arg(selector())
                .arg(
                    Arg::new("json")
                        .long("json")
                        .action(clap::ArgAction::SetTrue)
                        .help("Machine-readable graph."),
                ),
        )
        .subcommand(
            Command::new("bind")
                .about("Create or rebind one stable role seat.")
                .arg(selector())
                .arg(
                    Arg::new("role")
                        .required(true)
                        .help("Existing AgentRole value."),
                )
                .arg(
                    Arg::new("agent")
                        .required(true)
                        .help("Configured logical-agent name."),
                ),
        )
}

/// Discussion commands keep parser failures inside their JSON contract:
/// with `--json` before any `--`, a usage error is an error envelope.
fn discussion_usage_error(err: &clap::Error) -> Option<ExitCode> {
    use clap::error::ErrorKind;
    if matches!(
        err.kind(),
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
    ) {
        return None;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (command, rest) = args.split_first()?;
    if command != "discuss" && command != "inspect-discussion" {
        return None;
    }
    let options = rest
        .iter()
        .position(|a| a == "--")
        .map_or(rest, |i| &rest[..i]);
    if !options.iter().any(|a| a == "--json") {
        return None;
    }
    let view =
        ratchet_ops::DiscussionView::error("usage", "Invalid command usage; consult --help.");
    render::discussion(&view.to_json(), true, false);
    Some(ExitCode::from(2))
}

fn main() -> ExitCode {
    let matches = match cli().try_get_matches() {
        Ok(matches) => matches,
        Err(err) => {
            if let Some(code) = discussion_usage_error(&err) {
                return code;
            }
            err.exit();
        }
    };
    let outcome = match matches.subcommand() {
        Some(("init", _)) => init(),
        Some(("status", _)) => status(),
        Some(("ask", args)) => ask(args),
        Some(("build", args)) => build(args),
        Some(("continue", args)) => continue_build(args),
        Some(("approve", args)) => approve(args),
        Some(("task-create", args)) => task_create(args),
        Some(("message-send", args)) => message_send(args),
        Some(("history", args)) => history(args),
        Some(("inspect", args)) => inspect(args),
        Some(("discuss", args)) => discuss(args),
        Some(("inspect-discussion", args)) => inspect_discussion(args),
        Some(("room", args)) => room(args),
        Some(("why", args)) => Ok(why(args)),
        Some(("serve", args)) => Ok(serve(args)),
        Some(("tui", _)) => cwd().map(tui::run_tui),
        Some((command, _)) => return unported(command),
        None => {
            if tui::is_interactive_tty() {
                cwd().map(tui::run_tui)
            } else {
                let _ = cli().print_help();
                println!();
                return ExitCode::from(2);
            }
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
                "error: 'ratchet {name}' is not ported to the native build yet (slice {slice})"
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
    let report = ratchet_ops::init(&cwd()?, &ProcessEnv)?;
    anstream::println!("{} initialized {}", styled(GREEN, "OK"), report.root);
    anstream::println!("{}", agent_table(&report.agents));
    anstream::println!(
        "Workspace: {} ({}...)",
        styled(BOLD, &report.workspace.name),
        short_id(&report.workspace.id)
    );
    Ok(ExitCode::SUCCESS)
}

/// Server mode: one REST call, or `ERROR <message>` and exit 1.
fn remote(method: &str, path: &str, payload: Option<&Json>) -> Result<Json, ExitCode> {
    server_client::request(method, path, payload).map_err(|message| {
        anstream::println!("ERROR {message}");
        ExitCode::FAILURE
    })
}

/// Server mode: the response as `json.dumps(..., ensure_ascii=True)`.
fn print_remote(method: &str, path: &str, payload: Option<&Json>) -> ExitCode {
    match remote(method, path, payload) {
        Ok(body) => {
            println!("{}", body.python());
            ExitCode::SUCCESS
        }
        Err(code) => code,
    }
}

fn status() -> Result<ExitCode, OpsError> {
    if server_client::server_url().is_some() {
        return Ok(print_remote("GET", "/status", None));
    }
    match ratchet_ops::status(&cwd()?, &ProcessEnv)? {
        StatusReport::NotInitialized => {
            anstream::println!(
                "{}",
                styled(YELLOW, "not initialized - run 'ratchet init' first")
            );
        }
        StatusReport::Ready {
            workspace,
            agents,
            current_room,
            tasks,
            active,
        } => {
            anstream::println!("Ratchet status - {}", styled(BOLD, &workspace.name));
            if let Some(room) = &current_room {
                anstream::println!(
                    "Current Room: {} ({}..., {})",
                    styled(BOLD, &room.name),
                    short_id(&room.id),
                    room.status
                );
            }
            anstream::println!("{}", agent_table(&agents));
            if !tasks.is_empty() {
                anstream::println!("{}", task_table(&tasks));
            }
            if let Some(view) = &active {
                anstream::println!("{}", active_task_panel(view));
            }
        }
    }
    for discussion in ratchet_ops::status_discussions(&cwd()?)? {
        render::discussion(&discussion.to_json(), false, true);
    }
    Ok(ExitCode::SUCCESS)
}

fn runtime() -> Result<tokio::runtime::Runtime, OpsError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| OpsError::Io(format!("cannot start runtime: {err}")))
}

/// `ratchet discuss` in server mode starts a discussion only; the server
/// runs it to its stop.
fn discuss_remote(args: &clap::ArgMatches) -> ExitCode {
    let json = args.get_flag("json");
    let refuse = |message: &str| {
        let view = ratchet_ops::DiscussionView::error("invalid_input", message);
        render::discussion(&view.to_json(), json, false);
        ExitCode::FAILURE
    };
    if arg(args, "resume").is_some() {
        return refuse("Server mode supports starting discussions; resume locally.");
    }
    let Some(topic) = arg(args, "topic").filter(|t| !ratchet_domain::pytext::is_blank(t)) else {
        return refuse("Supply a discussion topic.");
    };
    let protocol = arg(args, "protocol");
    if protocol.is_some_and(|p| std::path::Path::new(p).is_absolute()) {
        return refuse("Server mode requires a workspace-relative protocol path.");
    }
    let payload = Json::object(vec![
        ("topic", Json::str(topic)),
        ("protocol", Json::opt_str(protocol)),
    ]);
    match remote("POST", "/discussions", Some(&payload)) {
        Ok(view) => {
            render::discussion(&view, json, false);
            ExitCode::SUCCESS
        }
        Err(code) => code,
    }
}

fn discuss(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    if server_client::server_url().is_some() {
        return Ok(discuss_remote(args));
    }
    let root = cwd()?;
    let protocol = arg(args, "protocol").map(PathBuf::from);
    let outcome = runtime()?.block_on(ratchet_ops::discuss(
        &root,
        &ProcessEnv,
        arg(args, "topic"),
        protocol.as_deref(),
        arg(args, "resume"),
    ))?;
    render::discussion(&outcome.view.to_json(), args.get_flag("json"), false);
    Ok(ExitCode::from(outcome.exit_code))
}

fn inspect_discussion(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    let outcome =
        ratchet_ops::inspect_discussion(&cwd()?, arg(args, "execution_id").unwrap_or_default())?;
    render::discussion(&outcome.view.to_json(), args.get_flag("json"), false);
    Ok(ExitCode::from(outcome.exit_code))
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
    let report = runtime.block_on(ratchet_ops::ask(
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

fn print_build(report: &ratchet_api::BuildReport) {
    for line in build_result(report) {
        anstream::println!("{line}");
    }
}

fn build(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    let report = ratchet_ops::build(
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
    let report = ratchet_ops::continue_build(
        &cwd()?,
        &ProcessEnv,
        arg(args, "task_id"),
        args.get_flag("settle_interrupted"),
    )?;
    print_build(&report);
    Ok(ExitCode::SUCCESS)
}

fn task_create(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    if server_client::server_url().is_some() {
        let payload = Json::object(vec![(
            "title",
            Json::str(arg(args, "title").unwrap_or_default()),
        )]);
        return Ok(print_remote("POST", "/tasks", Some(&payload)));
    }
    let task = ratchet_ops::create_task(&cwd()?, arg(args, "title").unwrap_or_default())?;
    anstream::println!("{}", dump::task(&task).python());
    Ok(ExitCode::SUCCESS)
}

fn message_send(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    if server_client::server_url().is_some() {
        let kind = arg(args, "type").unwrap_or("note");
        if ratchet_domain::vocab::MessageType::parse(kind).is_none() {
            anstream::println!(
                "ERROR {} is not a valid MessageType",
                ratchet_domain::pytext::repr_str(kind)
            );
            return Ok(ExitCode::FAILURE);
        }
        let payload = Json::object(vec![
            (
                "recipient",
                Json::str(arg(args, "recipient").unwrap_or_default()),
            ),
            (
                "content",
                Json::str(arg(args, "content").unwrap_or_default()),
            ),
            ("by", Json::str(arg(args, "by").unwrap_or_default())),
            ("room_id", Json::opt_str(arg(args, "room"))),
            ("task_id", Json::opt_str(arg(args, "task"))),
            ("type", Json::str(kind)),
        ]);
        return Ok(print_remote("POST", "/messages", Some(&payload)));
    }
    let message = ratchet_ops::send_message(
        &cwd()?,
        &ratchet_ops::HumanMessage {
            by: arg(args, "by").unwrap_or_default(),
            recipient: arg(args, "recipient").unwrap_or_default(),
            content: arg(args, "content").unwrap_or_default(),
            room: arg(args, "room"),
            task: arg(args, "task"),
            kind: arg(args, "type").unwrap_or("note"),
        },
    )?;
    anstream::println!("{}", dump::message(&message).python());
    Ok(ExitCode::SUCCESS)
}

fn history(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    let root = cwd()?;
    if let Some(run_id) = arg(args, "full") {
        let Some(detail) = ratchet_ops::run_detail(&root, run_id)? else {
            anstream::println!("{} no run with id '{run_id}'", styled(RED, "ERROR"));
            return Ok(ExitCode::FAILURE);
        };
        for line in render::run_detail(&detail) {
            anstream::println!("{line}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    let limit = args.get_one::<u32>("limit").copied().unwrap_or(10) as usize;
    let runs = ratchet_ops::history(&root, limit)?;
    if args.get_flag("json") {
        let payload = ratchet_domain::json::Json::Array(runs.iter().map(dump::run).collect());
        anstream::println!("{}", payload.python_indented(2));
    } else {
        anstream::println!("{}", render::history_table(&runs));
    }
    Ok(ExitCode::SUCCESS)
}

/// `ratchet serve`: refusals print `ERROR <message>` before anything binds.
fn serve(args: &clap::ArgMatches) -> ExitCode {
    let refuse = |message: &str| {
        anstream::println!("ERROR {message}");
        ExitCode::FAILURE
    };
    if args.get_flag("sidecar") {
        let workspace = args
            .get_one::<PathBuf>("workspace")
            .cloned()
            .unwrap_or_default();
        return match sidecar(workspace) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => refuse(&message),
        };
    }
    let ip = match ratchet_server::loopback_host(arg(args, "host").unwrap_or("127.0.0.1")) {
        Ok(ip) => ip,
        Err(message) => return refuse(&message),
    };
    let port = args.get_one::<u16>("port").copied().unwrap_or(8765);
    let token = std::env::var("RATCHET_SERVER_TOKEN").unwrap_or_default();
    if token.is_empty() {
        return refuse("RATCHET_SERVER_TOKEN must be set");
    }
    let root = match cwd() {
        Ok(root) => root,
        Err(err) => return refuse(&err.to_string()),
    };
    if let Err(err) = ratchet_ops::operations::check_workspace(&root) {
        return refuse(&err.to_string());
    }
    let served = runtime()
        .map_err(|err| err.to_string())
        .and_then(|runtime| {
            runtime.block_on(async {
                let listener = tokio::net::TcpListener::bind((ip, port))
                    .await
                    .map_err(|err| format!("cannot bind {ip}:{port}: {err}"))?;
                let address = listener.local_addr().map_err(|err| err.to_string())?;
                eprintln!(
                    "Ratchet serving {} on http://{address} (Ctrl+C to stop)",
                    root.display()
                );
                ratchet_server::serve(listener, root.clone(), &token)
                    .await
                    .map_err(|err| err.to_string())
            })
        });
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => refuse(&message),
    }
}

/// `ratchet serve --sidecar` (plan §5). The runtime is shut down in the
/// background: an abandoned in-flight request must not hold the exit.
fn sidecar(workspace: PathBuf) -> Result<(), String> {
    let token = ratchet_server::sidecar::read_token(&mut std::io::stdin().lock())?;
    let root = std::path::absolute(&workspace).map_err(|err| err.to_string())?;
    ratchet_ops::operations::check_workspace(&root).map_err(|err| err.to_string())?;
    let runtime = runtime().map_err(|err| err.to_string())?;
    let served = runtime.block_on(ratchet_server::sidecar::serve(
        root,
        &token,
        env!("CARGO_PKG_VERSION"),
    ));
    runtime.shutdown_background();
    served
}

/// Errors go to stderr, unstyled (reference `typer.echo(..., err=True)`).
fn why(args: &clap::ArgMatches) -> ExitCode {
    let view = cwd()
        .and_then(|root| ratchet_ops::why(&root, arg(args, "decision_id").unwrap_or_default()));
    let view = match view {
        Ok(view) => view,
        Err(err) => {
            anstream::eprintln!("ERROR {err}");
            return ExitCode::FAILURE;
        }
    };
    if args.get_flag("json") {
        anstream::println!("{}", view.python_unicode());
    } else {
        for line in render::decision_provenance(&view) {
            anstream::println!("{line}");
        }
    }
    ExitCode::SUCCESS
}

fn inspect(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    let ledger = ratchet_ops::inspect(&cwd()?, arg(args, "task_id").unwrap_or_default())?;
    if args.get_flag("json") {
        println!("{}", ledger.payload().python_indented(2));
    } else {
        for line in render::inspect_task(&ledger) {
            anstream::println!("{line}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn approve(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    let task_id = arg(args, "task_id").unwrap_or_default();
    let by = arg(args, "by").unwrap_or_default();
    if server_client::server_url().is_some() {
        let path = format!("/tasks/{}/approve", server_client::quote(task_id));
        let payload = Json::object(vec![("by", Json::str(by))]);
        if let Err(code) = remote("POST", &path, Some(&payload)) {
            return Ok(code);
        }
    } else {
        ratchet_ops::approve(&cwd()?, task_id, by)?;
    }
    anstream::println!(
        "{}",
        styled(
            GREEN,
            &format!("task {task_id} approved by human:{by} - DONE")
        )
    );
    Ok(ExitCode::SUCCESS)
}

fn room(args: &clap::ArgMatches) -> Result<ExitCode, OpsError> {
    let root = cwd()?;
    let selector = |args: &clap::ArgMatches| arg(args, "selector").unwrap_or_default().to_owned();
    match args.subcommand() {
        Some(("create", args)) => {
            let room = ratchet_ops::create_room(&root, arg(args, "name").unwrap_or_default())?;
            render::room(&room, true);
        }
        Some(("list", _)) => {
            let rooms = ratchet_ops::list_rooms(&root)?;
            anstream::println!("{}", render::room_table(&rooms));
        }
        Some(("resume", args)) => {
            let (room, feed) = ratchet_ops::resume_room(&root, &selector(args))?;
            render::room(&room, true);
            anstream::println!("Feed:");
            for entry in &feed {
                let sender = entry
                    .sender
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|s| format!(" {s}"))
                    .unwrap_or_default();
                anstream::println!(
                    "  #{} {}{sender}: {}",
                    entry.sequence,
                    entry.kind,
                    entry.text
                );
            }
        }
        Some(("close", args)) => {
            let room = ratchet_ops::close_room(&root, &selector(args))?;
            render::room(&room, false);
        }
        Some(("ask", args)) => {
            let exchange = runtime()?.block_on(ratchet_ops::room_ask(
                &root,
                &ProcessEnv,
                arg(args, "target").unwrap_or_default(),
                arg(args, "prompt").unwrap_or_default(),
                arg(args, "by").unwrap_or_default(),
                arg(args, "room"),
                None,
            ))?;
            render::room_exchange(&exchange);
        }
        Some(("decide", args)) => {
            let (exchange, decision) = runtime()?.block_on(ratchet_ops::room_decide(
                &root,
                &ProcessEnv,
                arg(args, "target").unwrap_or_default(),
                arg(args, "question").unwrap_or_default(),
                arg(args, "by").unwrap_or_default(),
                arg(args, "room"),
                None,
            ))?;
            render::room_exchange(&exchange);
            let Some(decision) = decision else {
                anstream::println!(
                    "{} no canonical decision promoted: the reply did not carry a valid ratchet.room_decision.v1 object",
                    styled(RED, "ERROR")
                );
                return Ok(ExitCode::FAILURE);
            };
            println!(
                "Decision {} [{}]: {}",
                decision.id,
                decision.status.as_str(),
                decision.statement
            );
        }
        Some(("freeze", args)) => {
            let by = arg(args, "by").unwrap_or_default();
            let outcome = ratchet_ops::freeze_room(
                &root,
                &ProcessEnv,
                &ratchet_ops::FreezeArgs {
                    selector: &selector(args),
                    by,
                    from_message: arg(args, "from_message").unwrap_or_default(),
                    supersedes: arg(args, "supersedes"),
                    title: arg(args, "title"),
                },
            )?;
            println!("Room {} - {}", outcome.room.id, outcome.room.name);
            println!("Frozen plan {}", outcome.plan_artifact.id);
            println!("Freeze record {} by human:{by}", outcome.freeze_record.id);
            if let Some(superseded) = &outcome.superseded_plan_artifact_id {
                println!("Supersedes {superseded}");
            }
            println!(
                "Task {} [{}] - {}",
                outcome.task.id, outcome.task.state, outcome.task.title
            );
            println!("Implementer {}", outcome.implementer);
            println!("Next: ratchet continue {}", outcome.task.id);
        }
        Some(("graph", args)) if server_client::server_url().is_some() => {
            let path = format!("/rooms/{}/graph", server_client::quote(&selector(args)));
            return Ok(print_remote("GET", &path, None));
        }
        Some(("graph", args)) => {
            let graph = ratchet_ops::graph_room(&root, &selector(args))?;
            if args.get_flag("json") {
                println!("{}", render::room_graph_json(&graph));
            } else {
                render::room_graph(&graph);
            }
        }
        Some(("bind", args)) => {
            let state = ratchet_ops::bind_room(
                &root,
                &selector(args),
                arg(args, "role").unwrap_or_default(),
                arg(args, "agent").unwrap_or_default(),
                None,
            )?;
            render::room(&state.room, state.current);
        }
        _ => unreachable!("clap requires a room subcommand"),
    }
    Ok(ExitCode::SUCCESS)
}
