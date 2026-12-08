//! Records as the reference's `model_dump(mode="json")` produces them —
//! field order, enum values, and pydantic's UTC timestamp form (`...Z`).
//! These back every JSON surface a command prints (`task-create`,
//! `message-send`, `history --json`, `inspect --json`) and the server's
//! response bodies.

use crate::Workspace;
use crate::json::{Json, parse_strict};
use crate::records::{
    Approval, Artifact, Decision, EventLogEntry, EvidenceRecord, Finding, Message, Room, Run, Task,
};

/// Pydantic's JSON form of a stored ISO-8601 UTC timestamp: identical to
/// `isoformat()` except that a zero offset is written `Z`.
pub fn pydantic_ts(stored: &str) -> String {
    match stored.strip_suffix("+00:00") {
        Some(base) => format!("{base}Z"),
        None => stored.to_owned(),
    }
}

/// `datetime.isoformat(timespec="seconds")` of a stored timestamp.
pub fn iso_seconds(stored: &str) -> String {
    match (stored.find('.'), stored.rfind('+')) {
        (Some(dot), Some(plus)) if dot < plus => format!("{}{}", &stored[..dot], &stored[plus..]),
        _ => stored.to_owned(),
    }
}

/// Python `str(datetime)`: `isoformat()` with a space separator.
pub fn str_ts(stored: &str) -> String {
    stored.replacen('T', " ", 1)
}

fn opt(value: Option<&str>) -> Json {
    Json::opt_str(value)
}

fn opt_ts(value: Option<&str>) -> Json {
    value.map_or(Json::Null, |v| Json::Str(pydantic_ts(v)))
}

fn opt_int(value: Option<i64>) -> Json {
    value.map_or(Json::Null, Json::int)
}

fn strings(items: &[String]) -> Json {
    Json::Array(items.iter().map(Json::str).collect())
}

pub fn task(task: &Task) -> Json {
    Json::object(vec![
        ("id", Json::str(&task.id)),
        ("title", Json::str(&task.title)),
        ("state", Json::str(task.state.as_str())),
        ("room_id", opt(task.room_id.as_deref())),
        ("workspace_id", opt(task.workspace_id.as_deref())),
        ("created_at", Json::Str(pydantic_ts(&task.created_at))),
        ("updated_at", Json::Str(pydantic_ts(&task.updated_at))),
    ])
}

pub fn run(run: &Run) -> Json {
    Json::object(vec![
        ("id", Json::str(&run.id)),
        ("task_id", opt(run.task_id.as_deref())),
        ("agent", Json::str(&run.agent)),
        ("role", Json::str(run.role.as_str())),
        ("model", opt(run.model.as_deref())),
        ("status", Json::str(run.status.as_str())),
        ("input_size", opt_int(run.input_size)),
        ("output_size", opt_int(run.output_size)),
        ("cost_usd", run.cost_usd.map_or(Json::Null, Json::Float)),
        ("resolved_model", opt(run.resolved_model.as_deref())),
        ("adapter_version", opt(run.adapter_version.as_deref())),
        ("backend", opt(run.backend.as_deref())),
        (
            "external_session_ref",
            opt(run.external_session_ref.as_deref()),
        ),
        ("started_at", Json::Str(pydantic_ts(&run.started_at))),
        ("ended_at", opt_ts(run.ended_at.as_deref())),
    ])
}

pub fn message(message: &Message) -> Json {
    Json::object(vec![
        ("id", Json::str(&message.id)),
        ("stage_key", opt(message.stage_key.as_deref())),
        ("sender", Json::str(&message.sender)),
        ("recipient", opt(message.recipient.as_deref())),
        ("recipient_role", opt(message.recipient_role.as_deref())),
        ("run_id", opt(message.run_id.as_deref())),
        ("reply_to_id", opt(message.reply_to_id.as_deref())),
        ("room_id", opt(message.room_id.as_deref())),
        ("task_id", opt(message.task_id.as_deref())),
        ("type", Json::str(message.kind.as_str())),
        ("content", Json::str(&message.content)),
        ("blocking", Json::Bool(message.blocking)),
        ("references", strings(&message.references)),
        ("created_at", Json::Str(pydantic_ts(&message.created_at))),
    ])
}

pub fn evidence(record: &EvidenceRecord) -> Json {
    Json::object(vec![
        ("id", Json::str(&record.id)),
        ("kind", Json::str(record.kind.as_str())),
        ("task_id", Json::str(&record.task_id)),
        ("run_id", opt(record.run_id.as_deref())),
        ("tool_run_id", opt(record.tool_run_id.as_deref())),
        ("artifact_id", opt(record.artifact_id.as_deref())),
        ("produced_by", Json::str(&record.produced_by)),
        ("created_at", Json::Str(pydantic_ts(&record.created_at))),
    ])
}

pub fn approval(approval: &Approval) -> Json {
    Json::object(vec![
        ("id", Json::str(&approval.id)),
        ("action", Json::str(approval.action.as_str())),
        ("requested_by", opt(approval.requested_by.as_deref())),
        ("reason", opt(approval.reason.as_deref())),
        ("status", Json::str(approval.status.as_str())),
        ("decided_by", opt(approval.decided_by.as_deref())),
        ("decided_at", opt_ts(approval.decided_at.as_deref())),
        ("task_id", opt(approval.task_id.as_deref())),
        ("created_at", Json::Str(pydantic_ts(&approval.created_at))),
    ])
}

pub fn artifact(artifact: &Artifact) -> Json {
    Json::object(vec![
        ("id", Json::str(&artifact.id)),
        ("task_id", opt(artifact.task_id.as_deref())),
        ("room_id", opt(artifact.room_id.as_deref())),
        ("run_id", opt(artifact.run_id.as_deref())),
        ("kind", Json::str(artifact.kind.as_str())),
        ("content_ref", opt(artifact.content_ref.as_deref())),
        ("content", opt(artifact.content.as_deref())),
        ("created_at", Json::Str(pydantic_ts(&artifact.created_at))),
    ])
}

pub fn workspace(workspace: &Workspace) -> Json {
    Json::object(vec![
        ("id", Json::str(&workspace.id)),
        ("name", Json::str(&workspace.name)),
        ("path", opt(workspace.path.as_deref())),
        ("kind", Json::str(workspace.kind.as_str())),
        ("active_room_id", opt(workspace.active_room_id.as_deref())),
        ("created_at", Json::Str(pydantic_ts(&workspace.created_at))),
    ])
}

pub fn room(room: &Room) -> Json {
    Json::object(vec![
        ("id", Json::str(&room.id)),
        ("name", Json::str(&room.name)),
        ("workspace_id", opt(room.workspace_id.as_deref())),
        (
            "members",
            Json::Array(
                room.members
                    .iter()
                    .map(|m| {
                        let mut fields =
                            vec![("agent", Json::str(&m.agent)), ("role", Json::str(&m.role))];
                        if let Some(model) = &m.model {
                            fields.push(("model", Json::str(model)));
                        }
                        Json::object(fields)
                    })
                    .collect(),
            ),
        ),
        ("active_task_id", opt(room.active_task_id.as_deref())),
        ("status", Json::str(room.status.as_str())),
        ("updated_at", Json::Str(pydantic_ts(&room.updated_at))),
        ("closed_at", opt_ts(room.closed_at.as_deref())),
        ("created_at", Json::Str(pydantic_ts(&room.created_at))),
    ])
}

pub fn event(event: &EventLogEntry) -> Json {
    Json::object(vec![
        ("sequence", opt_int(event.sequence)),
        ("stage_key", opt(event.stage_key.as_deref())),
        ("room_id", opt(event.room_id.as_deref())),
        ("task_id", opt(event.task_id.as_deref())),
        ("sender", opt(event.sender.as_deref())),
        ("recipient", opt(event.recipient.as_deref())),
        ("type", Json::str(event.kind.as_str())),
        ("content", Json::str(&event.content)),
        ("references", strings(&event.references)),
        ("created_at", Json::Str(pydantic_ts(&event.created_at))),
    ])
}

pub fn decision(decision: &Decision) -> Json {
    Json::object(vec![
        ("id", Json::str(&decision.id)),
        ("statement", Json::str(&decision.statement)),
        ("rationale", opt(decision.rationale.as_deref())),
        ("proposed_by", opt(decision.proposed_by.as_deref())),
        ("supported_by", strings(&decision.supported_by)),
        ("challenged_by", strings(&decision.challenged_by)),
        ("verified_by", opt(decision.verified_by.as_deref())),
        ("accepted_by", opt(decision.accepted_by.as_deref())),
        (
            "alternatives_considered",
            strings(&decision.alternatives_considered),
        ),
        (
            "primary_objection",
            opt(decision.primary_objection.as_deref()),
        ),
        ("status", Json::str(decision.status.as_str())),
        ("room_id", opt(decision.room_id.as_deref())),
        ("task_id", opt(decision.task_id.as_deref())),
        ("references", strings(&decision.references)),
        ("source_reply_id", opt(decision.source_reply_id.as_deref())),
        (
            "supersedes_decision_id",
            opt(decision.supersedes_decision_id.as_deref()),
        ),
        ("created_at", Json::Str(pydantic_ts(&decision.created_at))),
    ])
}

pub fn finding(finding: &Finding) -> Json {
    let location = finding
        .location_json
        .as_deref()
        .and_then(|text| parse_strict(text, 64).ok())
        .unwrap_or(Json::Null);
    Json::object(vec![
        ("id", Json::str(&finding.id)),
        ("room_id", Json::str(&finding.room_id)),
        ("task_id", Json::str(&finding.task_id)),
        ("review_artifact_id", Json::str(&finding.review_artifact_id)),
        ("review_run_id", Json::str(&finding.review_run_id)),
        ("source_finding_id", Json::str(&finding.source_finding_id)),
        ("severity", Json::str(&finding.severity)),
        ("title", Json::str(&finding.title)),
        ("description", Json::str(&finding.description)),
        ("requested_change", Json::str(&finding.requested_change)),
        (
            "validation_expectation",
            Json::str(&finding.validation_expectation),
        ),
        ("location", location),
        ("created_at", Json::Str(pydantic_ts(&finding.created_at))),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pydantic_timestamps() {
        assert_eq!(
            pydantic_ts("2024-01-02T03:04:05.120000+00:00"),
            "2024-01-02T03:04:05.120000Z"
        );
        assert_eq!(
            pydantic_ts("2024-01-02T03:04:05+00:00"),
            "2024-01-02T03:04:05Z"
        );
        assert_eq!(
            str_ts("2024-01-02T03:04:05+00:00"),
            "2024-01-02 03:04:05+00:00"
        );
    }

    #[test]
    fn indented_like_python() {
        let value = Json::object(vec![
            ("a", Json::Array(Vec::new())),
            ("b", Json::Object(Vec::new())),
            (
                "c",
                Json::Array(vec![Json::int(1), Json::object(vec![("d", Json::Null)])]),
            ),
            ("e", Json::str("ş")),
        ]);
        assert_eq!(
            value.python_indented(2),
            "{\n  \"a\": [],\n  \"b\": {},\n  \"c\": [\n    1,\n    {\n      \"d\": null\n    }\n  ],\n  \"e\": \"\\u015f\"\n}"
        );
    }
}
