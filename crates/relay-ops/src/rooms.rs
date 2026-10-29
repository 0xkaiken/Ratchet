//! `relay room` lifecycle commands (reference `relay/cli/rooms.py`, P7.1):
//! create, list, resume (with the canonical feed), close and seat binding.

use std::path::Path;

use relay_config::{RelayConfig, identity_key, load_config};
use relay_domain::Workspace;
use relay_domain::records::Room;
use relay_engine::room_feed::{FeedEntry, FeedError, build_room_feed};
use relay_engine::rooms::{self, NewRoom, RoomError};
use relay_store::Store;

use crate::OpsError;
use crate::tasks::open_store;

impl From<RoomError> for OpsError {
    fn from(err: RoomError) -> Self {
        match err {
            RoomError::Store(err) => OpsError::Store(err),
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
        OpsError::Config(relay_config::ConfigError(
            "workspace not initialized - run 'relay init' first".to_owned(),
        ))
    })
}

fn agent_names(config: &RelayConfig) -> Vec<String> {
    config.agents.iter().map(|(name, _)| name.clone()).collect()
}

/// A Room and whether it is the workspace's current Room.
#[derive(Debug, Clone)]
pub struct RoomState {
    pub room: Room,
    pub current: bool,
}

/// `relay room create <name>`: an open Room seated from the configured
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

/// `relay room list`: the workspace's Rooms, most recently updated first.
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

/// `relay room resume <selector>`: reopen and select a Room, then rebuild
/// its feed.
pub fn resume_room(root: &Path, selector: &str) -> Result<(Room, Vec<FeedEntry>), OpsError> {
    let mut store = open_store(root)?;
    let workspace = room_workspace(&store, root)?;
    let room = rooms::resolve(store.conn(), &workspace.id, selector)?;
    let room = rooms::resume(&mut store, &workspace, &room)?;
    let feed = build_room_feed(store.conn(), &room.id)?;
    Ok((room, feed))
}

/// `relay room close <selector>`: close without deleting history.
pub fn close_room(root: &Path, selector: &str) -> Result<Room, OpsError> {
    let mut store = open_store(root)?;
    let workspace = room_workspace(&store, root)?;
    let room = rooms::resolve(store.conn(), &workspace.id, selector)?;
    Ok(rooms::close(&mut store, &workspace, &room)?)
}

/// `relay room bind <selector> <role> <agent>`: create or rebind a seat.
pub fn bind_room(
    root: &Path,
    selector: &str,
    role: &str,
    agent: &str,
) -> Result<RoomState, OpsError> {
    let config = load_config(root)?;
    let mut store = open_store(root)?;
    let workspace = room_workspace(&store, root)?;
    let room = rooms::resolve(store.conn(), &workspace.id, selector)?;
    let room = rooms::bind(&mut store, &room, role, agent, &agent_names(&config))?;
    Ok(RoomState {
        current: workspace.active_room_id.as_deref() == Some(room.id.as_str()),
        room,
    })
}
