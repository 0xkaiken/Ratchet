//! `build`, `continue`, `approve` and the task views (reference
//! `ratchet/cli/main.py::build/continue_/approve` and `ratchet/cli/taskview.py`).

use std::collections::BTreeSet;
use std::path::Path;

use ratchet_api::{BuildReport, EdgeGap, ReviewView, StageRun, TaskRow, TaskView, TransitionView};
use ratchet_config::config::{AgentConfig, RatchetConfig, RunnerAgentConfig};
use ratchet_config::{ConfigError, WorkspaceLayout, load_config};
use ratchet_domain::agent::{Agent, AgentRequest};
use ratchet_domain::dump;
use ratchet_domain::json::Json;
use ratchet_domain::lifecycle::{TaskStateMachine, transitions};
use ratchet_domain::policy::{
    CommunicationBudgets, CommunicationPolicy, DEFAULT_BUDGETS, PolicyEdge,
};
use ratchet_domain::records::{
    Approval, Artifact, EventLogEntry, EventType, EvidenceRecord, Room, Task,
};
use ratchet_domain::vocab::{AgentRole, ApprovalStatus, ExecutionGrantKind, TaskState};
use ratchet_engine::BuildError;
use ratchet_engine::build::{
    BuildAgents, BuildOutcome, BuildPolicy, approve as approve_task, check_implementer,
    interrupted_ids,
};
use ratchet_engine::bus::{PolicyGate, RoleResolver};
use ratchet_engine::delivery::AgentFactory;
use ratchet_engine::ledger::derive_position;
use ratchet_engine::signals::SignalServices;
use ratchet_store::records::insert_event;
use ratchet_store::{Store, rows};
use rusqlite::Connection;

use crate::agents::{build_agent, resolve_settings};
use crate::{Env, OpsError};

fn config_error(message: impl Into<String>) -> OpsError {
    OpsError::Config(ConfigError(message.into()))
}

impl From<BuildError> for OpsError {
    fn from(err: BuildError) -> Self {
        match err {
            BuildError::Unported { what, slice } => OpsError::Unported { what, slice },
            BuildError::Store(err) => OpsError::Store(err),
            other => OpsError::Refused(other.to_string()),
        }
    }
}

/// Config-backed role resolution (reference `role_resolver_from_config`).
pub(crate) fn role_resolver(config: &RatchetConfig) -> RoleResolver {
    RoleResolver::new(
        config.roles.clone(),
        config.agents.iter().map(|(n, _)| n.clone()).collect(),
    )
}

/// A persisted Room's seats route roles; configured agents stay known
/// senders (reference `seat_resolver_for_room`).
pub(crate) fn seat_resolver(room: &Room, config: &RatchetConfig) -> RoleResolver {
    let mut known: Vec<String> = room.members.iter().map(|m| m.agent.clone()).collect();
    known.extend(config.agents.iter().map(|(n, _)| n.clone()));
    RoleResolver::new(
        room.members
            .iter()
            .map(|m| (m.role.clone(), m.agent.clone()))
            .collect(),
        known,
    )
}

/// Frozen communication policy (reference `policy_from_config`).
pub(crate) fn policy_gate(config: &RatchetConfig) -> PolicyGate {
    let communication = config.communication.as_ref();
    let budgets = communication
        .and_then(|c| c.budgets)
        .map_or(DEFAULT_BUDGETS, |b| CommunicationBudgets {
            max_agent_turns: b.max_agent_turns,
            max_blocking_messages: b.max_blocking_messages,
        });
    let edges = communication.and_then(|c| c.edges.as_ref()).map(|edges| {
        edges
            .iter()
            .map(|e| PolicyEdge {
                sender: e.from,
                recipient: e.to,
                types: e.types.clone(),
                blocking_allowed: e.blocking,
            })
            .collect()
    });
    PolicyGate {
        policy: CommunicationPolicy { budgets, edges },
    }
}

/// Builds configured agents for delivery, runner agents on an explicit
/// READ_ONLY grant (reference `RegistryAgentFactory` + `_read_only_variant`).
pub(crate) struct ConfigAgentFactory<'a> {
    pub(crate) config: &'a RatchetConfig,
    pub(crate) env: &'a dyn Env,
    pub(crate) root: &'a Path,
    pub(crate) model_override: Option<&'a str>,
}

impl AgentFactory for ConfigAgentFactory<'_> {
    fn build_read_only(&self, name: &str) -> Result<Box<dyn Agent>, String> {
        let cfg = agent_config(self.config, name).map_err(|e| e.to_string())?;
        let settings = resolve_settings(self.model_override, self.env, Some(cfg));
        build_agent(name, &settings, &read_only(cfg, true), self.root).map_err(|e| e.to_string())
    }

    fn model_of(&self, name: &str) -> Result<Option<String>, String> {
        let cfg = agent_config(self.config, name).map_err(|e| e.to_string())?;
        Ok(resolve_settings(self.model_override, self.env, Some(cfg)).model)
    }
}

pub(crate) fn open_store(root: &Path) -> Result<Store, OpsError> {
    let layout = WorkspaceLayout::new(root);
    if !layout.db_path.exists() {
        return Err(config_error(format!(
            "workspace not initialized - run 'ratchet init' in {} first",
            root.display()
        )));
    }
    Ok(Store::open(&layout.db_path)?)
}

pub(crate) fn agent_config<'a>(
    config: &'a RatchetConfig,
    name: &str,
) -> Result<&'a AgentConfig, OpsError> {
    config.agent(name).ok_or_else(|| {
        let mut names: Vec<&str> = config.agents.iter().map(|(n, _)| n.as_str()).collect();
        names.sort_unstable();
        let known = if names.is_empty() {
            "(none configured)".to_owned()
        } else {
            names.join(", ")
        };
        config_error(format!(
            "unknown agent '{name}' — configured agents: {known}"
        ))
    })
}

/// Tracked content matches HEAD (`git status --porcelain --untracked-files=no`).
fn worktree_is_clean(root: &Path) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain", "--untracked-files=no"])
        .stdin(std::process::Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

fn task_row(task: &Task) -> TaskRow {
    TaskRow {
        id: task.id.clone(),
        title: task.title.clone(),
        state: task.state.as_str().to_owned(),
        created_at: dump::iso_seconds(&task.created_at),
    }
}

fn parse_transition(entry: &EventLogEntry) -> Option<TransitionView> {
    if entry.kind != EventType::StateTransitioned {
        return None;
    }
    let pair: Vec<&str> = entry
        .content
        .strip_prefix("task state: ")?
        .split(" -> ")
        .collect();
    let [from, to] = pair.as_slice() else {
        return None;
    };
    Some(TransitionView {
        from_state: ratchet_domain::pytext::strip(from).to_owned(),
        to_state: ratchet_domain::pytext::strip(to).to_owned(),
        sequence: entry.sequence,
        at: entry.created_at.clone(),
    })
}

/// The machine-position view of one task (reference `build_task_view`).
pub fn task_view(conn: &Connection, task: &Task) -> Result<TaskView, OpsError> {
    let marker = format!("task:{}", task.id);
    let last_transition = rows::all_events(conn)?
        .iter()
        .filter(|e| e.references.contains(&marker))
        .filter_map(parse_transition)
        .next_back();
    let recorded: BTreeSet<_> = rows::evidence_for_task(conn, &task.id, None)?
        .into_iter()
        .map(|r| r.kind)
        .collect();
    let machine = TaskStateMachine::new(task.state);
    let mut edges = Vec::new();
    for edge in transitions(task.state) {
        let mut missing: Vec<&str> = machine
            .missing_evidence_for(edge.target, &recorded)
            .unwrap_or_default()
            .iter()
            .map(|k| k.as_str())
            .collect();
        missing.sort_unstable();
        edges.push(EdgeGap {
            to_state: edge.target.as_str().to_owned(),
            missing: missing.into_iter().map(str::to_owned).collect(),
        });
    }
    let pending_approval = rows::all_approvals(conn)?.iter().any(|a| {
        a.task_id.as_deref() == Some(task.id.as_str()) && a.status == ApprovalStatus::Pending
    });
    Ok(TaskView {
        task: task_row(task),
        last_transition,
        edges,
        pending_approval,
        is_terminal: machine.is_terminal(),
    })
}

/// One task's full ledger (reference `TaskLedger`): everything is a stored
/// record; nothing here mints evidence or moves the machine.
#[derive(Debug, Clone)]
pub struct TaskLedger {
    pub task: Task,
    pub view: TaskView,
    pub transitions: Vec<TransitionView>,
    pub evidence: Vec<EvidenceRecord>,
    pub approvals: Vec<Approval>,
    pub artifacts: Vec<Artifact>,
}

impl TaskLedger {
    /// The `ratchet inspect --json` payload (reference `ledger_payload`).
    pub fn payload(&self) -> Json {
        let transition = |t: &TransitionView| {
            Json::object(vec![
                ("from", Json::str(&t.from_state)),
                ("to", Json::str(&t.to_state)),
                ("sequence", t.sequence.map_or(Json::Null, Json::int)),
                ("at", Json::str(&t.at)),
            ])
        };
        Json::object(vec![
            ("task", dump::task(&self.task)),
            (
                "edges",
                Json::Array(
                    self.view
                        .edges
                        .iter()
                        .map(|e| {
                            Json::object(vec![
                                ("to", Json::str(&e.to_state)),
                                (
                                    "missing",
                                    Json::Array(e.missing.iter().map(Json::str).collect()),
                                ),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "last_transition",
                self.view
                    .last_transition
                    .as_ref()
                    .map_or(Json::Null, transition),
            ),
            (
                "transitions",
                Json::Array(self.transitions.iter().map(transition).collect()),
            ),
            (
                "evidence",
                Json::Array(self.evidence.iter().map(dump::evidence).collect()),
            ),
            (
                "approvals",
                Json::Array(self.approvals.iter().map(dump::approval).collect()),
            ),
            (
                "artifacts",
                Json::Array(self.artifacts.iter().map(dump::artifact).collect()),
            ),
        ])
    }
}

/// `ratchet inspect <task>` (reference `build_task_ledger`).
pub fn inspect(root: &Path, task_id: &str) -> Result<TaskLedger, OpsError> {
    let store = open_store(root)?;
    let conn = store.conn();
    let task = resolve_task(conn, task_id)?;
    let mut view = task_view(conn, &task)?;
    // The reference composes the inspect view without approvals.
    view.pending_approval = false;
    let marker = format!("task:{}", task.id);
    let transitions = rows::all_events(conn)?
        .iter()
        .filter(|e| e.references.contains(&marker))
        .filter_map(parse_transition)
        .collect();
    Ok(TaskLedger {
        view,
        transitions,
        evidence: rows::evidence_for_task(conn, &task.id, None)?,
        approvals: rows::all_approvals(conn)?
            .into_iter()
            .filter(|a| a.task_id.as_deref() == Some(task.id.as_str()))
            .collect(),
        artifacts: rows::artifacts_for_task(conn, &task.id)?,
        task,
    })
}

/// Recent tasks (5) and the active one for `status`.
pub fn status_tasks(conn: &Connection) -> Result<(Vec<TaskRow>, Option<TaskView>), OpsError> {
    let tasks = rows::recent_tasks(conn, Some(5))?;
    let active = match tasks.iter().find(|t| t.state != TaskState::Done) {
        Some(task) => Some(task_view(conn, task)?),
        None => None,
    };
    Ok((tasks.iter().map(task_row).collect(), active))
}

/// Recent tasks for interactive views (`None` returns all tasks, newest first).
pub fn list_tasks(root: &Path, limit: Option<usize>) -> Result<Vec<TaskRow>, OpsError> {
    let store = open_store(root)?;
    Ok(rows::recent_tasks(store.conn(), limit)?
        .iter()
        .map(task_row)
        .collect())
}

/// A config with the runner grant forced to READ_ONLY (reference
/// `_planner_for` keeps a missing profile missing; `_reviewer_for` creates
/// an explicit one).
fn read_only(config: &AgentConfig, create_profile: bool) -> AgentConfig {
    let mut copy = config.clone();
    match &mut copy.runner {
        Some(profile) => profile.grant = Some(ExecutionGrantKind::ReadOnly),
        None if create_profile => {
            copy.runner = Some(RunnerAgentConfig {
                grant: Some(ExecutionGrantKind::ReadOnly),
                ..RunnerAgentConfig::default()
            })
        }
        None => {}
    }
    copy
}

struct PreparedAgents {
    implementer: Box<dyn Agent>,
    planner: Box<dyn Agent>,
    reviewer: Box<dyn Agent>,
    implementer_name: String,
    model: Option<String>,
    review_name: String,
    review_model: Option<String>,
    is_runner: bool,
    read_only_grant: bool,
    grant_name: &'static str,
}

impl PreparedAgents {
    fn borrow<'a>(&'a self, signals: &'a SignalServices<'a>) -> BuildAgents<'a> {
        BuildAgents {
            implementer: self.implementer.as_ref(),
            planner: self.planner.as_ref(),
            reviewer: self.reviewer.as_ref(),
            implementer_name: &self.implementer_name,
            model: self.model.clone(),
            review_name: &self.review_name,
            review_model: self.review_model.clone(),
            signals,
        }
    }
}

/// Run `body` with the communication seams built from CURRENT config, so a
/// corrected ratchet.yaml is what `ratchet continue` retries against.
///
/// A Room-bound task routes roles through its persisted Room's seats (a
/// rebound seat is respected); configured agents stay known senders.
fn with_signals<T>(
    config: &RatchetConfig,
    env: &dyn Env,
    root: &Path,
    room: Option<&Room>,
    body: impl FnOnce(&SignalServices<'_>) -> T,
) -> T {
    let resolver = match room {
        None => role_resolver(config),
        Some(room) => seat_resolver(room, config),
    };
    let gate = policy_gate(config);
    let factory = ConfigAgentFactory {
        config,
        env,
        root,
        model_override: None,
    };
    body(&SignalServices {
        resolver: &resolver,
        gate: &gate,
        factory: &factory,
    })
}

/// Implementer agent, its READ_ONLY planner twin, its config and resolved model.
type ImplementerParts = (Box<dyn Agent>, Box<dyn Agent>, AgentConfig, Option<String>);
/// Reviewer agent, the name its runs record, and its resolved model.
type ReviewerParts = (Box<dyn Agent>, String, Option<String>);

/// The implementer, its READ_ONLY planner twin, and the reviewer.
fn prepare_implementer(
    config: &RatchetConfig,
    env: &dyn Env,
    root: &Path,
    name: &str,
    model: Option<&str>,
) -> Result<ImplementerParts, OpsError> {
    let cfg = agent_config(config, name)?;
    let settings = resolve_settings(model, env, Some(cfg));
    let implementer = build_agent(name, &settings, cfg, root)?;
    let planner = build_agent(name, &settings, &read_only(cfg, false), root)?;
    Ok((implementer, planner, cfg.clone(), settings.model))
}

fn prepare_reviewer(
    config: &RatchetConfig,
    env: &dyn Env,
    root: &Path,
    implementer_name: &str,
    implementer_cfg: &AgentConfig,
    model: &Option<String>,
) -> Result<ReviewerParts, OpsError> {
    match &config.reviewer {
        Some(name) => {
            let cfg = agent_config(config, name)?;
            let settings = resolve_settings(None, env, Some(cfg));
            let reviewer = build_agent(name, &settings, &read_only(cfg, true), root)?;
            Ok((reviewer, name.clone(), settings.model))
        }
        None => {
            let settings = resolve_settings(model.as_deref(), env, Some(implementer_cfg));
            let reviewer = build_agent(
                implementer_name,
                &settings,
                &read_only(implementer_cfg, true),
                root,
            )?;
            Ok((reviewer, implementer_name.to_owned(), model.clone()))
        }
    }
}

fn policy(config: &RatchetConfig) -> BuildPolicy {
    BuildPolicy {
        verification: config.verification.clone(),
        direct_approval: config.approval == Some(ratchet_config::config::ApprovalMode::Direct),
        max_fix_loops: config
            .budget
            .map_or(3, |b| usize::try_from(b.max_fix_loops).unwrap_or(0)),
    }
}

fn effective_grant(cfg: &AgentConfig) -> ExecutionGrantKind {
    cfg.runner
        .as_ref()
        .and_then(|h| h.grant)
        .unwrap_or(ExecutionGrantKind::ReadOnly)
}

fn report(conn: &Connection, outcome: &BuildOutcome) -> Result<BuildReport, OpsError> {
    let ask = outcome.ask.as_ref().or(outcome.planner.as_ref());
    Ok(BuildReport {
        run: ask.map(|a| StageRun {
            agent: a.run.agent.clone(),
            run_id: a.run.id.clone(),
            status: a.run.status.as_str().to_owned(),
            output: a.response.as_ref().map(|r| r.output.clone()),
            error: a.error.clone(),
        }),
        observed_events: outcome.tool_run_ids.len(),
        diff_artifact_id: outcome.diff_artifact_id.clone(),
        attempts: outcome.attempts,
        prior_attempts: outcome.prior_attempts,
        resumed_from: outcome.resumed_from.map(|s| s.as_str().to_owned()),
        review: outcome.review.as_ref().map(|r| ReviewView {
            disposition: r.disposition.as_str().to_owned(),
            review_artifact_id: r.review_artifact_id.clone(),
            fix_packet_artifact_id: r.fix_packet_artifact_id.clone(),
            finding_count: r.finding_count,
            reason_code: r.reason_code.clone(),
        }),
        stop: outcome.stop.map(|s| s.as_str().to_owned()),
        signal_escalation_id: outcome.signal_escalation_id.clone(),
        view: task_view(conn, &outcome.task)?,
    })
}

fn runtime() -> Result<tokio::runtime::Runtime, OpsError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| OpsError::Io(format!("cannot start runtime: {e}")))
}

/// `ratchet build "<prompt>" [--agent] [--model]`.
pub fn build(
    root: &Path,
    env: &dyn Env,
    prompt: &str,
    agent: Option<&str>,
    model: Option<&str>,
) -> Result<BuildReport, OpsError> {
    let config = load_config(root)?;
    let mut store = open_store(root)?;
    if !worktree_is_clean(root) {
        return Err(config_error(
            "working tree has uncommitted changes — commit or stash them first (diff integrity)",
        ));
    }
    let chosen = match agent {
        Some(name) => name.to_owned(),
        None => {
            let mut candidates: Vec<&str> =
                config.agents.iter().map(|(n, _)| n.as_str()).collect();
            candidates.sort_unstable();
            match candidates.as_slice() {
                [] => {
                    return Err(config_error(
                        "no runner-backed agent is configured — add one to ratchet.yaml, e.g.\nagents:\n  codex: {backend: runner, adapter: codex_cli}",
                    ));
                }
                [one] => (*one).to_owned(),
                many => {
                    return Err(config_error(format!(
                        "multiple runner agents configured — pick one with --agent: {}",
                        many.join(", ")
                    )));
                }
            }
        }
    };
    let (implementer, planner, cfg, resolved_model) =
        prepare_implementer(&config, env, root, &chosen, model)?;

    let task = Task::created(&prompt.chars().take(200).collect::<String>());
    rows::insert_task(store.conn(), &task)?;
    insert_event(
        store.conn(),
        &EventLogEntry::new(
            EventType::TaskCreated,
            format!("task created for build: {}", task.title),
            vec![format!("task:{}", task.id)],
        ),
    )?;

    let (reviewer, review_name, review_model) =
        prepare_reviewer(&config, env, root, &chosen, &cfg, &resolved_model)?;
    let grant = effective_grant(&cfg);
    let prepared = PreparedAgents {
        is_runner: true,
        implementer,
        planner,
        reviewer,
        implementer_name: chosen,
        model: resolved_model,
        review_name,
        review_model,
        read_only_grant: grant == ExecutionGrantKind::ReadOnly,
        grant_name: grant.as_str(),
    };
    check_implementer(
        prepared.is_runner,
        prepared.read_only_grant,
        prepared.grant_name,
    )?;
    let request = AgentRequest {
        task_id: Some(task.id.clone()),
        ..AgentRequest::new(prompt, AgentRole::Implementer)
    };
    let runtime = runtime()?;
    let outcome = with_signals(&config, env, root, None, |signals| {
        runtime.block_on(ratchet_engine::build::run_build(
            &mut store,
            task,
            &prepared.borrow(signals),
            &request,
            root,
            &policy(&config),
        ))
    })?;
    report(store.conn(), &outcome)
}

/// Load a task by exact id or unique prefix (reference `_resolve_task`).
pub(crate) fn resolve_task(conn: &Connection, task_id: &str) -> Result<Task, OpsError> {
    if let Some(task) = rows::load_task(conn, task_id)? {
        return Ok(task);
    }
    let matches: Vec<Task> = rows::all_tasks(conn)?
        .into_iter()
        .filter(|t| t.id.starts_with(task_id))
        .collect();
    match matches.len() {
        1 => Ok(matches.into_iter().next().expect("one match")),
        0 => Err(config_error(format!("task '{task_id}' does not exist"))),
        n => Err(config_error(format!(
            "task prefix '{task_id}' is ambiguous - {n} tasks match"
        ))),
    }
}

/// `ratchet continue [task] [--settle-interrupted]`.
pub fn continue_build(
    root: &Path,
    env: &dyn Env,
    task_id: Option<&str>,
    settle: bool,
) -> Result<BuildReport, OpsError> {
    let config = load_config(root)?;
    let mut store = open_store(root)?;
    let task = match task_id {
        Some(id) => resolve_task(store.conn(), id)?,
        None => rows::recent_tasks(store.conn(), None)?
            .into_iter()
            .find(|t| t.state != TaskState::Done)
            .ok_or_else(|| config_error("no parked task to continue"))?,
    };
    if task.state == TaskState::Done {
        return Err(OpsError::Refused(format!(
            "task '{}' is already done — nothing to resume",
            task.id
        )));
    }
    if task.state == TaskState::ApprovalRequired {
        return Err(OpsError::Refused(format!(
            "task '{}' awaits human approval — 'ratchet approve {} --by <name>' closes it",
            task.id, task.id
        )));
    }
    let position = derive_position(store.conn(), &task.id)?;
    if let Some(ids) = interrupted_ids(&position).filter(|_| !settle) {
        return Err(OpsError::Refused(format!(
            "task '{}' has interrupted build-owned/delivery runs ({}) — pass --settle-interrupted to mark them cancelled and resume",
            task.id,
            ids.join(", ")
        )));
    }
    if position.needs_baseline_capture && !worktree_is_clean(root) {
        return Err(config_error(
            "working tree has uncommitted changes and no durable baseline exists — commit or stash them first (diff integrity)",
        ));
    }
    let implementer_name = position.request.implementer.clone();
    let (implementer, planner, cfg, resolved_model) = prepare_implementer(
        &config,
        env,
        root,
        &implementer_name,
        position.request.model.as_deref(),
    )?;
    let (reviewer, review_name, review_model) =
        prepare_reviewer(&config, env, root, &implementer_name, &cfg, &resolved_model)?;
    let grant = effective_grant(&cfg);
    check_implementer(
        true,
        grant == ExecutionGrantKind::ReadOnly,
        grant.as_str(),
    )?;
    let prepared = PreparedAgents {
        is_runner: true,
        implementer,
        planner,
        reviewer,
        implementer_name,
        model: resolved_model,
        review_name,
        review_model,
        read_only_grant: false,
        grant_name: grant.as_str(),
    };
    let room = match task.room_id.as_deref() {
        None => None,
        Some(room_id) => Some(
            ratchet_store::rooms::load_room(store.conn(), room_id)?.ok_or_else(|| {
                config_error(format!(
                    "task '{}' is Room-bound but Room '{room_id}' does not exist",
                    task.id
                ))
            })?,
        ),
    };
    let runtime = runtime()?;
    let outcome = with_signals(&config, env, root, room.as_ref(), |signals| {
        runtime.block_on(ratchet_engine::build::continue_build(
            &mut store,
            task,
            &prepared.borrow(signals),
            root,
            &policy(&config),
            settle,
        ))
    })?;
    report(store.conn(), &outcome)
}

/// `ratchet approve <task> --by <name>`.
pub fn approve(root: &Path, task_id: &str, by: &str) -> Result<(), OpsError> {
    let mut store = open_store(root)?;
    approve_task(&mut store, task_id, by)
        .map(|_| ())
        .map_err(|err| match err {
            BuildError::Refusal { message, .. } | BuildError::StateMachine(message) => {
                config_error(message)
            }
            other => other.into(),
        })
}
