//! Loopback REST + WebSocket server over `ratchet-ops` (reference
//! `ratchet/server/app.py`, SPEC §27 P9): one initialized workspace behind a
//! bearer token, the P9 endpoints under `/v1`, and a replayable event
//! stream. [`sidecar`] serves the same app to the desktop shell, and the
//! R8 additions (`native`) put the rest of `ratchet-ops` on the wire.

mod native;
mod pyjson;
mod request;
pub mod sidecar;

use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::extract::{FromRequestParts, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use ratchet_domain::dump;
use ratchet_domain::json::Json;
use ratchet_ops::{HumanMessage, OpsError, ProcessEnv, operations};

use crate::request::{Field, Rejection};

const EVENTS_WS: &str = "/v1/events/ws";
/// How long the event stream waits for client input between polls.
const POLL: Duration = Duration::from_millis(250);

#[derive(Debug)]
struct AppState {
    root: PathBuf,
    /// The exact `Authorization` value every request must carry.
    expected: String,
    operations: native::Operations,
}

impl AppState {
    fn new(root: PathBuf, token: &str) -> Arc<AppState> {
        Arc::new(AppState {
            root,
            expected: format!("Bearer {token}"),
            operations: native::Operations::default(),
        })
    }
}

type Shared = State<Arc<AppState>>;

/// The bind address `ratchet serve --host` names: an IP address on the
/// loopback interface (reference `ipaddress.ip_address(host).is_loopback`).
pub fn loopback_host(host: &str) -> Result<IpAddr, String> {
    // Python accepts an IPv6 scope id; it never changes loopback-ness.
    let address = match host.split_once('%') {
        Some((base, _)) if base.contains(':') => base,
        _ => host,
    };
    let Ok(ip) = address.parse::<IpAddr>() else {
        return Err(format!(
            "{} does not appear to be an IPv4 or IPv6 address",
            ratchet_domain::pytext::repr_str(host)
        ));
    };
    let loopback = match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        // Python 3.13 judges an IPv4-mapped address by its IPv4 half.
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map_or(v6.is_loopback(), |v4| v4.is_loopback()),
    };
    if loopback {
        Ok(ip)
    } else {
        Err("server may bind only to a loopback address".to_owned())
    }
}

/// Serve `root` on `listener` until Ctrl+C.
pub async fn serve(
    listener: tokio::net::TcpListener,
    root: PathBuf,
    token: &str,
) -> std::io::Result<()> {
    axum::serve(listener, app(AppState::new(root, token)))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}

fn app(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/v1/tasks", post(create_task))
        .route("/v1/messages", post(send_message))
        .route(
            "/v1/discussions",
            post(start_discussion).get(native::discussions),
        )
        .route("/v1/rooms/{selector}", get(room))
        .route("/v1/rooms/{selector}/graph", get(room_graph))
        .route("/v1/tasks/{task_id}/approve", post(approve))
        .route("/v1/status", get(status))
        .route("/v1/agents", get(agents))
        .route("/v1/events", get(events))
        .route(EVENTS_WS, get(event_stream))
        // R8 additions (native-only).
        .route("/v1/status/report", get(native::status_report))
        .route("/v1/agents/{agent}/models", get(native::agent_models))
        .route(
            "/v1/agents/{agent}/mcp-servers",
            get(native::agent_mcp_servers),
        )
        .route("/v1/history", get(native::history))
        .route("/v1/runs/{run_id}", get(native::run))
        .route("/v1/tasks/{task_id}", get(native::task))
        .route("/v1/decisions/{decision_id}/why", get(native::why))
        .route("/v1/discussions/{execution_id}", get(native::discussion))
        .route("/v1/rooms", get(native::rooms).post(native::create_room))
        .route("/v1/rooms/{selector}/resume", post(native::resume_room))
        .route("/v1/rooms/{selector}/close", post(native::close_room))
        .route("/v1/rooms/{selector}/seats", post(native::bind_seat))
        .route("/v1/rooms/{selector}/freeze", post(native::freeze_room))
        .route("/v1/operations", get(native::operations))
        .route("/v1/operations/{operation_id}", get(native::operation))
        .route("/v1/operations/ask", post(native::ask))
        .route("/v1/operations/build", post(native::build))
        .route("/v1/operations/continue", post(native::continue_build))
        .route("/v1/operations/discuss", post(native::discuss))
        .route("/v1/operations/room-ask", post(native::room_ask))
        .route("/v1/operations/room-decide", post(native::room_decide))
        .fallback(|| async { no_route() })
        .layer(middleware::map_response(method_not_allowed))
        .layer(middleware::from_fn_with_state(state.clone(), authenticate))
        .with_state(state)
}

// ---------------------------------------------------------------------------
// Responses
// ---------------------------------------------------------------------------

fn finite(value: &Json) -> bool {
    match value {
        Json::Float(f) => f.is_finite(),
        Json::Array(items) => items.iter().all(finite),
        Json::Object(pairs) => pairs.iter().all(|(_, v)| finite(v)),
        _ => true,
    }
}

/// Starlette's `JSONResponse`: compact, non-ASCII raw; a non-finite float
/// cannot be rendered (an unhandled error there).
fn json(status: StatusCode, body: &Json) -> Response {
    if !finite(body) {
        return internal_error();
    }
    (
        status,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        )],
        body.pydantic(),
    )
        .into_response()
}

fn internal_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        )],
        "Internal Server Error",
    )
        .into_response()
}

/// `{"detail": "<text>"}` (Starlette's own HTTP errors).
fn detail_text(status: StatusCode, text: &str) -> Response {
    json(status, &Json::object(vec![("detail", Json::str(text))]))
}

/// `{"detail": {"code": ..., "message": ...}}` (the app's refusals).
fn detail(status: StatusCode, code: &str, message: &str) -> Response {
    json(
        status,
        &Json::object(vec![(
            "detail",
            Json::object(vec![
                ("code", Json::str(code)),
                ("message", Json::str(message)),
            ]),
        )]),
    )
}

fn rejection(rejection: Rejection) -> Response {
    match rejection {
        Rejection::Invalid(items) => json(
            StatusCode::UNPROCESSABLE_ENTITY,
            &Json::object(vec![("detail", Json::Array(items))]),
        ),
        Rejection::Unparsable => detail_text(
            StatusCode::BAD_REQUEST,
            "There was an error parsing the body",
        ),
        Rejection::Internal => internal_error(),
    }
}

/// The reference's `call()` mapping of operation failures to responses:
/// `(status, code, message)`, or `None` for an internal error.
fn refusal_parts(err: &OpsError) -> Option<(StatusCode, &'static str, String)> {
    match err {
        OpsError::Operation { code, message } => {
            let status = if *code == "not_found" {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::CONFLICT
            };
            Some((status, code, message.clone()))
        }
        OpsError::RoomLookup(message) => {
            Some((StatusCode::NOT_FOUND, "not_found", message.clone()))
        }
        OpsError::Config(_) | OpsError::Refused(_) => {
            Some((StatusCode::CONFLICT, "policy_refused", err.to_string()))
        }
        OpsError::UnknownAdapter(_) => Some((
            StatusCode::CONFLICT,
            "refused",
            "operation refused".to_owned(),
        )),
        err if err.is_integrity() => Some((
            StatusCode::CONFLICT,
            "refused",
            "operation refused".to_owned(),
        )),
        _ => None,
    }
}

fn refusal(err: &OpsError) -> Response {
    match refusal_parts(err) {
        Some((status, code, message)) => detail(status, code, &message),
        None => internal_error(),
    }
}

/// `POST /discussions` maps every refusal but its own to one message.
fn discussion_refusal(err: &OpsError) -> Response {
    match err {
        OpsError::Operation { code, message } => detail(StatusCode::CONFLICT, code, message),
        OpsError::Store(_) if !err.is_integrity() => internal_error(),
        OpsError::Io(_) | OpsError::Unported { .. } => internal_error(),
        _ => detail(StatusCode::CONFLICT, "refused", "discussion refused"),
    }
}

/// Run a blocking ledger operation off the async workers.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, OpsError> + Send + 'static,
) -> Result<T, OpsError> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|err| Err(OpsError::Io(format!("operation failed: {err}"))))
}

fn respond(status: StatusCode, outcome: Result<Json, OpsError>) -> Response {
    match outcome {
        Ok(body) => json(status, &body),
        Err(err) => refusal(&err),
    }
}

// ---------------------------------------------------------------------------
// Middleware
// ---------------------------------------------------------------------------

/// Constant-time comparison (reference `hmac.compare_digest`).
fn same(actual: &[u8], expected: &[u8]) -> bool {
    actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

fn authorized(headers: &HeaderMap, expected: &str) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .is_some_and(|value| same(value.as_bytes(), expected.as_bytes()))
}

fn is_upgrade(headers: &HeaderMap) -> bool {
    headers
        .get(header::UPGRADE)
        .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"websocket"))
}

/// The HTTP bearer check; WebSocket handshakes authenticate themselves.
async fn authenticate(State(state): Shared, request: Request, next: Next) -> Response {
    let handshake = request.uri().path() == EVENTS_WS && is_upgrade(request.headers());
    if handshake || authorized(request.headers(), &state.expected) {
        return next.run(request).await;
    }
    let mut response = detail(StatusCode::UNAUTHORIZED, "unauthorized", "invalid token");
    response
        .headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    response
}

/// Starlette answers a known path with the wrong method in JSON.
async fn method_not_allowed(response: Response) -> Response {
    if response.status() != StatusCode::METHOD_NOT_ALLOWED {
        return response;
    }
    let (mut parts, _) = response.into_parts();
    parts.headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(r#"{"detail":"Method Not Allowed"}"#))
}

// ---------------------------------------------------------------------------
// Endpoints
// ---------------------------------------------------------------------------

fn validated(
    headers: &HeaderMap,
    bytes: &Bytes,
    fields: &[(&str, Field)],
) -> Result<Vec<Option<String>>, Rejection> {
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok());
    let body = request::body(content_type, bytes)?;
    request::model(body.as_ref(), fields)
}

fn take(values: &mut std::vec::IntoIter<Option<String>>) -> Option<String> {
    values.next().flatten()
}

async fn create_task(State(state): Shared, headers: HeaderMap, bytes: Bytes) -> Response {
    let values = match validated(&headers, &bytes, &[("title", Field::Str)]) {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let title = take(&mut values.into_iter()).unwrap_or_default();
    let root = state.root.clone();
    let outcome = blocking(move || operations::create_task(&root, &title)).await;
    respond(StatusCode::CREATED, outcome.map(|task| dump::task(&task)))
}

async fn send_message(State(state): Shared, headers: HeaderMap, bytes: Bytes) -> Response {
    let fields = [
        ("by", Field::Str),
        ("recipient", Field::Str),
        ("content", Field::Str),
        ("room_id", Field::OptStr),
        ("task_id", Field::OptStr),
        ("type", Field::MessageType),
    ];
    let values = match validated(&headers, &bytes, &fields) {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let mut values = values.into_iter();
    let (by, recipient, content) = (
        take(&mut values).unwrap_or_default(),
        take(&mut values).unwrap_or_default(),
        take(&mut values).unwrap_or_default(),
    );
    let (room, task, kind) = (take(&mut values), take(&mut values), take(&mut values));
    let root = state.root.clone();
    let outcome = blocking(move || {
        ratchet_ops::send_message(
            &root,
            &HumanMessage {
                by: &by,
                recipient: &recipient,
                content: &content,
                room: room.as_deref(),
                task: task.as_deref(),
                kind: kind.as_deref().unwrap_or("note"),
            },
        )
    })
    .await;
    respond(StatusCode::CREATED, outcome.map(|m| dump::message(&m)))
}

async fn start_discussion(State(state): Shared, headers: HeaderMap, bytes: Bytes) -> Response {
    let fields = [("topic", Field::Str), ("protocol", Field::OptStr)];
    let values = match validated(&headers, &bytes, &fields) {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let mut values = values.into_iter();
    let (topic, protocol) = (take(&mut values).unwrap_or_default(), take(&mut values));
    let root = state.root.clone();
    // The protocol runner drives its own async runner calls.
    let outcome = blocking(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|err| OpsError::Io(format!("cannot start runtime: {err}")))?;
        runtime.block_on(operations::start_discussion(
            &root,
            &ProcessEnv,
            &topic,
            protocol.as_deref(),
        ))
    })
    .await;
    match outcome {
        Ok(view) => json(StatusCode::OK, &view),
        Err(err) => discussion_refusal(&err),
    }
}

/// Starlette path parameters match one or more characters; an empty
/// segment matches no route.
fn no_route() -> Response {
    detail_text(StatusCode::NOT_FOUND, "Not Found")
}

async fn room(State(state): Shared, Path(selector): Path<String>) -> Response {
    if selector.is_empty() {
        return no_route();
    }
    let root = state.root.clone();
    respond(
        StatusCode::OK,
        blocking(move || operations::room(&root, &selector)).await,
    )
}

async fn room_graph(State(state): Shared, Path(selector): Path<String>) -> Response {
    if selector.is_empty() {
        return no_route();
    }
    let root = state.root.clone();
    respond(
        StatusCode::OK,
        blocking(move || operations::room_graph(&root, &selector)).await,
    )
}

async fn approve(
    State(state): Shared,
    Path(task_id): Path<String>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Response {
    if task_id.is_empty() {
        return no_route();
    }
    let values = match validated(&headers, &bytes, &[("by", Field::Str)]) {
        Ok(values) => values,
        Err(err) => return rejection(err),
    };
    let by = take(&mut values.into_iter()).unwrap_or_default();
    let root = state.root.clone();
    let outcome = blocking(move || operations::approve(&root, &task_id, &by)).await;
    respond(StatusCode::OK, outcome.map(|task| dump::task(&task)))
}

async fn status(State(state): Shared) -> Response {
    let root = state.root.clone();
    respond(
        StatusCode::OK,
        blocking(move || operations::status(&root)).await,
    )
}

async fn agents(State(state): Shared) -> Response {
    let root = state.root.clone();
    respond(
        StatusCode::OK,
        blocking(move || operations::agents(&root)).await,
    )
}

async fn events(State(state): Shared, request: Request) -> Response {
    let last = match request::last_sequence(request.uri().query()) {
        Ok(last) => last,
        Err(err) => return rejection(err),
    };
    let root = state.root.clone();
    let outcome = blocking(move || operations::events_after(&root, last)).await;
    respond(StatusCode::OK, outcome.map(Json::Array))
}

/// `WS /v1/events/ws`: refused before the handshake completes (HTTP 403)
/// without the token or with a negative or malformed `last_sequence`.
async fn event_stream(State(state): Shared, request: Request) -> Response {
    let (mut parts, _) = request.into_parts();
    let Ok(upgrade) = WebSocketUpgrade::from_request_parts(&mut parts, &state).await else {
        // A plain HTTP request matches no WebSocket route.
        return no_route();
    };
    let start = request::stream_start(parts.uri.query());
    let (true, Some(start)) = (authorized(&parts.headers, &state.expected), start) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let root = state.root.clone();
    upgrade.on_upgrade(move |socket| stream_events(socket, root, start))
}

/// Push every event after `last` as it lands, polling the ledger; any
/// client message closes the stream with 1003.
async fn stream_events(mut socket: WebSocket, root: PathBuf, mut last: i64) {
    loop {
        let poll_root = root.clone();
        let Ok(events) = blocking(move || operations::events_after(&poll_root, last)).await else {
            return;
        };
        for event in events {
            if let Some(Json::Int(sequence)) = event.get("sequence") {
                last = sequence.parse().unwrap_or(last);
            }
            if socket
                .send(Message::Text(Utf8Bytes::from(event.pydantic())))
                .await
                .is_err()
            {
                return;
            }
        }
        match tokio::time::timeout(POLL, socket.recv()).await {
            Err(_) | Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => {}
            Ok(None | Some(Err(_) | Ok(Message::Close(_)))) => return,
            Ok(Some(Ok(_))) => {
                let close = CloseFrame {
                    code: 1003,
                    reason: Utf8Bytes::from_static(""),
                };
                let _ = socket.send(Message::Close(Some(close))).await;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_follow_python_ipaddress() {
        assert!(loopback_host("127.0.0.1").is_ok());
        assert!(loopback_host("127.8.9.10").is_ok());
        assert!(loopback_host("::1").is_ok());
        assert!(loopback_host("::ffff:127.0.0.1").is_ok());
        assert_eq!(
            loopback_host("0.0.0.0"),
            Err("server may bind only to a loopback address".to_owned())
        );
        assert_eq!(
            loopback_host("localhost"),
            Err("'localhost' does not appear to be an IPv4 or IPv6 address".to_owned())
        );
    }
}
