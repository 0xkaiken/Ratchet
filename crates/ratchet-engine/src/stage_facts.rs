//! Read-only ledger-to-facts boundary for pure protocol evaluation
//! (reference `ratchet/core/stage_facts.py`): provenance is validated in one
//! read snapshot and missing replies are never materialized.

use ratchet_domain::protocol::{
    BudgetExhaustionFact, ProtocolDefinition, ProtocolFactsError, RequestState, StageContext,
    StageFacts, StageRequestFact, stage_for_context,
};
use ratchet_domain::records::{ArtifactKind, Message, RunStatus};
use ratchet_domain::vocab::{AgentRole, MessageType};
use ratchet_store::{StoreError, rows};
use rusqlite::Connection;

use crate::bus::{BusError, PolicyGate};
use crate::delivery::{DELIVERY_SENDER, deliveries_for_message};
use crate::stage::StageAdmission;

/// Why facts could not be collected: inconsistent records (a reference
/// `ValueError`), or the store itself.
#[derive(Debug, thiserror::Error)]
pub enum FactsError {
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<ProtocolFactsError> for FactsError {
    fn from(err: ProtocolFactsError) -> Self {
        FactsError::Invalid(err.0)
    }
}

fn invalid<T>(message: &str) -> Result<T, FactsError> {
    Err(FactsError::Invalid(message.to_owned()))
}

/// Run `body` inside one read transaction, reusing a caller-owned one
/// without committing or rolling it back.
pub fn snapshot<T, E: From<StoreError>>(
    conn: &Connection,
    body: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let owned = conn.is_autocommit();
    if owned {
        conn.execute_batch("BEGIN").map_err(StoreError::from)?;
    }
    let out = body();
    if owned {
        conn.execute_batch("ROLLBACK").map_err(StoreError::from)?;
    }
    out
}

fn check_scope(
    room_id: Option<&str>,
    task_id: Option<&str>,
    stage_key: Option<&str>,
    context: &StageContext,
    key: &str,
) -> Result<(), FactsError> {
    if (room_id, task_id, stage_key)
        != (
            context.room_id.as_deref(),
            context.task_id.as_deref(),
            Some(key),
        )
    {
        return invalid("foreign stage/scope record in facts");
    }
    Ok(())
}

fn scope_of(message: &Message, context: &StageContext, key: &str) -> Result<(), FactsError> {
    check_scope(
        message.room_id.as_deref(),
        message.task_id.as_deref(),
        message.stage_key.as_deref(),
        context,
        key,
    )
}

fn request_fact(
    conn: &Connection,
    context: &StageContext,
    key: &str,
    role: AgentRole,
    request_id: &str,
) -> Result<StageRequestFact, FactsError> {
    let Some(request) = rows::load_message(conn, request_id)? else {
        return Err(FactsError::Invalid(format!(
            "request {} does not exist",
            ratchet_domain::pytext::repr_str(request_id)
        )));
    };
    scope_of(&request, context, key)?;
    let recipient = request.recipient.as_deref().unwrap_or_default();
    if request.recipient_role.as_deref() != Some(role.as_str())
        || recipient.is_empty()
        || recipient.contains(':')
    {
        return invalid("request lacks expected recipient-role provenance");
    }
    let bindings = deliveries_for_message(conn, request_id)?;
    let replies = rows::replies_to(conn, request_id)?;
    let pending =
        || StageRequestFact::new(role, Some(request_id.to_owned()), RequestState::Pending);
    let Some(marker) = bindings.first() else {
        if !replies.is_empty() {
            return invalid("reply has no delivery binding");
        }
        return Ok(pending());
    };
    if bindings.len() != 1 {
        return invalid("request has contradictory delivery bindings");
    }
    check_scope(
        marker.room_id.as_deref(),
        marker.task_id.as_deref(),
        marker.stage_key.as_deref(),
        context,
        key,
    )?;
    let run_refs: Vec<&str> = marker
        .references
        .iter()
        .filter_map(|r| r.strip_prefix("run:"))
        .collect();
    let message_refs: Vec<&String> = marker
        .references
        .iter()
        .filter(|r| r.starts_with("message:"))
        .collect();
    if run_refs.len() != 1
        || message_refs.len() != 1
        || *message_refs[0] != format!("message:{request_id}")
        || marker.sender.as_deref() != Some(DELIVERY_SENDER)
        || marker.recipient != request.recipient
    {
        return invalid("invalid delivery marker provenance");
    }
    let run = rows::load_run(conn, run_refs[0])?;
    let Some(run) = run.filter(|run| {
        Some(run.agent.as_str()) == request.recipient.as_deref()
            && run.role == role
            && run.task_id == context.task_id
    }) else {
        return invalid("delivery Run provenance does not match the request");
    };
    let claims: Vec<&str> = marker
        .references
        .iter()
        .filter_map(|r| r.strip_prefix("reply-type:"))
        .collect();
    if claims.len() > 1 {
        return invalid("contradictory admitted reply types");
    }
    if let Some(claim) = claims.first() {
        match MessageType::parse(claim) {
            None => return invalid("unknown admitted reply type"),
            Some(MessageType::System) => return invalid("system cannot be an admitted reply"),
            Some(_) => {}
        }
    }
    if run.status != RunStatus::Succeeded {
        if !replies.is_empty() {
            return invalid("unsuccessful Run has materialized replies");
        }
        let state = if matches!(run.status, RunStatus::Failed | RunStatus::Cancelled) {
            RequestState::Failed
        } else {
            RequestState::Pending
        };
        return Ok(StageRequestFact::new(
            role,
            Some(request_id.to_owned()),
            state,
        ));
    }
    let Some(reply) = replies.first() else {
        // Successful provider output still needs canonical reply materialization.
        return Ok(pending());
    };
    if replies.len() != 1 {
        return invalid("request has contradictory replies");
    }
    scope_of(reply, context, key)?;
    if reply.run_id.as_deref() != Some(run.id.as_str())
        || Some(reply.sender.as_str()) != request.recipient.as_deref()
        || reply.recipient.as_deref() != Some(request.sender.as_str())
        || reply.blocking
        || reply.kind == MessageType::System
    {
        return invalid("reply is not a canonical delivery reply");
    }
    if claims.first().is_some_and(|c| *c != reply.kind.as_str()) {
        return invalid("reply contradicts delivery admission");
    }
    let outputs = rows::artifacts_for_run_kind(conn, &run.id, ArtifactKind::RunOutput)?;
    if outputs.len() != 1 || outputs[0].content.as_deref() != Some(reply.content.as_str()) {
        return invalid("reply does not match persisted delivery output");
    }
    Ok(StageRequestFact {
        role,
        request_id: Some(request_id.to_owned()),
        state: RequestState::Succeeded,
        reply_id: Some(reply.id.clone()),
        reply_type: Some(reply.kind),
    })
}

/// Budget exhaustion observed by `gate`, as a fact.
fn exhaustion(result: Result<(), BusError>) -> Result<Option<BudgetExhaustionFact>, FactsError> {
    match result {
        Ok(()) => Ok(None),
        Err(BusError::Store(err)) => Err(err.into()),
        Err(BusError::Policy(refusal)) => match refusal.budget() {
            Some((scope, dimension)) => Ok(Some(BudgetExhaustionFact { scope, dimension })),
            None => Err(FactsError::Invalid(refusal.to_string())),
        },
        Err(other) => Err(FactsError::Invalid(other.to_string())),
    }
}

/// Validate provenance of one stage occurrence's requests in one read
/// snapshot. With a gate, turn exhaustion is reported too (a zero blocking
/// allowance alone never blocks a nonblocking stage).
pub fn collect_stage_facts(
    conn: &Connection,
    definition: &ProtocolDefinition,
    context: &StageContext,
    expected_request_ids: &[(AgentRole, String)],
    gate: Option<&PolicyGate>,
) -> Result<StageFacts, FactsError> {
    let stage = stage_for_context(definition, context)?;
    if expected_request_ids
        .iter()
        .any(|(role, _)| !stage.participants.contains(role))
    {
        return invalid("request map contains undeclared roles");
    }
    if expected_request_ids.iter().any(|(_, id)| id.is_empty()) {
        return invalid("request and clarification IDs must be nonempty strings");
    }
    let ids: Vec<&String> = expected_request_ids.iter().map(|(_, id)| id).collect();
    if ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id)) {
        return invalid("duplicate request or clarification seed IDs");
    }
    let key = context.stage_key();
    snapshot(conn, || {
        let mut requests = Vec::new();
        for role in &stage.participants {
            match expected_request_ids.iter().find(|(r, _)| r == role) {
                None => requests.push(StageRequestFact::new(*role, None, RequestState::Missing)),
                Some((_, id)) => requests.push(request_fact(conn, context, &key, *role, id)?),
            }
        }
        let mut budget_exhaustion = None;
        if let Some(gate) = gate {
            budget_exhaustion = exhaustion(gate.check_turn_budget(
                conn,
                context.room_id.as_deref(),
                context.task_id.as_deref(),
            ))?;
            if budget_exhaustion.is_none() {
                let admission = StageAdmission::new(context.clone(), definition)
                    .map_err(|e| FactsError::Invalid(e.to_string()))?;
                budget_exhaustion = exhaustion(admission.check_turn_budget(conn))?;
            }
        }
        Ok(StageFacts {
            context: context.clone(),
            stage_key: key.clone(),
            requests,
            answers: Vec::new(),
            budget_exhaustion,
        })
    })
}
