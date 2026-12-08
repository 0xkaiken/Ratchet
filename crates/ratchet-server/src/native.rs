//! The R8 endpoint additions (native-only, plan §5): the rest of
//! `ratchet-ops` for the desktop app. Reads and Room commands answer
//! synchronously with the P9 refusal mapping. Long-running operations
//! validate their request, answer `202 {operation_id, task_id}` and run in
//! the background; `GET /v1/operations/{id}` holds the outcome for the
//! server's lifetime, and progress is on the event stream.

use std::future::Future;
use std::sync::Mutex;

use axum::body::Bytes;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use ratchet_domain::json::Json;
use ratchet_domain::vocab::AgentRole;
use ratchet_ops::{OpsError, ProcessEnv, native};

use crate::request::{self, Field};
use crate::{
    Shared, blocking, json, no_route, refusal, refusal_parts, rejection, respond, take, validated,
};

#[derive(Debug)]
enum Outcome {
    Running,
    Succeeded(Json),
    /// `{status, code, message}`: what the request would have answered.
    Failed(Json),
}

#[derive(Debug)]
struct Operation {
    id: String,
    kind: &'static str,
    task_id: Option<String>,
    outcome: Outcome,
}

impl Operation {
    fn to_json(&self) -> Json {
        let (status, result, error) = match &self.outcome {
            Outcome::Running => ("running", Json::Null, Json::Null),
            Outcome::Succeeded(result) => ("succeeded", result.clone(), Json::Null),
            Outcome::Failed(error) => ("failed", Json::Null, error.clone()),
        };
        Json::object(vec![
            ("operation_id", Json::str(&self.id)),
            ("kind", Json::str(self.kind)),
            ("task_id", Json::opt_str(self.task_id.as_deref())),
            ("status", Json::str(status)),
            ("result", result),
            ("error", error),
        ])
    }
}

/// Every operation started by this server, oldest first.
#[derive(Debug, Default)]
pub(crate) struct Operations(Mutex<Vec<Operation>>);

impl Operations {
    fn with<T>(&self, f: impl FnOnce(&mut Vec<Operation>) -> T) -> T {
        let mut entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut entries)
    }

    fn finish(&self, id: &str, outcome: Result<Json, OpsError>) {
        let outcome = match outcome {
            Ok(result) => Outcome::Succeeded(result),
            Err(err) => Outcome::Failed(failure(&err)),
        };
        self.with(|entries| {
            if let Some(op) = entries.iter_mut().find(|op| op.id == id) {
                op.outcome = outcome;
            }
        });
    }
}

fn failure(err: &OpsError) -> Json {
    let (status, code, message) = refusal_parts(err).unwrap_or((
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal",
        err.to_string(),
    ));
    Json::object(vec![
        ("status", Json::int(i64::from(status.as_u16()))),
        ("code", Json::str(code)),
        ("message", Json::str(message)),
    ])
}

/// Register an operation, run `work` on a blocking thread, answer `202`.
fn start(
    state: &Shared,
    kind: &'static str,
    task_id: Option<String>,
    work: impl FnOnce() -> Result<Json, OpsError> + Send + 'static,
) -> Response {
    let id = ratchet_domain::ids::new_id();
    state.operations.with(|entries| {
        entries.push(Operation {
            id: id.clone(),
            kind,
            task_id: task_id.clone(),
            outcome: Outcome::Running,
        });
    });
    let shared = state.0.clone();
    let running = id.clone();
    tokio::task::spawn_blocking(move || {
        let outcome = work();
        shared.operations.finish(&running, outcome);
    });
    json(
        StatusCode::ACCEPTED,
        &Json::object(vec![
            ("operation_id", Json::str(id)),
            ("task_id", Json::opt_str(task_id.as_deref())),
        ]),
    )
}

/// Drive an async operation to completion on this blocking thread.
fn on_runtime<F: Future<Output = Result<Json, OpsError>>>(
    work: impl FnOnce() -> F,
) -> Result<Json, OpsError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| OpsError::Io(format!("cannot start runtime: {err}")))?
        .block_on(work())
}

fn fields(
    headers: &HeaderMap,
    bytes: &Bytes,
    spec: &[(&str, Field)],
) -> Result<std::vec::IntoIter<Option<String>>, request::Rejection> {
    validated(headers, bytes, spec).map(Vec::into_iter)
}

// ---------------------------------------------------------------------------
// Reads

pub(crate) async fn agent_models(State(state): Shared, Path(agent): Path<String>) -> Response {
    respond(
        StatusCode::OK,
        native::agent_models(&state.root, &ProcessEnv, &agent).await,
    )
}
// ---------------------------------------------------------------------------

pub(crate) async fn agent_mcp_servers(State(state): Shared, Path(agent): Path<String>) -> Response {
    respond(
        StatusCode::OK,
        native::agent_mcp_servers(&state.root, &agent).await,
    )
}

pub(crate) async fn status_report(State(state): Shared) -> Response {
    let root = state.root.clone();
    respond(
        StatusCode::OK,
        blocking(move || native::status_report(&root, &ProcessEnv)).await,
    )
}

pub(crate) async fn history(State(state): Shared, request: Request) -> Response {
    let limit = match request::history_limit(request.uri().query()) {
        Ok(limit) => limit,
        Err(err) => return rejection(err),
    };
    let root = state.root.clone();
    respond(
        StatusCode::OK,
        blocking(move || native::history(&root, limit)).await,
    )
}

/// A `GET` of one selected record; an empty selector matches no route.
async fn read(
    state: &Shared,
    selector: String,
    read: fn(&std::path::Path, &str) -> Result<Json, OpsError>,
) -> Response {
    if selector.is_empty() {
        return no_route();
    }
    let root = state.root.clone();
    respond(
        StatusCode::OK,
        blocking(move || read(&root, &selector)).await,
    )
}

pub(crate) async fn run(state: Shared, Path(run_id): Path<String>) -> Response {
    read(&state, run_id, native::run).await
}

pub(crate) async fn task(state: Shared, Path(task_id): Path<String>) -> Response {
    read(&state, task_id, native::task).await
}

pub(crate) async fn why(state: Shared, Path(decision_id): Path<String>) -> Response {
    read(&state, decision_id, native::why).await
}

pub(crate) async fn discussions(State(state): Shared) -> Response {
    let root = state.root.clone();
    respond(
        StatusCode::OK,
        blocking(move || native::discussions(&root)).await,
    )
}

pub(crate) async fn discussion(state: Shared, Path(execution_id): Path<String>) -> Response {
    read(&state, execution_id, native::discussion).await
}

pub(crate) async fn operations(State(state): Shared) -> Response {
    let listed = state
        .operations
        .with(|entries| entries.iter().map(Operation::to_json).collect());
    json(StatusCode::OK, &Json::Array(listed))
}

pub(crate) async fn operation(State(state): Shared, Path(id): Path<String>) -> Response {
    let found = state.operations.with(|entries| {
        entries
            .iter()
            .find(|op| op.id == id)
            .map(Operation::to_json)
    });
    match found {
        Some(op) => json(StatusCode::OK, &op),
        None => refusal(&OpsError::Operation {
            code: "not_found",
            message: format!("operation '{id}' does not exist"),
        }),
    }
}

// ---------------------------------------------------------------------------
// Rooms
// ---------------------------------------------------------------------------

pub(crate) async fn rooms(State(state): Shared) -> Response {
    let root = state.root.clone();
    respond(StatusCode::OK, blocking(move || native::rooms(&root)).await)
}

pub(crate) async fn create_room(
    State(state): Shared,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    let mut values = match fields(&headers, &bytes, &[("name", Field::Str)]) {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let name = take(&mut values).unwrap_or_default();
    let root = state.root.clone();
    respond(
        StatusCode::CREATED,
        blocking(move || native::create_room(&root, &name)).await,
    )
}

pub(crate) async fn resume_room(state: Shared, Path(selector): Path<String>) -> Response {
    read(&state, selector, native::resume_room).await
}

pub(crate) async fn close_room(state: Shared, Path(selector): Path<String>) -> Response {
    read(&state, selector, native::close_room).await
}

pub(crate) async fn bind_seat(
    State(state): Shared,
    Path(selector): Path<String>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    if selector.is_empty() {
        return no_route();
    }
    let spec = [
        ("role", Field::Str),
        ("agent", Field::Str),
        ("model", Field::OptStr),
    ];
    let mut values = match fields(&headers, &bytes, &spec) {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let (role, agent) = (
        take(&mut values).unwrap_or_default(),
        take(&mut values).unwrap_or_default(),
    );
    let model = take(&mut values);
    let root = state.root.clone();
    respond(
        StatusCode::OK,
        blocking(move || native::bind_seat(&root, &selector, &role, &agent, model.as_deref()))
            .await,
    )
}

pub(crate) async fn freeze_room(
    State(state): Shared,
    Path(selector): Path<String>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    if selector.is_empty() {
        return no_route();
    }
    let spec = [
        ("by", Field::Str),
        ("from_message", Field::Str),
        ("supersedes", Field::OptStr),
        ("title", Field::OptStr),
    ];
    let mut values = match fields(&headers, &bytes, &spec) {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let (by, from_message, supersedes, title) = (
        take(&mut values).unwrap_or_default(),
        take(&mut values).unwrap_or_default(),
        take(&mut values),
        take(&mut values),
    );
    let root = state.root.clone();
    let outcome = blocking(move || {
        native::freeze_room(
            &root,
            &ProcessEnv,
            &ratchet_ops::FreezeArgs {
                selector: &selector,
                by: &by,
                from_message: &from_message,
                supersedes: supersedes.as_deref(),
                title: title.as_deref(),
            },
        )
    })
    .await;
    respond(StatusCode::OK, outcome)
}

// ---------------------------------------------------------------------------
// Long-running operations
// ---------------------------------------------------------------------------

pub(crate) async fn ask(state: Shared, headers: HeaderMap, bytes: Bytes) -> Response {
    let spec = [
        ("agent", Field::Str),
        ("prompt", Field::Str),
        ("role", Field::Role),
        ("model", Field::OptStr),
    ];
    let mut values = match fields(&headers, &bytes, &spec) {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let (agent, prompt) = (
        take(&mut values).unwrap_or_default(),
        take(&mut values).unwrap_or_default(),
    );
    let role = take(&mut values)
        .and_then(|r| AgentRole::parse(&r))
        .unwrap_or(AgentRole::Researcher);
    let model = take(&mut values);
    let root = state.root.clone();
    start(&state, "ask", None, move || {
        on_runtime(|| native::ask(&root, &ProcessEnv, &agent, &prompt, role, model.as_deref()))
    })
}

pub(crate) async fn build(state: Shared, headers: HeaderMap, bytes: Bytes) -> Response {
    let spec = [
        ("prompt", Field::Str),
        ("agent", Field::OptStr),
        ("model", Field::OptStr),
    ];
    let mut values = match fields(&headers, &bytes, &spec) {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let prompt = take(&mut values).unwrap_or_default();
    let (agent, model) = (take(&mut values), take(&mut values));
    let root = state.root.clone();
    start(&state, "build", None, move || {
        native::build(
            &root,
            &ProcessEnv,
            &prompt,
            agent.as_deref(),
            model.as_deref(),
        )
    })
}

pub(crate) async fn continue_build(state: Shared, headers: HeaderMap, bytes: Bytes) -> Response {
    let spec = [
        ("task_id", Field::OptStr),
        ("settle_interrupted", Field::Bool),
    ];
    let mut values = match fields(&headers, &bytes, &spec) {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let selector = take(&mut values);
    let settle = take(&mut values).as_deref() == Some("true");
    let task_id = match selector {
        None => None,
        Some(selector) => {
            let root = state.root.clone();
            match blocking(move || native::continue_target(&root, &selector)).await {
                Ok(task_id) => Some(task_id),
                Err(err) => return refusal(&err),
            }
        }
    };
    let root = state.root.clone();
    let target = task_id.clone();
    start(&state, "continue", task_id, move || {
        native::continue_build(&root, &ProcessEnv, target.as_deref(), settle)
    })
}

pub(crate) async fn discuss(state: Shared, headers: HeaderMap, bytes: Bytes) -> Response {
    let spec = [
        ("topic", Field::OptStr),
        ("protocol", Field::OptStr),
        ("resume", Field::OptStr),
    ];
    let mut values = match fields(&headers, &bytes, &spec) {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let (topic, protocol, resume) = (take(&mut values), take(&mut values), take(&mut values));
    let protocol = match protocol {
        None => None,
        Some(relative) => match native::workspace_protocol(&state.root, &relative) {
            Ok(path) => Some(path),
            Err(err) => return refusal(&err),
        },
    };
    let root = state.root.clone();
    start(&state, "discuss", None, move || {
        on_runtime(|| {
            native::discuss(
                &root,
                &ProcessEnv,
                topic.as_deref(),
                protocol.as_deref(),
                resume.as_deref(),
            )
        })
    })
}

/// `room-ask` and `room-decide` share their request shape.
fn room_request(
    headers: &HeaderMap,
    bytes: &Bytes,
    text: &'static str,
) -> Result<[Option<String>; 5], request::Rejection> {
    let spec = [
        ("target", Field::Str),
        (text, Field::Str),
        ("by", Field::Str),
        ("room", Field::OptStr),
        ("model", Field::OptStr),
    ];
    let mut values = fields(headers, bytes, &spec)?;
    Ok([
        take(&mut values),
        take(&mut values),
        take(&mut values),
        take(&mut values),
        take(&mut values),
    ])
}

pub(crate) async fn room_ask(state: Shared, headers: HeaderMap, bytes: Bytes) -> Response {
    let [target, prompt, by, room, model] = match room_request(&headers, &bytes, "prompt") {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let root = state.root.clone();
    start(&state, "room-ask", None, move || {
        on_runtime(|| {
            native::room_ask(
                &root,
                &ProcessEnv,
                target.as_deref().unwrap_or_default(),
                prompt.as_deref().unwrap_or_default(),
                by.as_deref().unwrap_or_default(),
                room.as_deref(),
                model.as_deref(),
            )
        })
    })
}

pub(crate) async fn room_decide(state: Shared, headers: HeaderMap, bytes: Bytes) -> Response {
    let [target, question, by, room, model] = match room_request(&headers, &bytes, "question") {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let root = state.root.clone();
    start(&state, "room-decide", None, move || {
        on_runtime(|| {
            native::room_decide(
                &root,
                &ProcessEnv,
                target.as_deref().unwrap_or_default(),
                question.as_deref().unwrap_or_default(),
                by.as_deref().unwrap_or_default(),
                room.as_deref(),
                model.as_deref(),
            )
        })
    })
}
