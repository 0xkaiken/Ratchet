//! The R8 endpoint additions (plan §5): JSON documents for the operations
//! the reference never put on the wire. They have no reference contract,
//! so their shapes follow the existing dumps (`ratchet_domain::dump`) and
//! the `ratchet-api` DTOs. Lookups that name nothing are `not_found`.

use std::path::{Path, PathBuf};

use ratchet_domain::dump;
use ratchet_domain::json::Json;
use ratchet_domain::vocab::AgentRole;
use ratchet_store::rows;
use serde::Serialize;

use crate::messages::ledger;
use crate::room_exchange::RoomExchange;
use crate::rooms::RoomState;
use crate::{Env, OpsError};

/// A `ratchet-api` DTO as a `Json` document (`serde_json` sorts the keys).
fn api_json(value: &impl Serialize) -> Json {
    fn convert(value: serde_json::Value) -> Json {
        match value {
            serde_json::Value::Null => Json::Null,
            serde_json::Value::Bool(b) => Json::Bool(b),
            serde_json::Value::Number(n) => match n.as_f64() {
                Some(f) if !n.is_i64() && !n.is_u64() => Json::Float(f),
                _ => Json::Int(n.to_string()),
            },
            serde_json::Value::String(s) => Json::Str(s),
            serde_json::Value::Array(items) => {
                Json::Array(items.into_iter().map(convert).collect())
            }
            serde_json::Value::Object(map) => {
                Json::Object(map.into_iter().map(|(k, v)| (k, convert(v))).collect())
            }
        }
    }
    serde_json::to_value(value).map_or(Json::Null, convert)
}

fn not_found(message: impl Into<String>) -> OpsError {
    OpsError::operation("not_found", message)
}

/// One id or unique id prefix among `ids`.
fn unique<'a>(
    what: &str,
    selector: &str,
    ids: impl Iterator<Item = &'a str>,
) -> Result<String, OpsError> {
    let matches: Vec<&str> = ids.filter(|id| id.starts_with(selector)).collect();
    if let Some(exact) = matches.iter().find(|id| **id == selector) {
        return Ok((*exact).to_owned());
    }
    match matches.as_slice() {
        [one] if !selector.is_empty() => Ok((*one).to_owned()),
        [] | [_] => Err(not_found(format!("{what} '{selector}' does not exist"))),
        _ => Err(OpsError::operation(
            "invalid_input",
            format!("{what} prefix '{selector}' is ambiguous"),
        )),
    }
}

/// `GET /v1/status/report`: the `ratchet status` report (`StatusReport`),
/// whose agent rows say whether each agent's key is configured in this
/// process's environment (never the key).
pub fn status_report(root: &Path, env: &dyn Env) -> Result<Json, OpsError> {
    Ok(api_json(&crate::status(root, env)?))
}

/// Read an agent's model catalog without starting a model run.
pub async fn agent_models(
    root: &Path,
    env: &(dyn Env + Sync),
    agent: &str,
) -> Result<Json, OpsError> {
    Ok(api_json(&crate::models::list(root, env, agent).await?))
}

pub async fn agent_mcp_servers(root: &Path, agent: &str) -> Result<Json, OpsError> {
    Ok(api_json(&crate::mcp::registered(root, agent).await?))
}

/// `GET /v1/history`: the `limit` most recent runs, newest first.
pub fn history(root: &Path, limit: usize) -> Result<Json, OpsError> {
    Ok(Json::Array(
        crate::history(root, limit)?.iter().map(dump::run).collect(),
    ))
}

/// `GET /v1/runs/{id}`: one run with its artifacts and events.
pub fn run(root: &Path, run_id: &str) -> Result<Json, OpsError> {
    let Some(detail) = crate::run_detail(root, run_id)? else {
        return Err(not_found(format!("run '{run_id}' does not exist")));
    };
    Ok(Json::object(vec![
        ("run", dump::run(&detail.run)),
        (
            "artifacts",
            Json::Array(detail.artifacts.iter().map(dump::artifact).collect()),
        ),
        (
            "events",
            Json::Array(detail.events.iter().map(dump::event).collect()),
        ),
    ]))
}

/// `GET /v1/tasks/{id}`: the `ratchet inspect --json` document.
pub fn task(root: &Path, selector: &str) -> Result<Json, OpsError> {
    let task_id = {
        let store = ledger(root)?;
        let tasks = rows::all_tasks(store.conn())?;
        unique("task", selector, tasks.iter().map(|t| t.id.as_str()))?
    };
    Ok(crate::inspect(root, &task_id)?.payload())
}

/// `GET /v1/decisions/{id}/why`: the `ratchet.decision.provenance.v1` document.
pub fn why(root: &Path, selector: &str) -> Result<Json, OpsError> {
    let decision_id = {
        let store = ledger(root)?;
        let ids = match rows::load_decision(store.conn(), selector)? {
            Some(exact) => vec![exact.id],
            None => rows::decisions_with_prefix(store.conn(), selector)?
                .into_iter()
                .map(|d| d.id)
                .collect(),
        };
        unique("decision", selector, ids.iter().map(String::as_str))?
    };
    crate::why(root, &decision_id)
}

/// `GET /v1/discussions`: the recent discussions' views, newest first.
pub fn discussions(root: &Path) -> Result<Json, OpsError> {
    Ok(Json::Array(
        crate::status_discussions(root)?
            .iter()
            .map(|view| view.to_json())
            .collect(),
    ))
}

/// `GET /v1/discussions/{id}`: the `ratchet.discussion.v1` view.
pub fn discussion(root: &Path, selector: &str) -> Result<Json, OpsError> {
    let outcome = crate::inspect_discussion(root, selector)?;
    match &outcome.view.error {
        Some((_, message)) => Err(not_found(message.clone())),
        None => Ok(outcome.view.to_json()),
    }
}

fn room_state(state: &RoomState) -> Json {
    Json::object(vec![
        ("room", dump::room(&state.room)),
        ("current", Json::Bool(state.current)),
    ])
}

/// `GET /v1/rooms`.
pub fn rooms(root: &Path) -> Result<Json, OpsError> {
    Ok(Json::Array(
        crate::list_rooms(root)?.iter().map(room_state).collect(),
    ))
}

/// `POST /v1/rooms`.
pub fn create_room(root: &Path, name: &str) -> Result<Json, OpsError> {
    Ok(dump::room(&crate::create_room(root, name)?))
}

/// `POST /v1/rooms/{selector}/resume`: the Room and its canonical feed.
pub fn resume_room(root: &Path, selector: &str) -> Result<Json, OpsError> {
    let (room, _) = crate::resume_room(root, selector)?;
    crate::operations::room(root, &room.id)
}

/// `POST /v1/rooms/{selector}/close`.
pub fn close_room(root: &Path, selector: &str) -> Result<Json, OpsError> {
    Ok(dump::room(&crate::close_room(root, selector)?))
}

/// `POST /v1/rooms/{selector}/seats`.
pub fn bind_seat(
    root: &Path,
    selector: &str,
    role: &str,
    agent: &str,
    model: Option<&str>,
) -> Result<Json, OpsError> {
    Ok(room_state(&crate::bind_room(
        root, selector, role, agent, model,
    )?))
}

/// `POST /v1/rooms/{selector}/freeze`.
pub fn freeze_room(
    root: &Path,
    env: &dyn Env,
    args: &crate::FreezeArgs<'_>,
) -> Result<Json, OpsError> {
    let outcome = crate::freeze_room(root, env, args)?;
    Ok(Json::object(vec![
        ("room", dump::room(&outcome.room)),
        ("task", dump::task(&outcome.task)),
        ("plan_artifact", dump::artifact(&outcome.plan_artifact)),
        ("freeze_record", dump::artifact(&outcome.freeze_record)),
        ("implementer", Json::str(&outcome.implementer)),
        (
            "superseded_plan_artifact_id",
            Json::opt_str(outcome.superseded_plan_artifact_id.as_deref()),
        ),
    ]))
}

// ---------------------------------------------------------------------------
// Long-running operations (run in the background by the server)
// ---------------------------------------------------------------------------

/// `ask`: the `AskReport`. A failed agent call is a result (the run is
/// recorded as failed), not an operation failure.
pub async fn ask(
    root: &Path,
    env: &dyn Env,
    agent: &str,
    prompt: &str,
    role: AgentRole,
    model: Option<&str>,
) -> Result<Json, OpsError> {
    Ok(api_json(
        &crate::ask(root, env, agent, prompt, role, model).await?,
    ))
}

/// `build`: the `BuildReport`.
pub fn build(
    root: &Path,
    env: &dyn Env,
    prompt: &str,
    agent: Option<&str>,
    model: Option<&str>,
) -> Result<Json, OpsError> {
    Ok(api_json(&crate::build(root, env, prompt, agent, model)?))
}

/// The full id of the task `continue` names, checked before it starts.
pub fn continue_target(root: &Path, selector: &str) -> Result<String, OpsError> {
    let store = ledger(root)?;
    let tasks = rows::all_tasks(store.conn())?;
    unique("task", selector, tasks.iter().map(|t| t.id.as_str()))
}

/// `continue`: the `BuildReport`.
pub fn continue_build(
    root: &Path,
    env: &dyn Env,
    task_id: Option<&str>,
    settle: bool,
) -> Result<Json, OpsError> {
    Ok(api_json(&crate::continue_build(
        root, env, task_id, settle,
    )?))
}

fn exchange(exchange: &RoomExchange) -> Vec<(&'static str, Json)> {
    vec![
        ("room", dump::room(&exchange.room)),
        ("role", Json::str(&exchange.role)),
        ("agent", Json::str(&exchange.agent)),
        ("request", dump::message(&exchange.request)),
        ("reply", dump::message(&exchange.reply)),
    ]
}

/// `room-ask`: the request/reply exchange.
pub async fn room_ask(
    root: &Path,
    env: &dyn Env,
    target: &str,
    prompt: &str,
    by: &str,
    room: Option<&str>,
    model: Option<&str>,
) -> Result<Json, OpsError> {
    let done = crate::room_ask(root, env, target, prompt, by, room, model).await?;
    Ok(Json::object(exchange(&done)))
}

/// `room-decide`: the exchange and the promoted decision (`null` when the
/// reply carried no valid decision).
pub async fn room_decide(
    root: &Path,
    env: &dyn Env,
    target: &str,
    question: &str,
    by: &str,
    room: Option<&str>,
    model: Option<&str>,
) -> Result<Json, OpsError> {
    let (done, decision) = crate::room_decide(root, env, target, question, by, room, model).await?;
    let mut pairs = exchange(&done);
    pairs.push((
        "decision",
        decision.as_ref().map_or(Json::Null, dump::decision),
    ));
    Ok(Json::object(pairs))
}

/// A protocol file inside the workspace (the `POST /discussions` rule).
pub fn workspace_protocol(root: &Path, relative: &str) -> Result<PathBuf, OpsError> {
    let base = std::fs::canonicalize(root)
        .map_err(|e| OpsError::Io(format!("cannot resolve workspace path: {e}")))?;
    std::fs::canonicalize(root.join(relative))
        .ok()
        .filter(|path| path.starts_with(&base) && path.is_file())
        .ok_or_else(|| {
            OpsError::operation(
                "invalid_input",
                "protocol must be a file within the workspace",
            )
        })
}

/// `discuss`: start (topic, optional workspace protocol) or resume a
/// discussion; the `ratchet.discussion.v1` view, whose own `error` reports a
/// discussion that could not run.
pub async fn discuss(
    root: &Path,
    env: &dyn Env,
    topic: Option<&str>,
    protocol: Option<&Path>,
    resume: Option<&str>,
) -> Result<Json, OpsError> {
    let outcome = crate::discuss(root, env, topic, protocol, resume).await?;
    Ok(outcome.view.to_json())
}
