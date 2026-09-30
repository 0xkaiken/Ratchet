//! Ledger-derived build position (reference `relay/core/build_ledger.py`,
//! P6.3). `relay build` and `relay continue` share one stage driver; this is
//! its read model. Every fact comes from durable records — dispatch markers,
//! run rows, artifacts, evidence and event order — never from guesses.
//!
//! Records that belong to later slices (stage-signal exchanges, plan
//! revisions, Room-bound tasks) are refused as not yet ported instead of
//! being misread.

use std::collections::{BTreeMap, HashMap};

use relay_domain::build_records::{BaselinePin, BuildRequestRecord};
use relay_domain::records::{
    Artifact, ArtifactKind, EventLogEntry, EventType, EvidenceRecord, Run, RunStatus, Task, ToolRun,
};
use relay_domain::review::decode_fix_packet;
use relay_domain::signal::parse_stage_signal;
use relay_domain::vocab::{EvidenceKind, TaskState};
use relay_store::rows;
use rusqlite::Connection;

use crate::BuildError;

pub const BUILD_SENDER: &str = "relay:build";

fn refuse<T>(code: &'static str, message: String) -> Result<T, BuildError> {
    Err(BuildError::Refusal {
        code: Some(code),
        message,
    })
}

fn unported<T>(what: &'static str, slice: &'static str) -> Result<T, BuildError> {
    Err(BuildError::Unported { what, slice })
}

/// The `BUILD_RUN_DISPATCHED` binding marker committed in a run's Tx1.
pub fn dispatch_marker(
    task_id: &str,
    run_id: &str,
    stage: &str,
    attempt: Option<usize>,
) -> EventLogEntry {
    let mut references = vec![
        format!("task:{task_id}"),
        format!("run:{run_id}"),
        format!("build_stage:{stage}"),
    ];
    if (stage == "implement" || stage == "fix")
        && let Some(attempt) = attempt
    {
        references.push(format!("build_attempt:{attempt}"));
    }
    let mut entry = EventLogEntry::new(
        EventType::BuildRunDispatched,
        format!("build stage '{stage}' dispatched as run {run_id}"),
        references,
    );
    entry.task_id = Some(task_id.to_owned());
    entry.sender = Some(BUILD_SENDER.to_owned());
    entry
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextAction {
    CollectContext,
    Plan,
    Advance,
    Dispatch,
    Verify,
    Review,
    Stop,
}

#[derive(Debug, Clone)]
pub struct AttemptRecords {
    pub run: Run,
    pub diff_artifact: Option<Artifact>,
    pub implementation_produced: Option<EvidenceRecord>,
    pub verification_tool_run: Option<ToolRun>,
    pub test_result_artifact: Option<Artifact>,
    pub tests_passed: Option<EvidenceRecord>,
    pub fix_packet: Option<Artifact>,
}

#[derive(Debug, Clone)]
pub struct BuildPosition {
    pub task: Task,
    pub request: BuildRequestRecord,
    pub baseline_pin: Option<BaselinePin>,
    pub plan_artifact: Option<Artifact>,
    pub plan_run: Option<Run>,
    pub impl_runs: Vec<Run>,
    pub impl_attempts: Vec<usize>,
    pub latest_records: Option<AttemptRecords>,
    pub pending_input: Option<Artifact>,
    pub in_flight_runs: Vec<Run>,
    pub in_flight_tool_runs: Vec<ToolRun>,
    pub next_action: NextAction,
    pub advance_target: Option<TaskState>,
    pub needs_baseline_capture: bool,
    pub last_diff_artifact_id: Option<String>,
    pub last_review_artifact_id: Option<String>,
    pub last_fix_packet_artifact_id: Option<String>,
}

impl BuildPosition {
    /// Build attempts across all invocations.
    pub fn attempts(&self) -> usize {
        self.impl_attempts.last().copied().unwrap_or(0)
    }

    /// Cumulative fix attempts — the `budget.max_fix_loops` currency.
    pub fn fix_runs_used(&self) -> usize {
        self.attempts().saturating_sub(1)
    }
}

/// The task's single REPORT artifact containing `schema` (or a refusal).
fn single_report(
    conn: &Connection,
    task_id: &str,
    schema: &str,
) -> Result<Option<Artifact>, BuildError> {
    let matching: Vec<Artifact> =
        rows::artifacts_for_task_kind(conn, task_id, ArtifactKind::Report)?
            .into_iter()
            .filter(|a| a.content.as_deref().is_some_and(|c| c.contains(schema)))
            .collect();
    if matching.len() > 1 {
        return refuse(
            "ledger_inconsistent",
            format!("task '{task_id}' has multiple '{schema}' records"),
        );
    }
    Ok(matching.into_iter().next())
}

fn pending_input(records: Option<&AttemptRecords>) -> Option<Artifact> {
    let records = records?;
    if let Some(tool_run) = &records.verification_tool_run
        && tool_run.status == RunStatus::Failed
        && tool_run.result_ref.is_some()
        && records.test_result_artifact.is_some()
    {
        return records.test_result_artifact.clone();
    }
    records.fix_packet.clone()
}

struct Marker {
    stage: String,
    seq: i64,
    attempt: Option<usize>,
}

fn ref_values<'a>(entry: &'a EventLogEntry, prefix: &str) -> Vec<&'a str> {
    entry
        .references
        .iter()
        .filter_map(|r| r.strip_prefix(prefix))
        .collect()
}

pub fn derive_position(conn: &Connection, task_id: &str) -> Result<BuildPosition, BuildError> {
    let Some(task) = rows::load_task(conn, task_id)? else {
        return refuse("no_task", format!("task '{task_id}' does not exist"));
    };
    if task.room_id.is_some() {
        return unported("builds of Room-bound tasks", "R6");
    }
    if rows::count_messages_for_task(conn, &task.id)? > 0
        || !rows::events_of_type_for_task(conn, EventType::MessageDelivered, &task.id)?.is_empty()
    {
        return unported("builds with stage-signal exchanges", "R4");
    }

    // --- build-run provenance ---------------------------------------------
    let mut bound: BTreeMap<String, Marker> = BTreeMap::new();
    for marker in rows::events_of_type_for_task(conn, EventType::BuildRunDispatched, &task.id)? {
        let seq = marker.sequence.unwrap_or(0);
        let run_refs = ref_values(&marker, "run:");
        let stage_refs = ref_values(&marker, "build_stage:");
        let attempt_refs = ref_values(&marker, "build_attempt:");
        let cont_refs = ref_values(&marker, "build_continuation:");
        let reply_refs = ref_values(&marker, "signal_reply:");
        let stage_ok = stage_refs.len() == 1
            && ["plan", "implement", "fix", "review"].contains(&stage_refs[0]);
        if run_refs.len() != 1
            || !stage_ok
            || attempt_refs.len() > 1
            || cont_refs.len() > 1
            || reply_refs.len() > 1
            || cont_refs.is_empty() != reply_refs.is_empty()
            || marker.sender.as_deref() != Some(BUILD_SENDER)
        {
            return refuse(
                "ledger_inconsistent",
                format!("build dispatch marker seq={seq} is malformed"),
            );
        }
        let attempt = match attempt_refs.first() {
            None => None,
            Some(text) if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) => {
                text.parse::<usize>().ok()
            }
            Some(_) => {
                return refuse(
                    "ledger_inconsistent",
                    format!("build dispatch marker seq={seq} has a bad attempt ref"),
                );
            }
        };
        let impl_stage = stage_refs[0] == "implement" || stage_refs[0] == "fix";
        if attempt.is_none() == impl_stage {
            return refuse(
                "ledger_inconsistent",
                format!("build dispatch marker seq={seq} mismatches its stage"),
            );
        }
        if !cont_refs.is_empty() {
            if stage_refs[0] == "plan" {
                return refuse(
                    "ledger_inconsistent",
                    format!(
                        "build dispatch marker seq={seq} carries continuation refs on a plan stage"
                    ),
                );
            }
            return unported("builds with stage-signal continuations", "R4");
        }
        if bound.contains_key(run_refs[0]) {
            return refuse(
                "ledger_inconsistent",
                format!("run '{}' carries two build dispatch markers", run_refs[0]),
            );
        }
        bound.insert(
            run_refs[0].to_owned(),
            Marker {
                stage: stage_refs[0].to_owned(),
                seq,
                attempt,
            },
        );
    }

    let task_runs = rows::runs_for_task(conn, &task.id)?;
    let unattributed: Vec<&str> = task_runs
        .iter()
        .filter(|r| !bound.contains_key(&r.id))
        .map(|r| r.id.as_str())
        .collect();
    if !unattributed.is_empty() {
        return refuse(
            "unattributed_runs",
            format!(
                "task '{}' has task-scoped runs bound to neither build nor delivery provenance: {}",
                task.id,
                unattributed.join(", ")
            ),
        );
    }
    let mut bound_runs: HashMap<String, Run> = HashMap::new();
    for run_id in bound.keys() {
        match rows::load_run(conn, run_id)? {
            Some(run) if run.task_id.as_deref() == Some(task.id.as_str()) => {
                bound_runs.insert(run_id.clone(), run);
            }
            _ => {
                return refuse(
                    "ledger_inconsistent",
                    format!("build dispatch marker names run '{run_id}' outside this task"),
                );
            }
        }
    }

    // --- durable build records ---------------------------------------------
    let Some(request_artifact) = single_report(conn, &task.id, "relay.build.request.v1")? else {
        return refuse(
            "no_request",
            format!(
                "task '{}' has no durable build request (relay.build.request.v1)",
                task.id
            ),
        );
    };
    let Some(request) =
        BuildRequestRecord::decode(request_artifact.content.as_deref().unwrap_or_default())
    else {
        return refuse(
            "ledger_inconsistent",
            format!(
                "task '{}' has an undecodable 'relay.build.request.v1' record: ValidationError",
                task.id
            ),
        );
    };
    if request.task_id != task.id {
        return refuse(
            "ledger_inconsistent",
            format!(
                "task '{}' has a 'relay.build.request.v1' record naming a different task",
                task.id
            ),
        );
    }
    let pin = match single_report(conn, &task.id, "relay.build.baseline.v1")? {
        None => None,
        Some(artifact) => {
            let Some(pin) = BaselinePin::decode(artifact.content.as_deref().unwrap_or_default())
            else {
                return refuse(
                    "ledger_inconsistent",
                    format!(
                        "task '{}' has an undecodable 'relay.build.baseline.v1' record: ValidationError",
                        task.id
                    ),
                );
            };
            if pin.task_id != task.id {
                return refuse(
                    "ledger_inconsistent",
                    format!(
                        "task '{}' has a 'relay.build.baseline.v1' record naming a different task",
                        task.id
                    ),
                );
            }
            Some(pin)
        }
    };

    let reports = rows::artifacts_for_task_kind(conn, &task.id, ArtifactKind::Report)?;
    if reports.iter().any(|a| {
        a.content
            .as_deref()
            .is_some_and(|c| c.contains("\"relay.plan_revision.v1\""))
    }) {
        return unported("builds with plan revisions", "R4");
    }
    if reports.iter().any(|a| {
        a.content
            .as_deref()
            .is_some_and(|c| c.contains("\"relay.room.plan_freeze.v1\""))
    }) {
        return unported("builds of Room-frozen plans", "R6");
    }

    let plans = rows::artifacts_for_task_kind(conn, &task.id, ArtifactKind::Plan)?;
    let mut plan_artifact = None;
    let mut plan_run = None;
    if !plans.is_empty() {
        let roots: Vec<&Artifact> = plans
            .iter()
            .filter(|p| {
                p.run_id
                    .as_ref()
                    .and_then(|r| bound.get(r))
                    .is_some_and(|m| m.stage == "plan")
            })
            .collect();
        if roots.len() != 1 {
            return refuse(
                "ledger_inconsistent",
                format!("task '{}' has {} root plan artifacts", task.id, roots.len()),
            );
        }
        let root = roots[0].clone();
        let leftover: Vec<&str> = plans
            .iter()
            .filter(|p| p.id != root.id)
            .map(|p| p.id.as_str())
            .collect();
        if !leftover.is_empty() {
            return refuse(
                "ledger_inconsistent",
                format!(
                    "task '{}' has plan artifacts outside the revision chain: {}",
                    task.id,
                    leftover.join(", ")
                ),
            );
        }
        let Some(run) = rows::load_run(conn, root.run_id.as_deref().unwrap_or_default())? else {
            return refuse(
                "ledger_inconsistent",
                format!("plan artifact '{}' has no resolvable author run", root.id),
            );
        };
        plan_artifact = Some(root);
        plan_run = Some(run);
    }

    // --- implementation attempts --------------------------------------------
    let mut impl_markers: Vec<(i64, String, usize)> = bound
        .iter()
        .filter(|(_, m)| m.stage == "implement" || m.stage == "fix")
        .map(|(run_id, m)| (m.seq, run_id.clone(), m.attempt.unwrap_or(0)))
        .collect();
    impl_markers.sort_by_key(|(seq, _, _)| *seq);
    let mut impl_attempts: Vec<usize> = Vec::new();
    for (index, (_seq, run_id, attempt)) in impl_markers.iter().enumerate() {
        impl_attempts.push(*attempt);
        if index == 0 {
            if *attempt != 1 {
                return refuse(
                    "ledger_inconsistent",
                    format!(
                        "first build attempt marker for run '{run_id}' is attempt {attempt} (expected 1, no continuation refs)"
                    ),
                );
            }
            continue;
        }
        let previous = impl_markers[index - 1].2;
        if *attempt == previous + 1 {
            continue;
        }
        if *attempt == previous {
            return refuse(
                "ledger_inconsistent",
                format!(
                    "run '{}' was followed by a same-attempt run without continuation provenance",
                    impl_markers[index - 1].1
                ),
            );
        }
        return refuse(
            "ledger_inconsistent",
            format!(
                "build attempt marker for run '{run_id}' is out of order (expected {previous} or {}, found {attempt})",
                previous + 1
            ),
        );
    }
    let impl_runs: Vec<Run> = impl_markers
        .iter()
        .map(|(_, id, _)| bound_runs[id].clone())
        .collect();
    let impl_seqs: Vec<i64> = impl_markers.iter().map(|(seq, _, _)| *seq).collect();

    // Signals are routed by slice R4: any stage output intending one is
    // refused here rather than misread as ordinary output.
    for (run_id, marker) in &bound {
        if marker.stage == "plan" {
            continue;
        }
        let outputs = rows::artifacts_for_run_kind(conn, run_id, ArtifactKind::RunOutput)?;
        if outputs.len() == 1
            && parse_stage_signal(outputs[0].content.as_deref().unwrap_or_default()) != Ok(None)
        {
            return unported("builds whose stage runs emit stage signals", "R4");
        }
    }

    if pin.is_none() && !impl_runs.is_empty() {
        return refuse(
            "no_baseline",
            format!(
                "task '{}' has {} build attempt(s) but no baseline pin — refusing to guess the pre-implementation tree",
                task.id,
                impl_runs.len()
            ),
        );
    }
    if matches!(
        task.state,
        TaskState::Created | TaskState::ContextReady | TaskState::PlanReady
    ) && !impl_runs.is_empty()
    {
        return refuse(
            "ledger_inconsistent",
            format!(
                "task '{}' is {} but already has build attempts",
                task.id, task.state
            ),
        );
    }

    // --- task-bound verification tool runs ------------------------------------
    let task_ref = format!("task:{}", task.id);
    let mut requested: Vec<(String, i64)> = Vec::new();
    for entry in rows::events_of_type(conn, EventType::ToolRequested)? {
        if !entry.references.contains(&task_ref) {
            continue;
        }
        for tool_run_id in ref_values(&entry, "tool_run:") {
            if requested.iter().any(|(id, _)| id == tool_run_id) {
                return refuse(
                    "ledger_inconsistent",
                    format!(
                        "tool run '{tool_run_id}' was requested twice for task '{}'",
                        task.id
                    ),
                );
            }
            requested.push((tool_run_id.to_owned(), entry.sequence.unwrap_or(0)));
        }
    }
    let mut verifications: Vec<(i64, ToolRun)> = Vec::new();
    for (tool_run_id, seq) in &requested {
        let Some(row) = rows::load_tool_run(conn, tool_run_id)? else {
            return refuse(
                "ledger_inconsistent",
                format!("requested tool run '{tool_run_id}' is missing"),
            );
        };
        if row.tool == "verification" {
            verifications.push((*seq, row));
        }
    }
    let in_flight_runs: Vec<Run> = task_runs
        .iter()
        .filter(|r| bound.contains_key(&r.id) && r.status == RunStatus::Running)
        .cloned()
        .collect();
    let in_flight_tool_runs: Vec<ToolRun> = verifications
        .iter()
        .filter(|(_, t)| t.status == RunStatus::Running)
        .map(|(_, t)| t.clone())
        .collect();

    // --- fix packets pin the attempt they were minted against -----------------
    let mut packet_for: HashMap<String, Artifact> = HashMap::new();
    for artifact in rows::artifacts_for_task_kind(conn, &task.id, ArtifactKind::FixPacket)? {
        let packet = match decode_fix_packet(artifact.content.as_deref().unwrap_or_default()) {
            Ok(packet) => packet,
            Err(err) => {
                return refuse(
                    "ledger_inconsistent",
                    format!("fix packet '{}' is undecodable: {}", artifact.id, err.code),
                );
            }
        };
        let subject_run = packet.subject.implementation_run_id;
        if !bound
            .get(&subject_run)
            .is_some_and(|m| m.stage == "implement" || m.stage == "fix")
        {
            return refuse(
                "ledger_inconsistent",
                format!("fix packet '{}' pins a run outside this build", artifact.id),
            );
        }
        if packet_for.contains_key(&subject_run) {
            return refuse(
                "ledger_inconsistent",
                format!("two fix packets pin run '{subject_run}'"),
            );
        }
        packet_for.insert(subject_run, artifact);
    }

    let mut produced: HashMap<String, EvidenceRecord> = HashMap::new();
    for record in
        rows::evidence_for_task(conn, &task.id, Some(EvidenceKind::ImplementationProduced))?
    {
        if let Some(run_id) = record.run_id.clone() {
            produced.insert(run_id, record);
        }
    }
    let mut passed: HashMap<String, EvidenceRecord> = HashMap::new();
    for record in rows::evidence_for_task(conn, &task.id, Some(EvidenceKind::TestsPassed))? {
        if let Some(tool_run_id) = record.tool_run_id.clone() {
            passed.insert(tool_run_id, record);
        }
    }

    let attempt_records = |index: usize| -> Result<AttemptRecords, BuildError> {
        let run = impl_runs[index].clone();
        let lower = impl_seqs[index];
        let upper = impl_seqs.get(index + 1).copied();
        let diffs = rows::artifacts_for_run_kind(conn, &run.id, ArtifactKind::Diff)?;
        if diffs.len() > 1 {
            return refuse(
                "ledger_inconsistent",
                format!("run '{}' minted multiple DIFF artifacts", run.id),
            );
        }
        let diff = diffs.into_iter().next();
        let produced_rec = produced.get(&run.id).cloned();
        if diff.is_none() != produced_rec.is_none() {
            return refuse(
                "ledger_inconsistent",
                format!(
                    "run '{}' has a DIFF artifact without matching IMPLEMENTATION_PRODUCED evidence (or vice versa)",
                    run.id
                ),
            );
        }
        let latest_tr = verifications
            .iter()
            .filter(|(seq, _)| lower < *seq && upper.is_none_or(|u| *seq < u))
            .max_by_key(|(seq, _)| *seq)
            .map(|(_, t)| t.clone());
        let mut test_result = None;
        if let Some(tool_run) = &latest_tr
            && let Some(result_ref) = &tool_run.result_ref
        {
            match rows::load_artifact(conn, result_ref)? {
                Some(result) if result.kind == ArtifactKind::TestResult => {
                    test_result = Some(result)
                }
                _ => {
                    return refuse(
                        "ledger_inconsistent",
                        format!(
                            "verification tool run '{}' references a missing or non-TEST_RESULT artifact",
                            tool_run.id
                        ),
                    );
                }
            }
        }
        let tests_passed = latest_tr.as_ref().and_then(|t| passed.get(&t.id).cloned());
        if let Some(tool_run) = &latest_tr
            && tool_run.status == RunStatus::Succeeded
            && tests_passed.is_none()
        {
            return refuse(
                "ledger_inconsistent",
                format!(
                    "verification tool run '{}' succeeded without TESTS_PASSED",
                    tool_run.id
                ),
            );
        }
        Ok(AttemptRecords {
            fix_packet: packet_for.get(&run.id).cloned(),
            run,
            diff_artifact: diff,
            implementation_produced: produced_rec,
            verification_tool_run: latest_tr,
            test_result_artifact: test_result,
            tests_passed,
        })
    };

    // Without continuations every marker is its own attempt group.
    let latest = if impl_runs.is_empty() {
        None
    } else {
        Some(attempt_records(impl_runs.len() - 1)?)
    };
    let previous = if impl_runs.len() >= 2 {
        Some(attempt_records(impl_runs.len() - 2)?)
    } else {
        None
    };

    // --- next action -------------------------------------------------------
    let mut advance_target = None;
    let mut pending = None;
    let inconsistent = |detail: String| refuse::<NextAction>("ledger_inconsistent", detail);
    let next_action = match task.state {
        TaskState::Created => {
            if rows::evidence_for_task(conn, &task.id, Some(EvidenceKind::ContextCollected))?
                .is_empty()
            {
                NextAction::CollectContext
            } else {
                advance_target = Some(TaskState::ContextReady);
                NextAction::Advance
            }
        }
        TaskState::ContextReady => match &plan_artifact {
            Some(plan) => {
                let produced_for_plan =
                    rows::evidence_for_task(conn, &task.id, Some(EvidenceKind::PlanProduced))?
                        .iter()
                        .any(|r| r.run_id == plan.run_id);
                if produced_for_plan {
                    advance_target = Some(TaskState::PlanReady);
                    NextAction::Advance
                } else {
                    inconsistent(format!(
                        "plan artifact '{}' exists without PLAN_PRODUCED",
                        plan.id
                    ))?
                }
            }
            None => NextAction::Plan,
        },
        TaskState::PlanReady => {
            advance_target = Some(TaskState::Implementing);
            NextAction::Advance
        }
        TaskState::Implementing => {
            if plan_artifact.is_none() {
                inconsistent(format!(
                    "task '{}' is implementing without a plan artifact",
                    task.id
                ))?;
            }
            if impl_runs.is_empty() {
                NextAction::Dispatch
            } else if let Some(records) = latest.as_ref().filter(|r| r.diff_artifact.is_some()) {
                pending = pending_input(Some(records));
                if pending.is_some() {
                    NextAction::Dispatch
                } else {
                    advance_target = Some(TaskState::Implemented);
                    NextAction::Advance
                }
            } else {
                pending = pending_input(previous.as_ref());
                NextAction::Dispatch
            }
        }
        TaskState::Implemented => {
            if !latest
                .as_ref()
                .is_some_and(|r| r.diff_artifact.is_some() && r.implementation_produced.is_some())
            {
                inconsistent(format!(
                    "task '{}' is IMPLEMENTED without persisted DIFF evidence",
                    task.id
                ))?;
            }
            advance_target = Some(TaskState::Verifying);
            NextAction::Advance
        }
        TaskState::Verifying => {
            let Some(records) = latest.as_ref().filter(|r| r.diff_artifact.is_some()) else {
                return refuse(
                    "ledger_inconsistent",
                    format!("task '{}' is VERIFYING without a persisted DIFF", task.id),
                );
            };
            match &records.verification_tool_run {
                None => NextAction::Verify,
                Some(t) if matches!(t.status, RunStatus::Cancelled | RunStatus::Running) => {
                    NextAction::Verify
                }
                Some(t) if t.status == RunStatus::Failed && t.result_ref.is_none() => {
                    NextAction::Verify
                }
                Some(t) if t.status == RunStatus::Succeeded => {
                    if records.tests_passed.is_none() || records.test_result_artifact.is_none() {
                        inconsistent(format!(
                            "task '{}' has a succeeded verification without its evidence pair",
                            task.id
                        ))?;
                    }
                    advance_target = Some(TaskState::Reviewing);
                    NextAction::Advance
                }
                Some(_) => {
                    advance_target = Some(TaskState::Implementing);
                    NextAction::Advance
                }
            }
        }
        TaskState::Reviewing => {
            let complete = latest.as_ref().is_some_and(|r| {
                r.diff_artifact.is_some()
                    && r.implementation_produced.is_some()
                    && r.tests_passed.is_some()
                    && r.test_result_artifact.is_some()
                    && r.verification_tool_run
                        .as_ref()
                        .is_some_and(|t| t.status == RunStatus::Succeeded)
            }) && plan_artifact.is_some()
                && plan_run.is_some();
            if !complete {
                inconsistent(format!(
                    "task '{}' is REVIEWING without its full pinned input set",
                    task.id
                ))?;
            }
            NextAction::Review
        }
        TaskState::ApprovalRequired | TaskState::Done => NextAction::Stop,
    };

    let needs_baseline_capture =
        next_action == NextAction::Dispatch && impl_runs.is_empty() && pin.is_none();
    let last_id = |kind: ArtifactKind| -> Result<Option<String>, BuildError> {
        Ok(rows::artifacts_for_task_kind(conn, &task.id, kind)?
            .last()
            .map(|a| a.id.clone()))
    };
    Ok(BuildPosition {
        last_diff_artifact_id: last_id(ArtifactKind::Diff)?,
        last_review_artifact_id: last_id(ArtifactKind::ReviewFinding)?,
        last_fix_packet_artifact_id: last_id(ArtifactKind::FixPacket)?,
        task,
        request,
        baseline_pin: pin,
        plan_artifact,
        plan_run,
        impl_runs,
        impl_attempts,
        latest_records: latest,
        pending_input: pending,
        in_flight_runs,
        in_flight_tool_runs,
        next_action,
        advance_target,
        needs_baseline_capture,
    })
}
