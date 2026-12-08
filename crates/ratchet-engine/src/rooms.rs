//! Persistent Room lifecycle (reference `ratchet/core/rooms.py`, P7.1): the
//! open-Room traffic fence, lookup by selector, creation, resume, close and
//! stable role-seat binding.

use ratchet_domain::records::{
    EventLogEntry, EventType, ProtocolExecution, Room, RoomMember, RoomStatus,
};
use ratchet_domain::vocab::{AgentRole, room_name_key};
use ratchet_domain::{Timestamp, Workspace};
use ratchet_store::records::insert_event;
use ratchet_store::{Store, StoreError, rooms};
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
            "room '{}' is closed - run 'ratchet room resume {}'",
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
                    "unknown agent '{agent}' - add it under agents: in ratchet.yaml"
                )));
            }
            Ok(RoomMember {
                agent: agent.clone(),
                role: role.as_str().to_owned(),
                model: None,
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
    let clean_name = ratchet_domain::pytext::strip(request.name);
    if clean_name.is_empty() {
        return Err(RoomError::Invalid("room name must not be empty".to_owned()));
    }
    let members = validated_members(request.bindings, request.known_agents)?;
    if members.is_empty() {
        return Err(RoomError::Invalid(
            "no roles are configured - add roles: bindings to ratchet.yaml".to_owned(),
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
        id: request
            .room_id
            .clone()
            .unwrap_or_else(ratchet_domain::new_id),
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
    created.sender = Some("ratchet:rooms".to_owned());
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

/// A workspace's Rooms, most recently updated first.
pub fn list_for_workspace(conn: &Connection, workspace_id: &str) -> Result<Vec<Room>, RoomError> {
    Ok(rooms::rooms_for_workspace(conn, workspace_id)?)
}

/// Exact id, else unique name (case-folded), else unique id prefix.
pub fn resolve(conn: &Connection, workspace_id: &str, selector: &str) -> Result<Room, RoomError> {
    let mut rooms = list_for_workspace(conn, workspace_id)?;
    if let Some(i) = rooms.iter().position(|r| r.id == selector) {
        return Ok(rooms.swap_remove(i));
    }
    let key = room_name_key(selector);
    let names: Vec<usize> = (0..rooms.len())
        .filter(|&i| room_name_key(&rooms[i].name) == key)
        .collect();
    if let [i] = names.as_slice() {
        return Ok(rooms.swap_remove(*i));
    }
    let prefixes: Vec<usize> = (0..rooms.len())
        .filter(|&i| rooms[i].id.starts_with(selector))
        .collect();
    match prefixes.as_slice() {
        [i] => Ok(rooms.swap_remove(*i)),
        [] => Err(RoomError::Lookup(format!(
            "room '{selector}' does not exist in this workspace"
        ))),
        many => Err(RoomError::Lookup(format!(
            "room prefix '{selector}' is ambiguous - {} rooms match",
            many.len()
        ))),
    }
}

fn required_room(conn: &Connection, room_id: &str) -> Result<Room, RoomError> {
    rooms::load_room(conn, room_id)?
        .ok_or_else(|| RoomError::Lookup(format!("room '{room_id}' does not exist")))
}

fn required_active_room(
    conn: &Connection,
    workspace_id: &str,
) -> Result<Option<String>, RoomError> {
    rooms::workspace_active_room(conn, workspace_id)?
        .ok_or_else(|| RoomError::Lookup(format!("workspace '{workspace_id}' does not exist")))
}

fn room_event(room: &Room, kind: EventType, content: &str, extra: &[String]) -> EventLogEntry {
    let mut references = vec![format!("room:{}", room.id)];
    references.extend_from_slice(extra);
    let mut event = EventLogEntry::new(kind, content, references);
    event.room_id = Some(room.id.clone());
    event.sender = Some("ratchet:rooms".to_owned());
    event
}

fn refuse_foreign(room: &Room, workspace: &Workspace) -> Result<(), RoomError> {
    if room.workspace_id.as_deref() == Some(workspace.id.as_str()) {
        return Ok(());
    }
    Err(RoomError::Lookup(
        "room does not belong to this workspace".to_owned(),
    ))
}

/// Reopen a Room and make it current; a no-op for the open current Room.
pub fn resume(store: &mut Store, workspace: &Workspace, room: &Room) -> Result<Room, RoomError> {
    refuse_foreign(room, workspace)?;
    store.try_transaction(|conn| {
        let persisted = required_room(conn, &room.id)?;
        let active = required_active_room(conn, &workspace.id)?;
        if persisted.status == RoomStatus::Open && active.as_deref() == Some(room.id.as_str()) {
            return Ok(persisted);
        }
        let resumed = Room {
            status: RoomStatus::Open,
            closed_at: None,
            updated_at: Timestamp::now().to_string(),
            ..persisted
        };
        rooms::update_room(conn, &resumed)?;
        rooms::set_active_room(conn, &workspace.id, Some(&room.id))?;
        insert_event(
            conn,
            &room_event(&resumed, EventType::RoomResumed, "room resumed", &[]),
        )?;
        Ok(resumed)
    })
}

/// Close a Room without touching its history or tasks; idempotent. The
/// workspace loses its current Room only when it was this one.
pub fn close(store: &mut Store, workspace: &Workspace, room: &Room) -> Result<Room, RoomError> {
    refuse_foreign(room, workspace)?;
    store.try_transaction(|conn| {
        let persisted = required_room(conn, &room.id)?;
        let active = required_active_room(conn, &workspace.id)?;
        if persisted.status == RoomStatus::Closed {
            return Ok(persisted);
        }
        let now = Timestamp::now().to_string();
        let closed = Room {
            status: RoomStatus::Closed,
            closed_at: Some(now.clone()),
            updated_at: now,
            ..persisted
        };
        rooms::update_room(conn, &closed)?;
        let active = active.filter(|id| *id != room.id);
        rooms::set_active_room(conn, &workspace.id, active.as_deref())?;
        insert_event(
            conn,
            &room_event(&closed, EventType::RoomClosed, "room closed", &[]),
        )?;
        Ok(closed)
    })
}

/// Create or rebind a seat. An omitted model preserves an existing model
/// for the same agent, while a blank model clears it.
pub fn bind(
    store: &mut Store,
    room: &Room,
    role: &str,
    agent: &str,
    model: Option<&str>,
    known_agents: &[String],
) -> Result<Room, RoomError> {
    let Some(role) = AgentRole::parse(role) else {
        return Err(RoomError::Invalid(format!("unknown role '{role}'")));
    };
    let role = role.as_str();
    if !known_agents.iter().any(|a| a == agent) {
        return Err(RoomError::Invalid(format!(
            "unknown agent '{agent}' - add it under agents: in ratchet.yaml"
        )));
    }
    store.try_transaction(|conn| {
        let persisted = required_room(conn, &room.id)?;
        let current = persisted.members.iter().find(|m| m.role == role).cloned();
        let model = match model {
            Some(value) => Some(value.trim())
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            None => current
                .as_ref()
                .filter(|m| m.agent == agent)
                .and_then(|m| m.model.clone()),
        };
        let member = RoomMember {
            agent: agent.to_owned(),
            role: role.to_owned(),
            model,
        };
        if current.as_ref() == Some(&member) {
            return Ok(persisted);
        }
        let mut members: Vec<RoomMember> = persisted
            .members
            .iter()
            .filter(|m| m.role != role)
            .cloned()
            .collect();
        members.push(member);
        members.sort_by(|a, b| a.role.cmp(&b.role));
        let rebound = Room {
            members,
            updated_at: Timestamp::now().to_string(),
            ..persisted
        };
        let action = if current.is_none() {
            "added"
        } else {
            "rebound"
        };
        rooms::update_room(conn, &rebound)?;
        insert_event(
            conn,
            &room_event(
                &rebound,
                EventType::RoomSeatBound,
                &format!("seat {role} {action} to {agent}"),
                &[format!("role:{role}"), format!("agent:{agent}")],
            ),
        )?;
        Ok(rebound)
    })
}
