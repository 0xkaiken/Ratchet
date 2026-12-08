//! `ratchet room` lifecycle commands (reference `ratchet/cli/rooms.py`, P7.1):
//! create, list, resume (with the canonical feed), close and seat binding.

use std::path::Path;

use ratchet_config::{RatchetConfig, identity_key, load_config};
use ratchet_domain::Workspace;
use ratchet_domain::records::Room;
use ratchet_domain::vocab::AgentRole;
use ratchet_engine::room_feed::{FeedEntry, FeedError, build_room_feed};
use ratchet_engine::room_freeze::{
    FreezeError, FreezeRequest, RoomFreezeOutcome, freeze_room_plan,
    require_implementer_write_grant,
};
use ratchet_engine::room_graph::{GraphError, RoomGraph, build_room_graph};
use ratchet_engine::rooms::{self, NewRoom, RoomError};
use ratchet_store::Store;

use crate::OpsError;
use crate::agents::{build_agent, resolve_settings};
use crate::tasks::open_store;

impl From<RoomError> for OpsError {
    fn from(err: RoomError) -> Self {
        match err {
            RoomError::Store(err) => OpsError::Store(err),
            RoomError::Lookup(message) => OpsError::RoomLookup(message),
            other => OpsError::Refused(other.to_string()),
        }
    }
}

impl From<FeedError> for OpsError {
    fn from(err: FeedError) -> Self {
        match err {
            FeedError::Store(err) => OpsError::Store(err),
            FeedError::Integrity(message) => OpsError::Refused(message),
        }
    }
}

/// The workspace registered for `root` (reference `rooms._workspace`).
pub(crate) fn room_workspace(store: &Store, root: &Path) -> Result<Workspace, OpsError> {
    let key = identity_key(root)
        .map_err(|e| OpsError::Io(format!("cannot resolve workspace path: {e}")))?;
    store.workspace_for_identity(&key)?.ok_or_else(|| {
        OpsError::Config(ratchet_config::ConfigError(
            "workspace not initialized - run 'ratchet init' first".to_owned(),
        ))
    })
}

fn agent_names(config: &RatchetConfig) -> Vec<String> {
    config.agents.iter().map(|(name, _)| name.clone()).collect()
}

/// A Room and whether it is the workspace's current Room.
#[derive(Debug, Clone)]
pub struct RoomState {
    pub room: Room,
    pub current: bool,
}

/// `ratchet room create <name>`: an open Room seated from the configured
/// role bindings, made current.
pub fn create_room(root: &Path, name: &str) -> Result<Room, OpsError> {
    let config = load_config(root)?;
    let mut store = open_store(root)?;
    let workspace = room_workspace(&store, root)?;
    let known = agent_names(&config);
    Ok(rooms::create_room(
        &mut store,
        &workspace,
        &NewRoom {
            name,
            bindings: &config.roles,
            known_agents: &known,
            disambiguate_name: false,
            room_id: None,
            attached_execution: None,
        },
    )?)
}

/// `ratchet room list`: the workspace's Rooms, most recently updated first.
pub fn list_rooms(root: &Path) -> Result<Vec<RoomState>, OpsError> {
    let store = open_store(root)?;
    let workspace = room_workspace(&store, root)?;
    Ok(rooms::list_for_workspace(store.conn(), &workspace.id)?
        .into_iter()
        .map(|room| RoomState {
            current: workspace.active_room_id.as_deref() == Some(room.id.as_str()),
            room,
        })
        .collect())
}

/// Read one Room and its canonical feed without reopening it or changing
/// `active_room_id` (used by read-only TUI/UI navigation).
pub fn read_room(root: &Path, selector: &str) -> Result<(Room, Vec<FeedEntry>), OpsError> {
    let store = open_store(root)?;
    let workspace = room_workspace(&store, root)?;
    let room = rooms::resolve(store.conn(), &workspace.id, selector)?;
    let feed = build_room_feed(store.conn(), &room.id)?;
    Ok((room, feed))
}

/// `ratchet room resume <selector>`: reopen and select a Room, then rebuild
/// its feed.
pub fn resume_room(root: &Path, selector: &str) -> Result<(Room, Vec<FeedEntry>), OpsError> {
    let mut store = open_store(root)?;
    let workspace = room_workspace(&store, root)?;
    let room = rooms::resolve(store.conn(), &workspace.id, selector)?;
    let room = rooms::resume(&mut store, &workspace, &room)?;
    let feed = build_room_feed(store.conn(), &room.id)?;
    Ok((room, feed))
}

/// `ratchet room close <selector>`: close without deleting history.
pub fn close_room(root: &Path, selector: &str) -> Result<Room, OpsError> {
    let mut store = open_store(root)?;
    let workspace = room_workspace(&store, root)?;
    let room = rooms::resolve(store.conn(), &workspace.id, selector)?;
    Ok(rooms::close(&mut store, &workspace, &room)?)
}

/// `ratchet room bind <selector> <role> <agent>`: create or rebind a seat.
pub fn bind_room(
    root: &Path,
    selector: &str,
    role: &str,
    agent: &str,
    model: Option<&str>,
) -> Result<RoomState, OpsError> {
    let config = load_config(root)?;
    let mut store = open_store(root)?;
    let workspace = room_workspace(&store, root)?;
    let room = rooms::resolve(store.conn(), &workspace.id, selector)?;
    let room = rooms::bind(&mut store, &room, role, agent, model, &agent_names(&config))?;
    Ok(RoomState {
        current: workspace.active_room_id.as_deref() == Some(room.id.as_str()),
        room,
    })
}

/// One `ratchet room freeze` request.
#[derive(Debug, Clone)]
pub struct FreezeArgs<'a> {
    pub selector: &'a str,
    pub by: &'a str,
    pub from_message: &'a str,
    pub supersedes: Option<&'a str>,
    pub title: Option<&'a str>,
}

/// `ratchet room freeze`: adopt a planner's Room discussion reply as the
/// canonical plan of a Room task at IMPLEMENTING (or supersede the tip).
pub fn freeze_room(
    root: &Path,
    env: &dyn crate::Env,
    args: &FreezeArgs<'_>,
) -> Result<RoomFreezeOutcome, OpsError> {
    let sender = crate::room_exchange::human_sender(args.by)?;
    let config = load_config(root)?;
    let mut store = open_store(root)?;
    let workspace = room_workspace(&store, root)?;
    let room = rooms::resolve(store.conn(), &workspace.id, args.selector)?;
    // The resolved implementer model is what `ratchet continue` re-derives,
    // so the durable build request pins it; the effective grant is checked
    // through the real adapter before any canonical write.
    let seat = room
        .members
        .iter()
        .find(|m| m.role == AgentRole::Implementer.as_str());
    let mut implementer_model = None;
    if let Some(seat) = seat
        && let Some(cfg) = config.agent(&seat.agent)
    {
        let settings = resolve_settings(seat.model.as_deref(), env, Some(cfg));
        implementer_model = settings.model.clone();
        let agent = build_agent(&seat.agent, &settings, cfg, root)?;
        require_implementer_write_grant(agent.as_ref(), &seat.agent).map_err(freeze_error)?;
    }
    freeze_room_plan(
        &mut store,
        &config,
        &room,
        &FreezeRequest {
            source_message_id: args.from_message,
            frozen_by: &sender,
            root,
            title: args.title,
            supersedes: args.supersedes,
            implementer_model,
        },
    )
    .map_err(freeze_error)
}

fn freeze_error(err: FreezeError) -> OpsError {
    match err {
        FreezeError::Store(err) => OpsError::Store(err),
        FreezeError::Closed(text) => OpsError::Refused(format!("Room freeze refused: {text}")),
        other => OpsError::Refused(other.to_string()),
    }
}

/// `ratchet room graph <selector>`: the Room's canonical plan chains,
/// decisions and findings, re-derived fail-closed from the ledger.
pub fn graph_room(root: &Path, selector: &str) -> Result<RoomGraph, OpsError> {
    let store = open_store(root)?;
    let workspace = room_workspace(&store, root)?;
    let room = rooms::resolve(store.conn(), &workspace.id, selector)?;
    build_room_graph(store.conn(), &room.id).map_err(|err| match err {
        GraphError::Store(err) => OpsError::Store(err),
        GraphError::Integrity(text) => OpsError::Refused(text),
    })
}
