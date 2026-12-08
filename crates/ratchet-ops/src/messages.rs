//! `task-create` and `message-send` (reference
//! `ratchet/server/operations.py::create_task/send_message`): draft tasks and
//! addressed human messages, task- or Room-scoped, persisted without
//! invoking any agent.

use std::path::Path;

use ratchet_config::{WorkspaceLayout, identity_key, load_config};
use ratchet_domain::pytext::{has_space, strip};
use ratchet_domain::records::{EventLogEntry, EventType, Message, Task};
use ratchet_domain::vocab::MessageType;
use ratchet_domain::{Workspace, pytext};
use ratchet_engine::bus::{BusError, ConversationBus, DEFAULT_MAX_THREAD_DEPTH};
use ratchet_store::records::insert_event;
use ratchet_store::{Store, rows};

use crate::OpsError;
use crate::tasks::{policy_gate, role_resolver, seat_resolver};

/// A safe, expected refusal at the operations boundary (reference
/// `OperationError`, default code `invalid_input`).
fn refused(message: &str) -> OpsError {
    OpsError::operation("invalid_input", message)
}

fn not_found(message: &str) -> OpsError {
    OpsError::operation("not_found", message)
}

/// Reference `RatchetOperations.__init__`: an initialized, loadable workspace.
pub(crate) fn open(root: &Path) -> Result<Store, OpsError> {
    if !WorkspaceLayout::new(root).db_path.is_file() {
        return Err(not_found("workspace is not initialized"));
    }
    load_config(root)?;
    ledger(root)
}

/// Reference `RatchetOperations.ledger()`: the ledger alone. A server loads
/// the configuration once, at startup; only the operations that need it
/// read it again.
pub(crate) fn ledger(root: &Path) -> Result<Store, OpsError> {
    let layout = WorkspaceLayout::new(root);
    if !layout.db_path.is_file() {
        return Err(not_found("workspace is not initialized"));
    }
    Ok(Store::open(&layout.db_path)?)
}

pub(crate) fn workspace(store: &Store, root: &Path) -> Result<Workspace, OpsError> {
    let key = identity_key(root)
        .map_err(|e| OpsError::Io(format!("cannot resolve workspace path: {e}")))?;
    store
        .workspace_for_identity(&key)?
        .ok_or_else(|| not_found("workspace is not initialized"))
}

/// `ratchet task-create <title>`: a draft task, no execution.
pub fn create_task(root: &Path, title: &str) -> Result<Task, OpsError> {
    let mut store = open(root)?;
    insert_task(&mut store, root, title)
}

/// Reference `RatchetOperations.create_task` on an open ledger.
pub(crate) fn insert_task(store: &mut Store, root: &Path, title: &str) -> Result<Task, OpsError> {
    let title = strip(title);
    if title.is_empty() || title.chars().count() > 200 {
        return Err(refused("title must contain 1 to 200 characters"));
    }
    let workspace = workspace(store, root)?;
    let mut task = Task::created(title);
    task.workspace_id = Some(workspace.id);
    let mut created = EventLogEntry::new(
        EventType::TaskCreated,
        format!("task created: {title}"),
        vec![format!("task:{}", task.id)],
    );
    created.task_id = Some(task.id.clone());
    store.transaction(|conn| {
        rows::insert_task(conn, &task)?;
        insert_event(conn, &created)?;
        Ok(())
    })?;
    Ok(task)
}

/// Where and how a human message is addressed.
#[derive(Debug, Clone)]
pub struct HumanMessage<'a> {
    pub by: &'a str,
    /// A logical agent, `human:`/`ratchet:` identity, or `@role`.
    pub recipient: &'a str,
    pub content: &'a str,
    pub room: Option<&'a str>,
    pub task: Option<&'a str>,
    pub kind: &'a str,
}

/// Exact id, else unique prefix (reference `RatchetOperations._task`).
pub(crate) fn select_task(store: &Store, selector: &str) -> Result<Task, OpsError> {
    let tasks = rows::all_tasks(store.conn())?;
    let mut matches: Vec<&Task> = tasks.iter().filter(|t| t.id == selector).collect();
    if matches.is_empty() && !selector.is_empty() {
        matches = tasks
            .iter()
            .filter(|t| t.id.starts_with(selector))
            .collect();
    }
    match matches.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(not_found("task does not exist")),
        _ => Err(refused("task ID is ambiguous")),
    }
}

/// `ratchet message-send`: persist an addressed human message through the
/// conversation bus without invoking an agent.
pub fn send_message(root: &Path, request: &HumanMessage<'_>) -> Result<Message, OpsError> {
    let Some(kind) = MessageType::parse(request.kind) else {
        return Err(OpsError::Refused(format!(
            "{} is not a valid MessageType",
            pytext::repr_str(request.kind)
        )));
    };
    let mut store = open(root)?;
    let by = request.by;
    if by.is_empty() || by.contains(':') || has_space(by) {
        return Err(refused("by must be a bare human identity"));
    }
    if pytext::is_blank(request.content) {
        return Err(refused("message content must not be empty"));
    }
    let config = load_config(root)?;
    let workspace = workspace(&store, root)?;
    let room = match request.room {
        Some(selector) => Some(
            ratchet_engine::rooms::resolve(store.conn(), &workspace.id, selector)
                .map_err(OpsError::from)?,
        ),
        None => None,
    };
    let task_id = match request.task {
        Some(selector) => {
            let task = select_task(&store, selector)?;
            if let Some(room) = &room
                && task.room_id.as_deref() != Some(room.id.as_str())
            {
                return Err(refused("task does not belong to the selected Room"));
            }
            Some(task.id)
        }
        None => None,
    };
    if room.is_none() && task_id.is_none() {
        return Err(refused("message needs a Room or task"));
    }
    let mut message = Message {
        room_id: room.as_ref().map(|r| r.id.clone()),
        task_id,
        ..Message::new(&format!("human:{by}"), kind, request.content)
    };
    match request.recipient.strip_prefix('@') {
        Some(role) => message.recipient_role = Some(role.to_owned()),
        None => message.recipient = Some(request.recipient.to_owned()),
    }
    // A Room routes roles through its persisted seats (P7.3).
    let resolver = match &room {
        Some(room) => seat_resolver(room, &config),
        None => role_resolver(&config),
    };
    let gate = policy_gate(&config);
    ConversationBus::new(Some(&resolver), Some(&gate))
        .send(&mut store, message, DEFAULT_MAX_THREAD_DEPTH)
        .map_err(|err| match err {
            BusError::Store(err) => OpsError::Store(err),
            other => OpsError::Refused(other.to_string()),
        })
}
