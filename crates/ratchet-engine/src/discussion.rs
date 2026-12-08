//! Provider-free reconstruction of discussion progress from canonical
//! records (reference `ratchet/core/discussion_view.py`): the
//! `ratchet.discussion.v1` view that `discuss`, `inspect-discussion` and
//! `status` render. It never resumes, invokes or materializes anything.

use ratchet_domain::json::Json;
use ratchet_domain::protocol::{
    EvaluationStatus, ProtocolOutcome, StageEvaluation, decode_definition, evaluate_protocol,
    evaluate_stage, protocol_schedule, request_id,
};
use ratchet_domain::records::{ProtocolExecution, RUNNER_VERSION};
use ratchet_domain::vocab::AgentRole;
use ratchet_store::{StoreError, rooms, rows};
use rusqlite::Connection;

use crate::protocol_runner::{PROTOCOL_SENDER, ledger_revision, outcome_events};
use crate::stage_facts::{FactsError, collect_stage_facts, snapshot};

/// A safe, user-facing lookup diagnostic (reference `DiscussionLookupError`).
#[derive(Debug, thiserror::Error)]
pub enum LookupError {
    #[error("{0}")]
    NotFound(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Exact id, else a unique literal prefix.
pub fn resolve_execution(conn: &Connection, value: &str) -> Result<ProtocolExecution, LookupError> {
    if let Some(exact) = rooms::load_execution(conn, value)? {
        return Ok(exact);
    }
    let mut matches = if value.is_empty() {
        Vec::new()
    } else {
        rooms::executions_by_prefix(conn, value)?
    };
    match matches.len() {
        1 => Ok(matches.remove(0)),
        0 => Err(LookupError::NotFound(
            "Discussion does not exist.".to_owned(),
        )),
        _ => Err(LookupError::NotFound(
            "Ambiguous discussion ID prefix; use a longer prefix or exact ID.".to_owned(),
        )),
    }
}

/// The `ratchet.discussion.v1` envelope.
#[derive(Debug, Clone, Default)]
pub struct DiscussionView {
    pub execution_id: Option<String>,
    pub room_id: Option<String>,
    pub task_id: Option<String>,
    pub topic: Option<String>,
    pub protocol: Option<(String, String)>,
    pub progress: Option<Json>,
    pub outputs: Vec<Json>,
    pub last_observation: Option<Observation>,
    pub observations: Vec<Observation>,
    /// Whether `escalation` is the (shared) last observation.
    pub escalated: bool,
    pub next_action: Option<String>,
    /// `(code, message)`.
    pub error: Option<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct Observation {
    pub outcome: ProtocolOutcome,
    pub sequence: i64,
    pub created_at: String,
    /// Only the last observation carries a staleness flag.
    pub stale: Option<bool>,
}

impl Observation {
    fn to_json(&self) -> Json {
        let Json::Object(mut pairs) = self.outcome.to_json() else {
            unreachable!("outcome JSON is an object")
        };
        pairs.push(("sequence".to_owned(), Json::int(self.sequence)));
        pairs.push(("created_at".to_owned(), Json::str(&self.created_at)));
        pairs.push((
            "needs_human".to_owned(),
            Json::Bool(self.outcome.needs_human()),
        ));
        pairs.push((
            "next_action".to_owned(),
            Json::str(self.outcome.next_action()),
        ));
        if let Some(stale) = self.stale {
            pairs.push(("stale".to_owned(), Json::Bool(stale)));
        }
        Json::Object(pairs)
    }
}

impl DiscussionView {
    /// An envelope carrying only an error (pre-execution failures).
    pub fn error(code: &str, message: &str) -> DiscussionView {
        DiscussionView {
            error: Some((code.to_owned(), message.to_owned())),
            ..DiscussionView::default()
        }
    }

    pub fn to_json(&self) -> Json {
        let last = self.last_observation.as_ref().map(Observation::to_json);
        Json::object(vec![
            ("version", Json::str("ratchet.discussion.v1")),
            ("execution_id", Json::opt_str(self.execution_id.as_deref())),
            ("room_id", Json::opt_str(self.room_id.as_deref())),
            ("task_id", Json::opt_str(self.task_id.as_deref())),
            ("topic", Json::opt_str(self.topic.as_deref())),
            (
                "protocol",
                self.protocol
                    .as_ref()
                    .map_or(Json::Null, |(name, version)| {
                        Json::object(vec![
                            ("name", Json::str(name)),
                            ("version", Json::str(version)),
                        ])
                    }),
            ),
            ("progress", self.progress.clone().unwrap_or(Json::Null)),
            ("outputs", Json::Array(self.outputs.clone())),
            ("last_observation", last.clone().unwrap_or(Json::Null)),
            (
                "observations",
                Json::Array(self.observations.iter().map(Observation::to_json).collect()),
            ),
            (
                "escalation",
                if self.escalated {
                    last.unwrap_or(Json::Null)
                } else {
                    Json::Null
                },
            ),
            ("next_action", Json::opt_str(self.next_action.as_deref())),
            (
                "error",
                self.error.as_ref().map_or(Json::Null, |(code, message)| {
                    Json::object(vec![
                        ("code", Json::str(code)),
                        ("message", Json::str(message)),
                    ])
                }),
            ),
        ])
    }
}

/// Why view reconstruction stopped: invalid records, or the store.
enum ViewError {
    Invalid,
    Store(StoreError),
}

impl From<StoreError> for ViewError {
    fn from(err: StoreError) -> Self {
        ViewError::Store(err)
    }
}

impl From<FactsError> for ViewError {
    fn from(err: FactsError) -> Self {
        match err {
            FactsError::Store(err) => ViewError::Store(err),
            FactsError::Invalid(_) => ViewError::Invalid,
        }
    }
}

impl From<ratchet_domain::protocol::ProtocolFactsError> for ViewError {
    fn from(_: ratchet_domain::protocol::ProtocolFactsError) -> Self {
        ViewError::Invalid
    }
}

/// Build the view of one execution in one read snapshot.
pub fn build_discussion_view(
    conn: &Connection,
    execution: &ProtocolExecution,
) -> Result<DiscussionView, StoreError> {
    snapshot(conn, || {
        let mut view = DiscussionView {
            execution_id: Some(execution.id.clone()),
            room_id: execution.room_id.clone(),
            task_id: execution.task_id.clone(),
            topic: Some(execution.topic.clone()),
            ..DiscussionView::default()
        };
        match fill(conn, execution, &mut view) {
            Ok(()) => {}
            Err(ViewError::Store(err)) => return Err(err),
            Err(ViewError::Invalid) => {
                view.error = Some((
                    "invalid_ledger".to_owned(),
                    "Cannot validate discussion records.".to_owned(),
                ));
                view.next_action = Some(
                    "Inspect the pinned inputs and ledger integrity before resuming.".to_owned(),
                );
            }
        }
        Ok(view)
    })
}

fn fill(
    conn: &Connection,
    execution: &ProtocolExecution,
    view: &mut DiscussionView,
) -> Result<(), ViewError> {
    let mut observations = Vec::new();
    for event in outcome_events(conn, &execution.id)? {
        let outcome = ProtocolOutcome::parse(&event.content).map_err(|_| ViewError::Invalid)?;
        if outcome.execution_id != execution.id
            || event.sender.as_deref() != Some(PROTOCOL_SENDER)
            || (event.room_id.as_deref(), event.task_id.as_deref())
                != (execution.room_id.as_deref(), execution.task_id.as_deref())
        {
            return Err(ViewError::Invalid);
        }
        observations.push(Observation {
            outcome,
            sequence: event.sequence.unwrap_or_default(),
            created_at: event.created_at.clone(),
            stale: None,
        });
    }
    view.observations = observations.clone();
    if let Some(latest) = observations.last() {
        let mut latest = latest.clone();
        latest.stale = Some(latest.outcome.ledger_revision != ledger_revision(conn, execution)?);
        view.escalated = latest.outcome.needs_human();
        view.next_action = Some(latest.outcome.next_action());
        view.last_observation = Some(latest);
    }
    if view
        .last_observation
        .as_ref()
        .is_none_or(|o| o.stale == Some(true))
    {
        view.next_action = Some(format!(
            "No current outcome is recorded. Inspect ledger progress, then run ratchet discuss --resume {} for recovery.",
            execution.id
        ));
    }
    if execution.runner_version != RUNNER_VERSION {
        return Err(ViewError::Invalid);
    }
    let definition =
        decode_definition(&execution.definition_snapshot, &execution.definition_digest)
            .map_err(|_| ViewError::Invalid)?;
    view.protocol = Some((definition.name.clone(), definition.version.clone()));

    let schedule = protocol_schedule(&definition);
    let mut results: Vec<StageEvaluation> = Vec::new();
    let mut stages = Vec::new();
    for (stage, occurrence) in &schedule {
        let context = ratchet_domain::protocol::StageContext {
            protocol_name: definition.name.clone(),
            protocol_version: definition.version.clone(),
            execution_key: execution.execution_key.clone(),
            stage_id: stage.id.clone(),
            occurrence_index: *occurrence,
            room_id: execution.room_id.clone(),
            task_id: execution.task_id.clone(),
        };
        let stage_key = context.stage_key();
        let mut requests: Vec<(AgentRole, String)> = Vec::new();
        for role in &stage.participants {
            let mid = request_id(&execution.id, &stage_key, *role);
            if rows::load_message(conn, &mid)?.is_some() {
                requests.push((*role, mid));
            }
        }
        let facts = collect_stage_facts(conn, &definition, &context, &requests, None)?;
        let evaluation = evaluate_stage(&definition, &facts)?;
        stages.push(Json::object(vec![
            ("stage", Json::str(&stage.id)),
            ("occurrence", Json::int(*occurrence)),
            ("stage_key", Json::str(&stage_key)),
            ("status", Json::str(evaluation.status.as_str())),
            ("reason", Json::str(evaluation.reason.as_str())),
            (
                "requests",
                Json::Array(
                    facts
                        .requests
                        .iter()
                        .map(|r| {
                            Json::object(vec![
                                ("role", Json::str(r.role.as_str())),
                                ("request_id", Json::opt_str(r.request_id.as_deref())),
                                ("state", Json::str(r.state.as_str())),
                                ("reply_id", Json::opt_str(r.reply_id.as_deref())),
                            ])
                        })
                        .collect(),
                ),
            ),
        ]));
        for mid in &evaluation.supporting_message_ids {
            let message = rows::load_message(conn, mid)?.ok_or(ViewError::Invalid)?;
            view.outputs.push(Json::object(vec![
                ("message_id", Json::str(mid)),
                ("sender", Json::str(&message.sender)),
                ("type", Json::str(message.kind.as_str())),
                ("content", Json::str(&message.content)),
                ("stage", Json::str(&stage.id)),
                ("occurrence", Json::int(*occurrence)),
            ]));
        }
        let complete = evaluation.status == EvaluationStatus::Complete;
        results.push(evaluation);
        if !complete {
            break;
        }
    }
    let protocol = evaluate_protocol(&definition, &results)?;
    let completed = results
        .iter()
        .filter(|r| r.status == EvaluationStatus::Complete)
        .count();
    view.progress = Some(Json::object(vec![
        ("status", Json::str(protocol.status.as_str())),
        ("reason", Json::str(protocol.reason.as_str())),
        ("completed_stages", Json::int(completed as i64)),
        ("total_stages", Json::int(schedule.len() as i64)),
        ("stages", Json::Array(stages)),
        (
            "synthesis_message_ids",
            Json::Array(
                protocol
                    .synthesis_message_ids
                    .iter()
                    .map(Json::str)
                    .collect(),
            ),
        ),
    ]));
    // Another runner may progress between a caller's result and its outcome
    // transaction; that older observation is not presented as current.
    let output_ids: Vec<&str> = view
        .outputs
        .iter()
        .filter_map(|o| o.get("message_id").and_then(Json::as_str))
        .collect();
    if let Some(latest) = view.last_observation.as_mut()
        && latest.outcome.stop_reason != "input_refused"
        && (latest.outcome.output_ids != output_ids
            || (latest.outcome.stop_reason == "complete")
                != (protocol.status == EvaluationStatus::Complete))
    {
        latest.stale = Some(true);
        view.next_action = Some(format!(
            "The last observation differs from ledger progress. Inspect the records, then run ratchet discuss --resume {}.",
            execution.id
        ));
    }
    Ok(())
}
