//! The transport-independent P9 operations the server exposes (reference
//! `ratchet/server/operations.py`) next to `create_task` and `send_message`:
//! each opens the ledger for one call and answers with the reference's
//! JSON document.

use std::path::Path;

use ratchet_config::protocols::{bundled_debate, load_protocol};
use ratchet_config::{ConfigError, load_config};
use ratchet_domain::json::Json;
use ratchet_domain::records::Task;
use ratchet_domain::vocab::TaskState;
use ratchet_domain::{dump, new_id};
use ratchet_engine::build::{grant_approval, pending_approval};
use ratchet_engine::discussion::build_discussion_view;
use ratchet_engine::protocol_runner::{PrepareError, ProtocolRunner, ProtocolSpec};
use ratchet_engine::room_feed::{FeedEntry, FeedError, build_room_feed};
use ratchet_engine::room_graph::{GraphError, RoomGraph, build_room_graph};
use ratchet_engine::rooms::{self, NewRoom, create_room};
use ratchet_store::{Store, rows};

use crate::agents::adapter_profile;
use crate::messages::{insert_task, ledger, open, select_task, workspace};
use crate::tasks::{ConfigAgentFactory, policy_gate};
use crate::{Env, OpsError};

/// The server's replay window per poll (reference `events_after(limit=100)`).
pub const EVENT_PAGE: usize = 100;

/// Reference `RatchetOperations.__init__`: the workspace is initialized, its
/// configuration loads, and its ledger is migrated.
pub fn check_workspace(root: &Path) -> Result<(), OpsError> {
    open(root).map(|_| ())
}

/// `POST /tasks` (reference `RatchetOperations.create_task`).
pub fn create_task(root: &Path, title: &str) -> Result<Task, OpsError> {
    insert_task(&mut ledger(root)?, root, title)
}

/// A bare human identity (reference `by` checks).
fn bare_identity(by: &str) -> Result<(), OpsError> {
    if by.is_empty() || by.contains(':') || ratchet_domain::pytext::has_space(by) {
        return Err(OpsError::operation(
            "invalid_input",
            "by must be a bare human identity",
        ));
    }
    Ok(())
}

/// `POST /tasks/{id}/approve` (reference `RatchetOperations.approve`): the
/// task by id or unique prefix, decided as `human:<by>`.
pub fn approve(root: &Path, selector: &str, by: &str) -> Result<Task, OpsError> {
    bare_identity(by)?;
    let mut store = ledger(root)?;
    workspace(&store, root)?;
    let task = select_task(&store, selector)?;
    if task.state != TaskState::ApprovalRequired {
        return Err(OpsError::operation(
            "state_refused",
            "task is not awaiting approval",
        ));
    }
    let Some(approval) = pending_approval(&store, &task.id)? else {
        return Err(OpsError::operation(
            "state_refused",
            "task has no pending approval",
        ));
    };
    grant_approval(&mut store, &task, approval, by, true).map_err(|err| match err {
        ratchet_engine::BuildError::StateMachine(message) => OpsError::Refused(message),
        other => other.into(),
    })
}

/// `GET /status`: the workspace and its 20 most recent tasks.
pub fn status(root: &Path) -> Result<Json, OpsError> {
    let store = ledger(root)?;
    let workspace = workspace(&store, root)?;
    let tasks = rows::recent_tasks(store.conn(), Some(20))?;
    Ok(Json::object(vec![
        ("workspace", dump::workspace(&workspace)),
        ("tasks", Json::Array(tasks.iter().map(dump::task).collect())),
    ]))
}

fn feed_entry(entry: &FeedEntry) -> Json {
    Json::object(vec![
        ("at", Json::Str(dump::pydantic_ts(&entry.at))),
        ("sequence", Json::int(entry.sequence)),
        ("origin", Json::str(entry.origin)),
        ("source", Json::str(entry.source)),
        ("kind", Json::str(&entry.kind)),
        ("sender", Json::opt_str(entry.sender.as_deref())),
        ("recipient", Json::opt_str(entry.recipient.as_deref())),
        ("text", Json::str(&entry.text)),
        (
            "references",
            Json::Array(entry.references.iter().map(Json::str).collect()),
        ),
        ("entry_id", Json::str(&entry.entry_id)),
        ("reply_to_id", Json::opt_str(entry.reply_to_id.as_deref())),
    ])
}

/// An integrity failure the reference does not catch (an HTTP 500 there).
fn integrity(message: String) -> OpsError {
    OpsError::Io(message)
}

fn selected_room(store: &Store, root: &Path, selector: &str) -> Result<String, OpsError> {
    let workspace = workspace(store, root)?;
    Ok(rooms::resolve(store.conn(), &workspace.id, selector)?.id)
}

/// `GET /rooms/{selector}`: the Room and its canonical feed.
pub fn room(root: &Path, selector: &str) -> Result<Json, OpsError> {
    let store = ledger(root)?;
    let room_id = selected_room(&store, root, selector)?;
    let room = ratchet_store::rooms::load_room(store.conn(), &room_id)?
        .ok_or_else(|| OpsError::RoomLookup(format!("room '{room_id}' does not exist")))?;
    let feed = build_room_feed(store.conn(), &room_id).map_err(|err| match err {
        FeedError::Store(err) => OpsError::Store(err),
        FeedError::Integrity(message) => integrity(message),
    })?;
    Ok(Json::object(vec![
        ("room", dump::room(&room)),
        ("feed", Json::Array(feed.iter().map(feed_entry).collect())),
    ]))
}

/// `to_jsonable_python(graph)` of the Room graph's dataclasses.
fn graph_json(graph: &RoomGraph) -> Vec<(&'static str, Json)> {
    let plans = graph
        .plans
        .iter()
        .map(|chain| {
            let nodes = chain
                .nodes
                .iter()
                .map(|node| {
                    Json::object(vec![
                        ("plan", dump::artifact(&node.plan)),
                        ("edge", Json::str(node.edge.as_str())),
                        (
                            "supersedes_plan_artifact_id",
                            Json::opt_str(node.supersedes_plan_artifact_id.as_deref()),
                        ),
                        (
                            "freeze_record_id",
                            Json::opt_str(node.freeze_record_id.as_deref()),
                        ),
                        ("frozen_by", Json::opt_str(node.frozen_by.as_deref())),
                        (
                            "source_message_id",
                            Json::opt_str(node.source_message_id.as_deref()),
                        ),
                        (
                            "source_run_id",
                            Json::opt_str(node.source_run_id.as_deref()),
                        ),
                        ("decision_id", Json::opt_str(node.decision_id.as_deref())),
                        (
                            "signal_message_id",
                            Json::opt_str(node.signal_message_id.as_deref()),
                        ),
                        (
                            "reply_message_id",
                            Json::opt_str(node.reply_message_id.as_deref()),
                        ),
                    ])
                })
                .collect();
            Json::object(vec![
                ("task_id", Json::str(&chain.task_id)),
                ("nodes", Json::Array(nodes)),
            ])
        })
        .collect();
    let decisions = graph
        .decisions
        .iter()
        .map(|node| {
            Json::object(vec![
                ("decision", dump::decision(&node.decision)),
                ("source_reply", dump::message(&node.source_reply)),
                (
                    "superseded_by",
                    Json::opt_str(node.superseded_by.as_deref()),
                ),
            ])
        })
        .collect();
    let findings = graph
        .findings
        .iter()
        .map(|node| {
            Json::object(vec![
                ("finding", dump::finding(&node.finding)),
                ("review_artifact", dump::artifact(&node.review_artifact)),
                ("review_run", dump::run(&node.review_run)),
            ])
        })
        .collect();
    vec![
        ("room", dump::room(&graph.room)),
        ("plans", Json::Array(plans)),
        ("decisions", Json::Array(decisions)),
        ("findings", Json::Array(findings)),
    ]
}

/// `GET /rooms/{selector}/graph`: the `ratchet.room.graph.v1` document.
pub fn room_graph(root: &Path, selector: &str) -> Result<Json, OpsError> {
    let store = ledger(root)?;
    let room_id = selected_room(&store, root, selector)?;
    let graph = build_room_graph(store.conn(), &room_id).map_err(|err| match err {
        GraphError::Store(err) => OpsError::Store(err),
        GraphError::Integrity(message) => integrity(message),
    })?;
    let mut pairs = vec![("version", Json::str("ratchet.room.graph.v1"))];
    pairs.extend(graph_json(&graph));
    Ok(Json::object(pairs))
}

/// `GET /agents`: every configured agent by name, its adapter, execution
/// family and declared runner capabilities.
pub fn agents(root: &Path) -> Result<Json, OpsError> {
    let config = load_config(root)?;
    let mut agents: Vec<_> = config.agents.iter().collect();
    agents.sort_by(|a, b| a.0.cmp(&b.0));
    let mut rows = Vec::new();
    for (name, cfg) in agents {
        let Some((backend, capabilities)) = adapter_profile(&cfg.adapter) else {
            return Err(OpsError::UnknownAdapter(format!(
                "unknown agent adapter '{}'",
                cfg.adapter
            )));
        };
        if backend != cfg.backend {
            return Err(ConfigError(format!("agent '{name}' has a backend mismatch")).into());
        }
        let mut capabilities: Vec<&str> = capabilities.iter().map(|c| c.as_str()).collect();
        capabilities.sort_unstable();
        rows.push(Json::object(vec![
            ("name", Json::str(name)),
            ("adapter", Json::str(&cfg.adapter)),
            ("backend", Json::str(cfg.backend.as_str())),
            (
                "capabilities",
                Json::Array(capabilities.into_iter().map(Json::str).collect()),
            ),
        ]));
    }
    Ok(Json::Array(rows))
}

/// `GET /events`: up to [`EVENT_PAGE`] events after `last_sequence`.
pub fn events_after(root: &Path, last_sequence: i64) -> Result<Vec<Json>, OpsError> {
    let store = ledger(root)?;
    Ok(rows::events_after(store.conn(), last_sequence, EVENT_PAGE)?
        .iter()
        .map(dump::event)
        .collect())
}

/// `POST /discussions` (reference `RatchetOperations.start_discussion`): a
/// bounded discussion over the bundled debate or a workspace protocol file,
/// run to its stop in a fresh Room; the `ratchet.discussion.v1` view.
pub async fn start_discussion(
    root: &Path,
    env: &dyn Env,
    topic: &str,
    protocol: Option<&str>,
) -> Result<Json, OpsError> {
    if ratchet_domain::pytext::is_blank(topic) {
        return Err(OpsError::operation(
            "invalid_input",
            "topic must not be empty",
        ));
    }
    let config = load_config(root)?;
    let definition = match protocol {
        None => bundled_debate(),
        Some(relative) => {
            let base = std::fs::canonicalize(root)
                .map_err(|e| OpsError::Io(format!("cannot resolve workspace path: {e}")))?;
            let path = std::fs::canonicalize(root.join(relative))
                .ok()
                .filter(|path| path.starts_with(&base) && path.is_file());
            let Some(path) = path else {
                return Err(OpsError::operation(
                    "invalid_input",
                    "protocol must be a file within the workspace",
                ));
            };
            load_protocol(&path).map_err(|err| ConfigError(err.to_string()))?
        }
    };
    let missing: Vec<&str> = definition
        .participants
        .iter()
        .map(|p| p.role.as_str())
        .filter(|role| !config.roles.iter().any(|(r, _)| r == role))
        .collect();
    if !missing.is_empty() {
        return Err(OpsError::operation(
            "invalid_input",
            format!("missing role bindings: {}", missing.join(", ")),
        ));
    }
    let mut store = ledger(root)?;
    let workspace = workspace(&store, root)?;
    let factory = ConfigAgentFactory {
        config: &config,
        env,
        root,
        model_override: None,
    };
    let gate = policy_gate(&config);
    let runner = ProtocolRunner {
        factory: &factory,
        bindings: &factory,
        gate: &gate,
    };
    let room_id = new_id();
    let spec = ProtocolSpec {
        definition: &definition,
        execution_key: new_id(),
        topic: topic.to_owned(),
        room_id: Some(room_id.clone()),
        task_id: None,
    };
    let execution = runner.prepare(&spec).map_err(|err| match err {
        PrepareError::Policy(refusal) => OpsError::Refused(refusal.to_string()),
        PrepareError::Input(message) => OpsError::Refused(message),
    })?;
    let bindings: Vec<(String, String)> = definition
        .participants
        .iter()
        .filter_map(|p| {
            config
                .roles
                .iter()
                .find(|(r, _)| r == p.role.as_str())
                .cloned()
        })
        .collect();
    let known: Vec<String> = config.agents.iter().map(|(n, _)| n.clone()).collect();
    let name: String = topic.chars().take(200).collect();
    create_room(
        &mut store,
        &workspace,
        &NewRoom {
            name: &name,
            bindings: &bindings,
            known_agents: &known,
            disambiguate_name: true,
            room_id: Some(room_id),
            attached_execution: Some(&execution),
        },
    )?;
    runner.resume(&mut store, &execution.id).await?;
    Ok(build_discussion_view(store.conn(), &execution)?.to_json())
}
