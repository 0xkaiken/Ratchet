//! Persistent Room lifecycle (reference `relay/core/rooms.py`, P7.1): the
//! open-Room traffic fence and Room creation. Resume, close, seat binding
//! and lookup by selector arrive with the `relay room` commands (R6).

use relay_domain::records::{
    EventLogEntry, EventType, ProtocolExecution, Room, RoomMember, RoomStatus,
};
use relay_domain::vocab::{AgentRole, room_name_key};
use relay_domain::{Timestamp, Workspace};
use relay_store::records::insert_event;
use relay_store::{Store, StoreError, rooms};
use rusqlite::Connection;

/// A Room operation that cannot be completed (reference `RoomError`
/// family; all of them are `ValueError`s there).
#[derive(Debug, thiserror::Error)]
pub enum RoomError {
    #[error("{0}")]
    Invalid(String),
    /// Missing or ambiguous selector (reference `RoomLookupError`).
    #[error("{0}")]
    Lookup(String),
    /// A Room-scoped write while the Room was closed (`ClosedRoomError`).
    #[error("{0}")]
    Closed(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Load an open Room or refuse; callers choose the transaction boundary.
pub fn require_open_room(conn: &Connection, room_id: &str) -> Result<Room, RoomError> {
    let Some(room) = rooms::load_room(conn, room_id)? else {
        return Err(RoomError::Lookup(format!(
            "room '{room_id}' does not exist"
        )));
    };
    if room.status != RoomStatus::Open {
        return Err(RoomError::Closed(format!(
            "room '{}' is closed - run 'relay room resume {}'",
            room.name, room.id
        )));
    }
    Ok(room)
}

fn validated_members(
    bindings: &[(String, String)],
    known_agents: &[String],
) -> Result<Vec<RoomMember>, RoomError> {
    let mut sorted: Vec<&(String, String)> = bindings.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    sorted
        .into_iter()
        .map(|(role, agent)| {
            let Some(role) = AgentRole::parse(role) else {
                return Err(RoomError::Invalid(format!("unknown role '{role}'")));
            };
            if !known_agents.contains(agent) {
                return Err(RoomError::Invalid(format!(
                    "unknown agent '{agent}' - add it under agents: in relay.yaml"
                )));
            }
            Ok(RoomMember {
                agent: agent.clone(),
                role: role.as_str().to_owned(),
            })
        })
        .collect()
}

fn available_name(
    conn: &Connection,
    workspace_id: &str,
    requested: &str,
) -> Result<String, RoomError> {
    let used: Vec<String> = rooms::rooms_for_workspace(conn, workspace_id)?
        .iter()
        .map(|r| room_name_key(&r.name))
        .collect();
    if !used.contains(&room_name_key(requested)) {
        return Ok(requested.to_owned());
    }
    let mut suffix = 2;
    while used.contains(&room_name_key(&format!("{requested} ({suffix})"))) {
        suffix += 1;
    }
    Ok(format!("{requested} ({suffix})"))
}

/// A new Room for `workspace`
#[derive(Debug, Clone)]
pub struct NewRoom<'a> {
    pub name: &'a str,
    /// `role → agent` seat bindings.
    pub bindings: &'a [(String, String)],
    pub known_agents: &'a [String],
    pub disambiguate_name: bool,
    pub room_id: Option<String>,
    /// A protocol execution committed in the same transaction.
    pub attached_execution: Option<&'a ProtocolExecution>,
}

/// Create a Room and make it the workspace's current Room, atomically
/// with its `ROOM_CREATED` event (and an attached execution, if any).
pub fn create_room(
    store: &mut Store,
    workspace: &Workspace,
    request: &NewRoom<'_>,
) -> Result<Room, RoomError> {
    let clean_name = relay_domain::pytext::strip(request.name);
    if clean_name.is_empty() {
        return Err(RoomError::Invalid("room name must not be empty".to_owned()));
    }
    let members = validated_members(request.bindings, request.known_agents)?;
    if members.is_empty() {
        return Err(RoomError::Invalid(
            "no roles are configured - add roles: bindings to relay.yaml".to_owned(),
        ));
    }
    let name_taken = |conn: &Connection, name: &str| -> Result<bool, RoomError> {
        Ok(rooms::rooms_for_workspace(conn, &workspace.id)?
            .iter()
            .any(|r| room_name_key(&r.name) == room_name_key(name)))
    };
    let name = if request.disambiguate_name {
        available_name(store.conn(), &workspace.id, clean_name)?
    } else if name_taken(store.conn(), clean_name)? {
        return Err(RoomError::Invalid(format!(
            "room name '{clean_name}' already exists in this workspace"
        )));
    } else {
        clean_name.to_owned()
    };

    let now = Timestamp::now().to_string();
    let room = Room {
        id: request.room_id.clone().unwrap_or_else(relay_domain::new_id),
        name,
        workspace_id: Some(workspace.id.clone()),
        members,
        active_task_id: None,
        status: RoomStatus::Open,
        updated_at: now.clone(),
        closed_at: None,
        created_at: now,
    };
    let mut created = EventLogEntry::new(
        EventType::RoomCreated,
        "room created",
        vec![format!("room:{}", room.id)],
    );
    created.room_id = Some(room.id.clone());
    created.sender = Some("relay:rooms".to_owned());
    let result = store.transaction(|conn| {
        rooms::insert_room(conn, &room)?;
        rooms::set_active_room(conn, &workspace.id, Some(&room.id))?;
        insert_event(conn, &created)?;
        if let Some(execution) = request.attached_execution {
            rooms::insert_execution(conn, execution)?;
        }
        Ok(())
    });
    match result {
        Ok(()) => Ok(room),
        Err(StoreError::Sqlite(err))
            if err.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) =>
        {
            Err(RoomError::Invalid(format!(
                "room name '{}' already exists in this workspace",
                room.name
            )))
        }
        Err(err) => Err(err.into()),
    }
}
