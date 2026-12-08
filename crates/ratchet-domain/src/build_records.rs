//! Durable build records (reference `ratchet/storage/models.py` P6.2/P6.3
//! payloads): canonical JSON persisted as REPORT artifacts, plus the on-disk
//! baseline manifest.

use crate::json::{Json, parse_strict};

/// `ratchet.build.request.v1`: the full prompt and pinned implementer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildRequestRecord {
    pub task_id: String,
    pub prompt: String,
    pub implementer: String,
    pub model: Option<String>,
}

impl BuildRequestRecord {
    pub fn encode(&self) -> String {
        Json::object(vec![
            ("schema_version", Json::str("ratchet.build.request.v1")),
            ("task_id", Json::str(&self.task_id)),
            ("prompt", Json::str(&self.prompt)),
            ("implementer", Json::str(&self.implementer)),
            ("model", Json::opt_str(self.model.as_deref())),
        ])
        .canonical()
    }

    pub fn decode(content: &str) -> Option<BuildRequestRecord> {
        let value = parse_strict(content, 64).ok()?;
        if value.get("schema_version")?.as_str()? != "ratchet.build.request.v1" {
            return None;
        }
        let prompt = value.get("prompt")?.as_str()?;
        if prompt.trim().is_empty() {
            return None;
        }
        Some(BuildRequestRecord {
            task_id: value.get("task_id")?.as_str()?.to_owned(),
            prompt: prompt.to_owned(),
            implementer: value.get("implementer")?.as_str()?.to_owned(),
            model: match value.get("model") {
                None | Some(Json::Null) => None,
                Some(v) => Some(v.as_str()?.to_owned()),
            },
        })
    }
}

/// `ratchet.build.baseline.v1`: the ledger pin of a published snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselinePin {
    pub task_id: String,
    pub manifest_digest: String,
    pub file_count: usize,
    pub oversized_count: usize,
}

impl BaselinePin {
    pub fn encode(&self) -> String {
        Json::object(vec![
            ("schema_version", Json::str("ratchet.build.baseline.v1")),
            ("task_id", Json::str(&self.task_id)),
            ("manifest_digest", Json::str(&self.manifest_digest)),
            ("file_count", Json::Int(self.file_count.to_string())),
            (
                "oversized_count",
                Json::Int(self.oversized_count.to_string()),
            ),
        ])
        .canonical()
    }

    pub fn decode(content: &str) -> Option<BaselinePin> {
        let value = parse_strict(content, 64).ok()?;
        if value.get("schema_version")?.as_str()? != "ratchet.build.baseline.v1" {
            return None;
        }
        let count = |k: &str| match value.get(k) {
            Some(Json::Int(d)) => d.parse::<usize>().ok(),
            _ => None,
        };
        Some(BaselinePin {
            task_id: value.get("task_id")?.as_str()?.to_owned(),
            manifest_digest: value.get("manifest_digest")?.as_str()?.to_owned(),
            file_count: count("file_count")?,
            oversized_count: count("oversized_count")?,
        })
    }
}

/// `ratchet.build.baseline.manifest.v1` (`.ratchet/baselines/<task>/manifest.json`).
pub fn encode_manifest(task_id: &str, files: &[(String, String)], oversized: &[String]) -> String {
    Json::object(vec![
        (
            "schema_version",
            Json::str("ratchet.build.baseline.manifest.v1"),
        ),
        ("task_id", Json::str(task_id)),
        (
            "files",
            Json::Object(
                files
                    .iter()
                    .map(|(p, d)| (p.clone(), Json::str(d)))
                    .collect(),
            ),
        ),
        (
            "oversized_paths",
            Json::Array(oversized.iter().map(Json::str).collect()),
        ),
    ])
    .canonical()
}

/// `ratchet.build.loop.v1`: why a bounded fix loop parked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopRecord {
    pub task_id: String,
    pub reason: &'static str,
    pub fix_runs_used: usize,
    pub last_review_artifact_id: Option<String>,
    pub last_fix_packet_artifact_id: Option<String>,
    pub last_diff_artifact_id: Option<String>,
}

impl LoopRecord {
    pub fn encode(&self) -> String {
        Json::object(vec![
            ("schema_version", Json::str("ratchet.build.loop.v1")),
            ("task_id", Json::str(&self.task_id)),
            ("reason", Json::str(self.reason)),
            ("fix_runs_used", Json::Int(self.fix_runs_used.to_string())),
            (
                "last_review_artifact_id",
                Json::opt_str(self.last_review_artifact_id.as_deref()),
            ),
            (
                "last_fix_packet_artifact_id",
                Json::opt_str(self.last_fix_packet_artifact_id.as_deref()),
            ),
            (
                "last_diff_artifact_id",
                Json::opt_str(self.last_diff_artifact_id.as_deref()),
            ),
        ])
        .canonical()
    }
}

/// `ratchet.room.plan_freeze.v1`: the human freeze of one planner-authored
/// plan (P7.3), and the chain edge when it supersedes a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomPlanFreeze {
    pub room_id: String,
    pub task_id: String,
    pub plan_artifact_id: String,
    pub supersedes_plan_artifact_id: Option<String>,
    /// The canonical planner clarification-response reply frozen.
    pub source_message_id: String,
    /// The delivery run that authored that reply.
    pub source_run_id: String,
    /// `human:<id>`.
    pub frozen_by: String,
}

impl RoomPlanFreeze {
    pub fn encode(&self) -> String {
        Json::object(vec![
            ("schema_version", Json::str("ratchet.room.plan_freeze.v1")),
            ("room_id", Json::str(&self.room_id)),
            ("task_id", Json::str(&self.task_id)),
            ("plan_artifact_id", Json::str(&self.plan_artifact_id)),
            (
                "supersedes_plan_artifact_id",
                Json::opt_str(self.supersedes_plan_artifact_id.as_deref()),
            ),
            ("source_message_id", Json::str(&self.source_message_id)),
            ("source_run_id", Json::str(&self.source_run_id)),
            ("frozen_by", Json::str(&self.frozen_by)),
        ])
        .canonical()
    }

    pub fn decode(content: &str) -> Option<RoomPlanFreeze> {
        let value = parse_strict(content, 64).ok()?;
        let Json::Object(pairs) = &value else {
            return None;
        };
        const FIELDS: [&str; 8] = [
            "schema_version",
            "room_id",
            "task_id",
            "plan_artifact_id",
            "supersedes_plan_artifact_id",
            "source_message_id",
            "source_run_id",
            "frozen_by",
        ];
        if !pairs.iter().all(|(k, _)| FIELDS.contains(&k.as_str()))
            || value.get("schema_version")?.as_str()? != "ratchet.room.plan_freeze.v1"
        {
            return None;
        }
        let id = |name: &str| {
            value
                .get(name)
                .and_then(Json::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let supersedes_plan_artifact_id = match value.get("supersedes_plan_artifact_id") {
            None | Some(Json::Null) => None,
            Some(_) => Some(id("supersedes_plan_artifact_id")?),
        };
        Some(RoomPlanFreeze {
            room_id: id("room_id")?,
            task_id: id("task_id")?,
            plan_artifact_id: id("plan_artifact_id")?,
            supersedes_plan_artifact_id,
            source_message_id: id("source_message_id")?,
            source_run_id: id("source_run_id")?,
            frozen_by: id("frozen_by")?,
        })
    }
}
