//! Targeted Room exchanges (reference `ratchet/cli/rooms.py::ask_room`,
//! P7.2/P7.4): a human question to one persisted seat, delivered with the
//! seat's reconstructed participant context and, when the seat's runner
//! persists its session handle, an honest resume attempt.

use std::path::Path;

use ratchet_config::load_config;
use ratchet_domain::records::{Decision, Message, Room};
use ratchet_domain::vocab::{AgentRole, BackendType, MessageType, RunnerCapability};
use ratchet_engine::bus::{BusError, ConversationBus, DEFAULT_MAX_THREAD_DEPTH, RoleResolver};
use ratchet_engine::delivery::{
    DeliveryContext, DeliveryError, MessageDelivery, PreparedRecipient, deliveries_for_message,
    latest_session_ref, prepare_recipient,
};
use ratchet_engine::room_context::{build_room_participant_context, render_room_context};
use ratchet_engine::room_records::{ROOM_DECISION_CONTRACT, promote_room_decision};
use ratchet_engine::rooms::{self, RoomError};
use ratchet_store::Store;

use crate::rooms::room_workspace;
use crate::tasks::{ConfigAgentFactory, open_store};
use crate::{Env, OpsError};

fn refused(message: impl Into<String>) -> OpsError {
    OpsError::Refused(message.into())
}

/// `--by` as `human:<id>` provenance.
pub(crate) fn human_sender(by: &str) -> Result<String, OpsError> {
    if by.is_empty() || by.contains(':') || ratchet_domain::pytext::has_space(by) {
        return Err(refused(
            "--by must be a non-empty, whitespace-free, colon-free human identity",
        ));
    }
    Ok(format!("human:{by}"))
}

/// `@role` → `role`.
pub(crate) fn target_role(target: &str) -> Result<String, OpsError> {
    match target.strip_prefix('@') {
        Some(role) if !role.is_empty() && !role.contains('@') => Ok(role.to_owned()),
        _ => Err(refused("target must be one Room role in @role form")),
    }
}

/// `--room` wins, else the workspace's current Room.
pub(crate) fn select_room(
    store: &Store,
    root: &Path,
    selector: Option<&str>,
) -> Result<Room, OpsError> {
    let workspace = room_workspace(store, root)?;
    match selector {
        Some(selector) => Ok(rooms::resolve(store.conn(), &workspace.id, selector)?),
        None => {
            let Some(active) = workspace.active_room_id.as_deref() else {
                return Err(refused("no active Room - pass --room <selector>"));
            };
            ratchet_store::rooms::load_room(store.conn(), active)?
                .filter(|room| room.workspace_id.as_deref() == Some(workspace.id.as_str()))
                .ok_or_else(|| refused("the workspace's active Room does not exist"))
        }
    }
}

/// One completed Room exchange.
#[derive(Debug, Clone)]
pub struct RoomExchange {
    pub room: Room,
    pub role: String,
    pub agent: String,
    pub request: Message,
    pub reply: Message,
}

/// A human Room request about to be delivered to one seat.
pub(crate) struct SeatRequest<'a> {
    pub root: &'a Path,
    pub env: &'a dyn Env,
    pub by: &'a str,
    pub target: &'a str,
    pub content: &'a str,
    pub room: Option<&'a str>,
    pub model: Option<&'a str>,
    pub kind: MessageType,
    pub reply_type: Option<MessageType>,
    /// Appended to both the primary and the fallback context suffix.
    pub contract: &'a str,
    /// Refuses roles this exchange may not address.
    pub role_check: &'a dyn Fn(&str) -> Result<(), OpsError>,
}

fn closed(err: RoomError, label: &str) -> OpsError {
    match err {
        RoomError::Closed(text) => refused(format!("{label}: {text}")),
        other => other.into(),
    }
}

/// Send `request` to its seat and materialize the canonical reply.
pub(crate) async fn exchange(request: &SeatRequest<'_>) -> Result<RoomExchange, OpsError> {
    let sender = human_sender(request.by)?;
    let role = target_role(request.target)?;
    (request.role_check)(&role)?;
    let config = load_config(request.root)?;
    let mut store = open_store(request.root)?;
    let room = select_room(&store, request.root, request.room)?;
    let room = rooms::require_open_room(store.conn(), &room.id)
        .map_err(|e| closed(e, "Room exchange refused"))?;

    let seats: Vec<(String, String)> = room
        .members
        .iter()
        .map(|m| (m.role.clone(), m.agent.clone()))
        .collect();
    let Some(seat) = room.members.iter().find(|seat| seat.role == role) else {
        return Err(refused(format!("Room '{}' has no @{role} seat", room.name)));
    };
    let agent_name = &seat.agent;
    if config.agent(agent_name).is_none() {
        return Err(refused(format!(
            "Room seat @{role} references unknown agent '{agent_name}' - add it under agents: in ratchet.yaml or rebind the seat"
        )));
    }

    let factory = ConfigAgentFactory {
        config: &config,
        env: request.env,
        root: request.root,
        model_override: request
            .model
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .or(seat.model.as_deref()),
    };
    let resolver = RoleResolver::new(
        seats.clone(),
        seats.iter().map(|(_, a)| a.clone()).collect(),
    );
    let bus = ConversationBus::new(Some(&resolver), None);
    let delivery = MessageDelivery {
        factory: &factory,
        bus: ConversationBus::new(Some(&resolver), None),
        gate: None,
        stage: None,
    };
    let prepared = prepare_recipient(&factory, agent_name).map_err(delivery_error)?;
    let message = Message {
        recipient_role: Some(role.clone()),
        room_id: Some(room.id.clone()),
        ..Message::new(&sender, request.kind, request.content)
    };
    let sent = bus
        .send(&mut store, message, DEFAULT_MAX_THREAD_DEPTH)
        .map_err(|err| match err {
            BusError::Store(err) => OpsError::Store(err),
            BusError::RoomClosed(text) => refused(format!("Room exchange refused: {text}")),
            other => refused(other.to_string()),
        })?;
    let mut context = participant_context(&store, &room, &role, agent_name, &prepared)?;
    context.prompt_suffix.push_str(request.contract);
    if let Some(fallback) = &mut context.fallback_prompt_suffix {
        fallback.push_str(request.contract);
    }

    let outcome = delivery
        .deliver_and_reply_with(
            &mut store,
            &sent.id,
            request.reply_type,
            DEFAULT_MAX_THREAD_DEPTH,
            &context,
            Some(prepared),
        )
        .await;
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(DeliveryError::Room(text)) => {
            let started = !deliveries_for_message(store.conn(), &sent.id)?.is_empty();
            let label = if started {
                "incomplete Room exchange"
            } else {
                "Room exchange refused"
            };
            return Err(refused(format!("{label}: {text}")));
        }
        Err(err) => return Err(delivery_error(err)),
    };
    if let Some(error) = outcome.error {
        return Err(refused(format!("incomplete Room exchange: {error}")));
    }
    let Some(reply) = outcome.reply else {
        return Err(refused(
            "incomplete Room exchange: no canonical reply was materialized",
        ));
    };
    Ok(RoomExchange {
        role,
        agent: agent_name.clone(),
        room,
        request: sent,
        reply,
    })
}

fn delivery_error(err: DeliveryError) -> OpsError {
    match err {
        DeliveryError::Store(err) => OpsError::Store(err),
        other => refused(other.to_string()),
    }
}

/// P7.4: the reconstructed participant context, and a resume attempt only
/// when the seat's runner declares `session_resume`, opts into persisting
/// its handle, and this seat's newest handle passes the adapter's check.
/// The fallback suffix declares the rejection instead of claiming a resume.
fn participant_context(
    store: &Store,
    room: &Room,
    role: &str,
    agent_name: &str,
    prepared: &PreparedRecipient,
) -> Result<DeliveryContext, OpsError> {
    let agent = prepared.agent.as_ref();
    let mut resume = None;
    if agent.backend() == BackendType::Runner
        && agent
            .capabilities()
            .contains(&RunnerCapability::SessionResume)
        && agent.persists_session_ref()
        && let Some(prior) = latest_session_ref(
            store.conn(),
            &room.id,
            agent_name,
            role,
            prepared.model.as_deref(),
        )?
        && agent.resume_arguments(&prior).is_ok()
    {
        resume = Some(prior);
    }
    let ctx =
        build_room_participant_context(store.conn(), &room.id, role, agent_name, None, "fresh")?;
    let fresh = render_room_context(&ctx);
    let Some(reference) = resume else {
        return Ok(DeliveryContext {
            prompt_suffix: fresh.clone(),
            fallback_prompt_suffix: Some(fresh),
            resume_session_ref: None,
        });
    };
    let with = |continuity: String| {
        render_room_context(&ratchet_engine::room_context::RoomParticipantContext {
            continuity,
            ..ctx.clone()
        })
    };
    Ok(DeliveryContext {
        prompt_suffix: with(format!("resumed:{reference}")),
        fallback_prompt_suffix: Some(with("resume-rejected".to_owned())),
        resume_session_ref: Some(reference),
    })
}

/// `ratchet room ask @role <question> --by <id> [--room <selector>]`.
pub async fn room_ask(
    root: &Path,
    env: &dyn Env,
    target: &str,
    question: &str,
    by: &str,
    room: Option<&str>,
    model: Option<&str>,
) -> Result<RoomExchange, OpsError> {
    exchange(&SeatRequest {
        root,
        env,
        by,
        target,
        content: question,
        room,
        model,
        kind: MessageType::ClarificationRequest,
        reply_type: None,
        contract: "",
        role_check: &|_| Ok(()),
    })
    .await
}

/// `ratchet room decide @planner <question> --by <id> [--room <selector>]`:
/// a proposal to the planner seat under the strict decision contract; a
/// valid reply is promoted into a canonical Room decision.
pub async fn room_decide(
    root: &Path,
    env: &dyn Env,
    target: &str,
    question: &str,
    by: &str,
    room: Option<&str>,
    model: Option<&str>,
) -> Result<(RoomExchange, Option<Decision>), OpsError> {
    let exchange = exchange(&SeatRequest {
        root,
        env,
        by,
        target,
        content: question,
        room,
        model,
        kind: MessageType::Proposal,
        reply_type: Some(MessageType::FinalPosition),
        contract: ROOM_DECISION_CONTRACT,
        role_check: &|role| {
            if role == AgentRole::Planner.as_str() {
                Ok(())
            } else {
                Err(refused(
                    "room decide addresses the planner seat only (@planner)",
                ))
            }
        },
    })
    .await?;
    let mut store = open_store(root)?;
    let decision = promote_room_decision(
        &mut store,
        &exchange.room,
        &exchange.request,
        &exchange.reply,
    )?;
    Ok((exchange, decision))
}
