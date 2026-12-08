//! The deterministic build driver (reference `ratchet/core/orchestrator.py`:
//! `run_build`, `_drive_build`, `continue_build`; SPEC §6, §27 P3/P6).
//!
//! The ledger is the cursor: every iteration re-derives the position from
//! durable records, so `ratchet build` and `ratchet continue` share one loop.
//! Every lifecycle edge is validated against recorded evidence and commits
//! atomically with its companion records; a model's claim moves nothing.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use ratchet_config::config::VerificationConfig;
use ratchet_config::discover_profile;
use ratchet_domain::agent::{Agent, AgentRequest};
use ratchet_domain::build_records::{BuildRequestRecord, LoopRecord, RoomPlanFreeze};
use ratchet_domain::json::Json;
use ratchet_domain::lifecycle::{StateMachineError, TaskStateMachine};
use ratchet_domain::records::{
    Approval, Artifact, ArtifactKind, EventLogEntry, EventType, EvidenceRecord, Run, RunStatus,
    Task, ToolRun,
};
use ratchet_domain::review::{
    ReviewContractError, ReviewReport, ReviewSources, ReviewSubject, Verdict, decode_fix_packet,
    encode_fix_packet, encode_invalid_review_diagnostic, encode_review_record, parse_review,
};
use ratchet_domain::signal::{
    SignalDeliveryContext, StageSignal, check_signal_legal, exchange_appendix, parse_stage_signal,
};
use ratchet_domain::vocab::{Action, AgentRole, ApprovalStatus, EvidenceKind, TaskState};
use ratchet_domain::{Timestamp, new_id};
use ratchet_runner::discovery::which;
use ratchet_runner::env_policy::{DEFAULT_CONFLICT_VARIABLES, build_child_env, parent_env};
use ratchet_runner::process::{DEFAULT_STREAM_LIMIT, LaunchSpec, execute};
use ratchet_runner::py;
use ratchet_runner::sanitization::redact;
use ratchet_store::records::{insert_artifact, insert_event};
use ratchet_store::{Store, StoreError, rows};
use rusqlite::Connection;

use crate::BuildError;
use crate::ask::{AskOutcome, run_ask};
use crate::baseline::{
    WorkspaceBaseline, capture_baseline, load_baseline, persist_baseline, render_workspace_diff,
    sha256_hex, tracked_workspace_files, workspace_state_digest,
};
use crate::ledger::{AttemptRecords, BuildPosition, NextAction, derive_position, dispatch_marker};
use crate::room_records::build_review_findings;
use crate::signals::{
    SignalResolution, SignalServices, notes_appendix, persist_signal_diagnostic,
    resolve_open_signal, send_note_signal, signal_appendix,
};

const PLAN_DIRECTIVE: &str = "You are the planner. Produce a concise, executable implementation plan for the task below. Output only the plan as markdown with the sections: Goal, Steps, Files, Verification.\n\nTASK:\n";

const VERIFICATION_OUTPUT_CAP_CHARS: usize = 20_000;

fn implement_prompt(plan: &str, prompt: &str) -> String {
    format!(
        "Implement the following accepted plan exactly.\n\nACCEPTED PLAN:\n{plan}\n\nORIGINAL REQUEST:\n{prompt}"
    )
}

fn fix_prompt(attempt: usize, plan: &str, label: &str, blocking: &str, prompt: &str) -> String {
    format!(
        "You are the implementer executing fix attempt {attempt} of a bounded loop.\nWork only within the accepted plan; address the blocking input below exactly.\n\nACCEPTED PLAN:\n{plan}\n\n{label}:\n{blocking}\n\nORIGINAL REQUEST:\n{prompt}"
    )
}

#[allow(clippy::too_many_arguments)]
fn review_prompt(
    task_id: &str,
    plan_artifact_id: &str,
    diff_artifact_id: &str,
    evidence_id: &str,
    tool_run_id: &str,
    test_result_artifact_id: &str,
    plan: &str,
    diff: &str,
    verification: &str,
    prompt: &str,
) -> String {
    format!(
        "You are the reviewer. Review the implemented changes against the pinned canonical inputs below. Assess correctness, completeness, and risks.\n\
Return exactly one JSON object and no markdown, prose, or code fences.\n\
Schema:\n\
{{\"schema_version\":\"ratchet.review.v1\",\"verdict\":\"pass\",\"summary\":\"...\",\"findings\":[]}}\n\
or\n\
{{\"schema_version\":\"ratchet.review.v1\",\"verdict\":\"findings\",\"summary\":\"...\",\"findings\":[{{\"id\":\"F1\",\"severity\":\"high\",\"title\":\"...\",\"description\":\"...\",\"requested_change\":\"...\",\"validation_expectation\":\"...\",\"location\":{{\"path\":\"relative/path.py\",\"start_line\":1,\"end_line\":3}}}}]}}\n\
Rules: pass requires zero findings; findings requires at least one; severity is metadata only and never changes blocking; finding ids are unique; locations are optional workspace-relative '/' paths; do not supply task, run, or artifact IDs.\n\n\
PINNED REVIEW INPUTS:\n\
task: {task_id}\n\
plan artifact: {plan_artifact_id}\n\
diff artifact: {diff_artifact_id}\n\
verification evidence: {evidence_id}\n\
verification tool run: {tool_run_id}\n\
test result artifact: {test_result_artifact_id}\n\n\
ACCEPTED PLAN:\n{plan}\n\n\
IMPLEMENTED DIFF:\n{diff}\n\n\
RATCHET VERIFICATION RESULT:\n{verification}\n\n\
ORIGINAL REQUEST:\n{prompt}"
    )
}

/// Why the loop stopped (reference `LoopStopReason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopStop {
    PassPromoted,
    BudgetExhausted,
    NoWorkspaceChange,
    RunFailed,
    VerificationBlocked,
    ReviewBlocked,
    LoopDisabled,
    NoBlockingInput,
    /// A blocking micro-exchange stalled or a run emitted an invalid
    /// signal; a durable record explains the park.
    CommunicationBlocked,
}

impl LoopStop {
    pub fn as_str(self) -> &'static str {
        match self {
            LoopStop::PassPromoted => "pass_promoted",
            LoopStop::BudgetExhausted => "budget_exhausted",
            LoopStop::NoWorkspaceChange => "no_workspace_change",
            LoopStop::RunFailed => "run_failed",
            LoopStop::VerificationBlocked => "verification_blocked",
            LoopStop::ReviewBlocked => "review_blocked",
            LoopStop::LoopDisabled => "loop_disabled",
            LoopStop::NoBlockingInput => "no_blocking_input",
            LoopStop::CommunicationBlocked => "communication_blocked",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewDisposition {
    Passed,
    Findings,
    InvalidOutput,
    InvalidContext,
    RunFailed,
    /// The run emitted a valid blocking stage signal; nothing was minted.
    Signal,
    /// The run's output claimed the signal contract but failed it.
    SignalInvalid,
}

impl ReviewDisposition {
    pub fn as_str(self) -> &'static str {
        match self {
            ReviewDisposition::Passed => "passed",
            ReviewDisposition::Findings => "findings",
            ReviewDisposition::InvalidOutput => "invalid_output",
            ReviewDisposition::InvalidContext => "invalid_context",
            ReviewDisposition::RunFailed => "run_failed",
            ReviewDisposition::Signal => "signal",
            ReviewDisposition::SignalInvalid => "signal_invalid",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ReviewResult {
    pub disposition: ReviewDisposition,
    pub review_artifact_id: Option<String>,
    pub fix_packet_artifact_id: Option<String>,
    pub diagnostic_artifact_id: Option<String>,
    pub reason_code: Option<String>,
    pub finding_count: usize,
}

#[derive(Debug, Clone)]
pub struct BuildOutcome {
    pub task: Task,
    pub ask: Option<AskOutcome>,
    pub planner: Option<AskOutcome>,
    pub diff_artifact_id: Option<String>,
    pub tool_run_ids: Vec<String>,
    pub review: Option<ReviewResult>,
    pub attempts: usize,
    pub prior_attempts: usize,
    pub resumed_from: Option<TaskState>,
    pub stop: Option<LoopStop>,
    /// The escalation or signal diagnostic explaining a communication park.
    pub signal_escalation_id: Option<String>,
}

/// The agents one build uses. `planner` and `reviewer` are already bound to
/// READ_ONLY grants by the caller (reference `_planner_for`/`_reviewer_for`).
pub struct BuildAgents<'a> {
    pub implementer: &'a dyn Agent,
    pub planner: &'a dyn Agent,
    pub reviewer: &'a dyn Agent,
    /// Configured implementer name (recorded as `Run.agent`).
    pub implementer_name: &'a str,
    pub model: Option<String>,
    pub review_name: &'a str,
    pub review_model: Option<String>,
    /// Bus, delivery and resolver for in-build micro-interactions.
    pub signals: &'a SignalServices<'a>,
}

impl std::fmt::Debug for BuildAgents<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuildAgents")
            .field("implementer", &self.implementer_name)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct BuildPolicy {
    pub verification: Option<VerificationConfig>,
    pub direct_approval: bool,
    pub max_fix_loops: usize,
}

// ---------------------------------------------------------------------------
// Persistence helpers
// ---------------------------------------------------------------------------

fn recorded_kinds(conn: &Connection, task_id: &str) -> Result<BTreeSet<EvidenceKind>, BuildError> {
    Ok(rows::evidence_for_task(conn, task_id, None)?
        .into_iter()
        .map(|r| r.kind)
        .collect())
}

fn event(kind: EventType, content: impl Into<String>, references: Vec<String>) -> EventLogEntry {
    EventLogEntry::new(kind, content, references)
}

/// Companion records a lifecycle boundary mints atomically with its edge.
#[derive(Default)]
struct Companions {
    created_approval: Option<Approval>,
    updated_approval: Option<Approval>,
    artifacts: Vec<Artifact>,
    /// Canonical Room findings of a Room-bound task's review (P7.3).
    findings: Vec<ratchet_domain::records::Finding>,
    evidence: Vec<EvidenceRecord>,
    events: Vec<EventLogEntry>,
}

/// One persisted lifecycle transition, validated then written atomically.
fn advance_locked(
    conn: &Connection,
    task: &Task,
    target: TaskState,
    companions: Companions,
) -> Result<Task, BuildError> {
    if let Some(approval) = &companions.created_approval {
        rows::insert_approval(conn, approval)?;
    }
    if let Some(approval) = &companions.updated_approval {
        rows::update_approval(conn, approval)?;
    }
    for artifact in &companions.artifacts {
        insert_artifact(conn, artifact)?;
    }
    for finding in &companions.findings {
        ratchet_store::rooms::insert_finding(conn, finding)?;
    }
    for record in &companions.evidence {
        rows::record_evidence(conn, record)?;
    }
    let previous = task.state;
    let mut machine = TaskStateMachine::new(previous);
    machine.transition(target, &recorded_kinds(conn, &task.id)?)?;
    let mut updated = task.clone();
    updated.state = target;
    rows::update_task(conn, &updated)?;
    for entry in &companions.events {
        insert_event(conn, entry)?;
    }
    insert_event(
        conn,
        &event(
            EventType::StateTransitioned,
            format!("task state: {previous} -> {target}"),
            vec![format!("task:{}", task.id)],
        ),
    )?;
    Ok(updated)
}

fn advance(
    store: &mut Store,
    task: &Task,
    target: TaskState,
    companions: Companions,
) -> Result<Task, BuildError> {
    let mut outcome: Option<Result<Task, BuildError>> = None;
    let result = store.transaction(
        |conn| match advance_locked(conn, task, target, companions) {
            Ok(task) => Ok(task),
            Err(BuildError::Store(err)) => Err(err),
            Err(other) => {
                outcome = Some(Err(other));
                Err(ratchet_store::StoreError::InvalidRow(
                    "transition refused".to_owned(),
                ))
            }
        },
    );
    match (result, outcome) {
        (_, Some(err)) => err,
        (Ok(task), None) => Ok(task),
        (Err(err), None) => Err(BuildError::Store(err)),
    }
}

impl From<StateMachineError> for BuildError {
    fn from(err: StateMachineError) -> Self {
        BuildError::StateMachine(err.to_string())
    }
}

fn report_artifact(task_id: &str, content: String) -> Artifact {
    Artifact {
        id: new_id(),
        task_id: Some(task_id.to_owned()),
        room_id: None,
        run_id: None,
        kind: ArtifactKind::Report,
        content_ref: None,
        content: Some(content),
        created_at: Timestamp::now().to_string(),
    }
}

fn task_artifact(
    kind: ArtifactKind,
    task_id: &str,
    run_id: Option<&str>,
    content: String,
) -> Artifact {
    Artifact {
        kind,
        run_id: run_id.map(str::to_owned),
        ..report_artifact(task_id, content)
    }
}

fn persist_report(
    store: &mut Store,
    task: &Task,
    content: String,
    note: &str,
) -> Result<Artifact, BuildError> {
    let artifact = report_artifact(&task.id, content);
    store.transaction(|conn| {
        insert_artifact(conn, &artifact)?;
        insert_event(
            conn,
            &event(
                EventType::ArtifactCreated,
                note,
                vec![
                    format!("task:{}", task.id),
                    format!("artifact:{}", artifact.id),
                ],
            ),
        )?;
        Ok(())
    })?;
    Ok(artifact)
}

// ---------------------------------------------------------------------------
// Stage signals (P6.4)
// ---------------------------------------------------------------------------

/// A stage run's whole output, read against the signal contract.
enum StageOutput {
    Ordinary,
    /// A valid, legal, blocking signal: the run mints nothing.
    Blocking,
    /// A valid, legal `note`: sent best-effort, the stage proceeds.
    Note(StageSignal),
    /// Output that claims the contract but fails it.
    Invalid(&'static str),
}

fn classify_output(output: &str, role: AgentRole) -> StageOutput {
    match parse_stage_signal(output) {
        Err(code) => StageOutput::Invalid(code),
        Ok(None) => StageOutput::Ordinary,
        Ok(Some(signal)) => match check_signal_legal(&signal, role) {
            Err(code) => StageOutput::Invalid(code),
            Ok(()) if signal.is_blocking() => StageOutput::Blocking,
            Ok(()) => StageOutput::Note(signal),
        },
    }
}

// ---------------------------------------------------------------------------
// Stages
// ---------------------------------------------------------------------------

fn context_brief(root: &Path) -> String {
    let profile = discover_profile(root);
    let or = |items: &[String], empty: &str| {
        if items.is_empty() {
            empty.to_owned()
        } else {
            items.join(", ")
        }
    };
    let tests = if profile.tests.is_empty() {
        "(none detected)".to_owned()
    } else {
        let mut sorted = profile.tests.clone();
        sorted.sort();
        Json::Object(sorted.into_iter().map(|(k, v)| (k, Json::Str(v))).collect()).python()
    };
    format!(
        "# Workspace context (ratchet:core)\n\n- languages: {}\n- frameworks: {}\n- package managers: {}\n- instruction files: {}\n- test suites: {tests}\n- default branch: {}\n",
        or(&profile.languages, "(none detected)"),
        or(&profile.frameworks, "(none detected)"),
        or(&profile.package_managers, "(none detected)"),
        or(&profile.instructions, "(none)"),
        profile.default_branch,
    )
}

fn collect_context(store: &mut Store, task: &Task, root: &Path) -> Result<(), BuildError> {
    store.transaction(|conn| mint_context_locked(conn, task, root))?;
    Ok(())
}

/// The workspace brief + CONTEXT_COLLECTED evidence; the caller owns the
/// transaction (the P7.3 Room freeze composes it).
pub(crate) fn mint_context_locked(
    conn: &Connection,
    task: &Task,
    root: &Path,
) -> Result<(), ratchet_store::StoreError> {
    let artifact = report_artifact(&task.id, context_brief(root));
    let record = EvidenceRecord::new(EvidenceKind::ContextCollected, &task.id, "ratchet:core")
        .with_artifact(&artifact.id);
    insert_artifact(conn, &artifact)?;
    rows::record_evidence(conn, &record)?;
    insert_event(
        conn,
        &event(
            EventType::EvidenceRecorded,
            "context_collected recorded for task",
            vec![
                format!("task:{}", task.id),
                format!("artifact:{}", artifact.id),
            ],
        ),
    )?;
    Ok(())
}

/// The `ratchet.build.request.v1` record; the caller owns the transaction.
pub(crate) fn persist_build_request_locked(
    conn: &Connection,
    task: &Task,
    record: &BuildRequestRecord,
) -> Result<(), ratchet_store::StoreError> {
    let artifact = report_artifact(&task.id, record.encode());
    insert_artifact(conn, &artifact)?;
    insert_event(
        conn,
        &event(
            EventType::ArtifactCreated,
            "build request persisted for resume",
            vec![
                format!("task:{}", task.id),
                format!("artifact:{}", artifact.id),
            ],
        ),
    )?;
    Ok(())
}

/// A companion-free lifecycle transition; the caller owns the transaction.
pub(crate) fn advance_bare_locked(
    conn: &Connection,
    task: &Task,
    target: TaskState,
) -> Result<Task, BuildError> {
    advance_locked(conn, task, target, Companions::default())
}

fn freeze_plan(store: &mut Store, task: &Task, plan: &AskOutcome) -> Result<(), BuildError> {
    let text = plan
        .response
        .as_ref()
        .map(|r| r.output.clone())
        .unwrap_or_default();
    let artifact = task_artifact(ArtifactKind::Plan, &task.id, Some(&plan.run.id), text);
    let record = EvidenceRecord::new(
        EvidenceKind::PlanProduced,
        &task.id,
        format!("agent:{}", plan.run.agent),
    )
    .with_run(&plan.run.id)
    .with_artifact(&artifact.id);
    store.transaction(|conn| {
        insert_artifact(conn, &artifact)?;
        rows::record_evidence(conn, &record)?;
        insert_event(
            conn,
            &event(
                EventType::ArtifactCreated,
                "canonical plan artifact minted",
                vec![
                    format!("run:{}", plan.run.id),
                    format!("artifact:{}", artifact.id),
                    format!("task:{}", task.id),
                ],
            ),
        )?;
        insert_event(
            conn,
            &event(
                EventType::EvidenceRecorded,
                "plan_produced recorded for task",
                vec![format!("task:{}", task.id), format!("run:{}", plan.run.id)],
            ),
        )?;
        Ok(())
    })?;
    Ok(())
}

/// Python `type(exc).__name__` for the OS errors a spawn can raise.
fn os_error_name(err: &std::io::Error) -> &'static str {
    match err.kind() {
        std::io::ErrorKind::NotFound => "FileNotFoundError",
        std::io::ErrorKind::PermissionDenied => "PermissionError",
        _ => "OSError",
    }
}

/// Ratchet grades the exam (reference `_run_verification`). Returns the task
/// after any transition this invocation made.
async fn run_verification(
    store: &mut Store,
    task: &Task,
    verification: Option<&VerificationConfig>,
    root: &Path,
) -> Result<Task, BuildError> {
    let Some(verification) = verification else {
        return Ok(task.clone());
    };
    let resolved = which(&verification.program);
    let blocked_reason = resolved.is_none().then(|| {
        format!(
            "verification program {} was not found on PATH",
            py::repr_str(&verification.program)
        )
    });

    let arguments = Json::object(vec![
        ("program", Json::str(&verification.program)),
        (
            "args",
            Json::Array(verification.args.iter().map(Json::str).collect()),
        ),
    ]);
    let tool_run = ToolRun {
        id: new_id(),
        parent_run_id: None,
        tool: "verification".to_owned(),
        arguments_json: arguments.python(),
        status: RunStatus::Running,
        result_ref: None,
        error: None,
        started_at: Timestamp::now().to_string(),
        ended_at: None,
    };
    let refs = vec![
        format!("task:{}", task.id),
        format!("tool_run:{}", tool_run.id),
    ];
    store.transaction(|conn| {
        rows::insert_tool_run(conn, &tool_run)?;
        insert_event(
            conn,
            &event(
                EventType::ToolRequested,
                format!("verification requested: {}", verification.program),
                refs.clone(),
            ),
        )?;
        Ok(())
    })?;

    let finalize = |conn: &Connection,
                    status: RunStatus,
                    error: Option<String>,
                    result_ref: Option<String>| {
        let mut finished = tool_run.clone();
        finished.status = status;
        finished.ended_at = Some(Timestamp::now().to_string());
        finished.error = error.clone();
        finished.result_ref = result_ref;
        rows::update_tool_run(conn, &finished)?;
        let detail = error
            .map(|e| format!(": {}", redact(&py::prefix(&e, 160))))
            .unwrap_or_default();
        insert_event(
            conn,
            &event(
                EventType::ToolCompleted,
                format!("verification {}{detail}", status),
                refs.clone(),
            ),
        )?;
        Ok(())
    };

    if let Some(reason) = blocked_reason {
        store.transaction(|conn| finalize(conn, RunStatus::Failed, Some(reason), None))?;
        return Ok(task.clone());
    }
    let mut argv = vec![
        resolved
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
    ];
    argv.extend(verification.args.iter().cloned());
    let spec = LaunchSpec {
        argv,
        cwd: root.to_path_buf(),
        env: build_child_env(&parent_env(), DEFAULT_CONFLICT_VARIABLES, &[]),
        timeout: Duration::from_secs_f64(verification.timeout_seconds),
        output_limit: DEFAULT_STREAM_LIMIT,
        stdin_data: None,
    };
    let outcome = match execute(&spec).await {
        Ok(outcome) => outcome,
        Err(err) => {
            let reason = format!("verification could not execute: {}", os_error_name(&err));
            store.transaction(|conn| finalize(conn, RunStatus::Failed, Some(reason), None))?;
            return Ok(task.clone());
        }
    };
    let code = outcome
        .exit_code
        .map_or_else(|| "None".to_owned(), |c| c.to_string());
    let output = py::prefix(
        &redact(&format!(
            "exit={code} duration={:.2}s\n--- stdout ---\n{}\n--- stderr ---\n{}",
            outcome.duration.as_secs_f64(),
            outcome.stdout.text,
            outcome.stderr.text
        )),
        VERIFICATION_OUTPUT_CAP_CHARS,
    );
    if outcome.timed_out || outcome.exit_code.is_none() {
        let reason = "verification exceeded its bounded deadline — tree terminated".to_owned();
        store.transaction(|conn| finalize(conn, RunStatus::Failed, Some(reason), None))?;
        return Ok(task.clone());
    }

    let artifact = task_artifact(ArtifactKind::TestResult, &task.id, None, output);
    store.transaction(|conn| {
        insert_artifact(conn, &artifact)?;
        insert_event(
            conn,
            &event(
                EventType::ArtifactCreated,
                "verification output persisted as TEST_RESULT",
                vec![
                    format!("task:{}", task.id),
                    format!("artifact:{}", artifact.id),
                ],
            ),
        )?;
        Ok(())
    })?;

    if outcome.exit_code == Some(0) {
        let record =
            EvidenceRecord::new(EvidenceKind::TestsPassed, &task.id, "ratchet:verification")
                .with_tool_run(&tool_run.id)
                .with_artifact(&artifact.id);
        store.transaction(|conn| {
            finalize(conn, RunStatus::Succeeded, None, Some(artifact.id.clone()))?;
            rows::record_evidence(conn, &record)?;
            insert_event(
                conn,
                &event(
                    EventType::EvidenceRecorded,
                    "tests_passed recorded for task",
                    refs.clone(),
                ),
            )?;
            Ok(())
        })?;
        return advance(store, task, TaskState::Reviewing, Companions::default());
    }
    store.transaction(|conn| finalize(conn, RunStatus::Failed, None, Some(artifact.id.clone())))?;
    advance(store, task, TaskState::Implementing, Companions::default())
}

fn persist_review_diagnostic(
    store: &mut Store,
    task: &Task,
    code: &str,
    run_id: Option<&str>,
    output_artifact_id: Option<&str>,
) -> Result<Artifact, BuildError> {
    let content = encode_invalid_review_diagnostic(&task.id, code, run_id, output_artifact_id);
    let artifact = task_artifact(ArtifactKind::Report, &task.id, run_id, content);
    let mut refs = vec![
        format!("task:{}", task.id),
        format!("artifact:{}", artifact.id),
    ];
    if let Some(run_id) = run_id {
        refs.push(format!("run:{run_id}"));
    }
    if let Some(output) = output_artifact_id {
        refs.push(format!("artifact:{output}"));
    }
    store.transaction(|conn| {
        insert_artifact(conn, &artifact)?;
        insert_event(
            conn,
            &event(
                EventType::ArtifactCreated,
                format!("structured review rejected: {code}"),
                refs,
            ),
        )?;
        Ok(())
    })?;
    Ok(artifact)
}

/// Persisted records one review is allowed to assess.
struct ReviewInputs {
    plan_run: Run,
    plan_artifact: Artifact,
    implementation_run: Run,
    diff_artifact: Artifact,
    verification_evidence: EvidenceRecord,
    verification_tool_run: ToolRun,
    test_result_artifact: Artifact,
}

fn digest_of(artifact: &Artifact, kind: ArtifactKind) -> Result<String, ReviewContractError> {
    if artifact.kind != kind {
        return Err(ReviewContractError::with(
            "invalid_context",
            &format!("expected {kind} artifact"),
        ));
    }
    artifact
        .content
        .as_deref()
        .map(|c| sha256_hex(c.as_bytes()))
        .ok_or_else(|| ReviewContractError::new("missing_content"))
}

/// P7.3: a human-frozen plan's authoring run is the planner's task-less
/// Room discussion run. Narrow relaxation: a Room-bound task, a Room-scoped
/// plan named by a `human:*` freeze record of this task whose source run is
/// exactly the plan run under review.
fn plan_run_is_human_frozen(
    conn: &Connection,
    task: &Task,
    inputs: &ReviewInputs,
) -> Result<bool, ratchet_store::StoreError> {
    let plan = &inputs.plan_artifact;
    let Some(room_id) = task.room_id.as_deref() else {
        return Ok(false);
    };
    if plan.room_id.as_deref() != Some(room_id) {
        return Ok(false);
    }
    Ok(
        rows::artifacts_for_task_kind(conn, &task.id, ArtifactKind::Report)?
            .iter()
            .filter_map(|a| a.content.as_deref())
            .filter(|c| c.contains("\"ratchet.room.plan_freeze.v1\""))
            .filter_map(RoomPlanFreeze::decode)
            .any(|f| {
                f.task_id == task.id
                    && f.room_id == room_id
                    && f.plan_artifact_id == plan.id
                    && f.source_run_id == inputs.plan_run.id
                    && f.frozen_by.starts_with("human:")
            }),
    )
}

/// Reference `build_review_subject`: validate and bind ids/digests.
fn review_subject(
    conn: &Connection,
    task: &Task,
    inputs: &ReviewInputs,
) -> Result<ReviewSubject, ReviewContractError> {
    let task_id = Some(task.id.as_str());
    let plan_run_foreign = inputs.plan_run.task_id.as_deref() != task_id
        && !plan_run_is_human_frozen(conn, task, inputs).unwrap_or(false);
    if plan_run_foreign
        || inputs.implementation_run.task_id.as_deref() != task_id
        || inputs.plan_artifact.task_id.as_deref() != task_id
        || inputs.diff_artifact.task_id.as_deref() != task_id
        || Some(inputs.verification_evidence.task_id.as_str()) != task_id
        || inputs.test_result_artifact.task_id.as_deref() != task_id
    {
        return Err(ReviewContractError::new("foreign_task"));
    }
    let invalid = |m: &str| Err(ReviewContractError::with("invalid_context", m));
    if inputs.plan_run.status != RunStatus::Succeeded || inputs.plan_run.role != AgentRole::Planner
    {
        return invalid("planning run did not succeed");
    }
    if inputs.implementation_run.status != RunStatus::Succeeded
        || inputs.implementation_run.role != AgentRole::Implementer
    {
        return invalid("implementation run did not succeed");
    }
    if inputs.plan_artifact.kind != ArtifactKind::Plan {
        return invalid("expected a PLAN artifact");
    }
    if inputs.plan_artifact.run_id.as_deref() != Some(inputs.plan_run.id.as_str()) {
        return invalid("plan/run mismatch");
    }
    if inputs.diff_artifact.kind != ArtifactKind::Diff {
        return invalid("expected a DIFF artifact");
    }
    if inputs.diff_artifact.run_id.as_deref() != Some(inputs.implementation_run.id.as_str()) {
        return invalid("diff/run mismatch");
    }
    let evidence = &inputs.verification_evidence;
    let tool_run = &inputs.verification_tool_run;
    let test_result = &inputs.test_result_artifact;
    if evidence.kind != EvidenceKind::TestsPassed {
        return invalid("expected TESTS_PASSED evidence");
    }
    if evidence.produced_by != "ratchet:verification" {
        return invalid("verification evidence is not Ratchet-owned");
    }
    if evidence.tool_run_id.as_deref() != Some(tool_run.id.as_str())
        || evidence.artifact_id.as_deref() != Some(test_result.id.as_str())
        || tool_run.parent_run_id.is_some()
        || tool_run.tool != "verification"
        || tool_run.status != RunStatus::Succeeded
        || tool_run.result_ref.as_deref() != Some(test_result.id.as_str())
        || test_result.kind != ArtifactKind::TestResult
    {
        return invalid("verification provenance mismatch");
    }
    Ok(ReviewSubject {
        task_id: task.id.clone(),
        plan_run_id: inputs.plan_run.id.clone(),
        plan_artifact_id: inputs.plan_artifact.id.clone(),
        plan_digest: digest_of(&inputs.plan_artifact, ArtifactKind::Plan)?,
        implementation_run_id: inputs.implementation_run.id.clone(),
        diff_artifact_id: inputs.diff_artifact.id.clone(),
        diff_digest: digest_of(&inputs.diff_artifact, ArtifactKind::Diff)?,
        verification_evidence_id: evidence.id.clone(),
        verification_tool_run_id: tool_run.id.clone(),
        test_result_artifact_id: test_result.id.clone(),
        test_result_digest: digest_of(test_result, ArtifactKind::TestResult)?,
    })
}

fn review_sources(
    subject: ReviewSubject,
    task: &Task,
    review_run: &Run,
    output: &Artifact,
) -> Result<ReviewSources, ReviewContractError> {
    if review_run.task_id.as_deref() != Some(task.id.as_str())
        || review_run.status != RunStatus::Succeeded
        || review_run.role != AgentRole::Reviewer
    {
        return Err(ReviewContractError::with(
            "invalid_context",
            "review run is not a successful reviewer task run",
        ));
    }
    if output.kind != ArtifactKind::RunOutput {
        return Err(ReviewContractError::with(
            "invalid_context",
            "expected reviewer RUN_OUTPUT",
        ));
    }
    if output.run_id.as_deref() != Some(review_run.id.as_str()) {
        return Err(ReviewContractError::with(
            "invalid_context",
            "review output/run mismatch",
        ));
    }
    Ok(ReviewSources {
        review_output_digest: digest_of(output, ArtifactKind::RunOutput)?,
        subject,
        review_run_id: review_run.id.clone(),
        review_output_artifact_id: output.id.clone(),
    })
}

fn open_approval_gate(task: &Task) -> (Approval, EventLogEntry) {
    let approval = Approval {
        id: new_id(),
        action: Action::EditFiles,
        requested_by: Some("ratchet:review".to_owned()),
        reason: Some(format!(
            "task completion approval — {}",
            py::prefix(&task.title, 120)
        )),
        status: ApprovalStatus::Pending,
        decided_by: None,
        decided_at: None,
        task_id: Some(task.id.clone()),
        created_at: Timestamp::now().to_string(),
    };
    let entry = event(
        EventType::ApprovalRequested,
        "task completion approval requested",
        vec![
            format!("task:{}", task.id),
            format!("approval:{}", approval.id),
        ],
    );
    (approval, entry)
}

struct ReviewStage {
    task: Task,
    result: ReviewResult,
}

fn result(disposition: ReviewDisposition) -> ReviewResult {
    ReviewResult {
        disposition,
        review_artifact_id: None,
        fix_packet_artifact_id: None,
        diagnostic_artifact_id: None,
        reason_code: None,
        finding_count: 0,
    }
}

/// `(signal_message_id, reply_message_id)` a continuation run resumes from.
type Continuation = Option<(String, String)>;

fn continuation_refs(continuation: &Continuation) -> Option<(&str, &str)> {
    continuation
        .as_ref()
        .map(|(message, reply)| (message.as_str(), reply.as_str()))
}

#[allow(clippy::too_many_arguments)]
async fn run_review(
    store: &mut Store,
    task: &Task,
    agents: &BuildAgents<'_>,
    request: &AgentRequest,
    inputs: &ReviewInputs,
    subject: ReviewSubject,
    direct_approval: bool,
    prompt_suffix: &str,
    continuation: Continuation,
) -> Result<ReviewStage, BuildError> {
    let prompt = review_prompt(
        &task.id,
        &inputs.plan_artifact.id,
        &inputs.diff_artifact.id,
        &inputs.verification_evidence.id,
        &inputs.verification_tool_run.id,
        &inputs.test_result_artifact.id,
        inputs.plan_artifact.content.as_deref().unwrap_or_default(),
        inputs.diff_artifact.content.as_deref().unwrap_or_default(),
        inputs
            .test_result_artifact
            .content
            .as_deref()
            .unwrap_or_default(),
        &request.prompt,
    ) + prompt_suffix;
    let review_request = AgentRequest {
        role: AgentRole::Reviewer,
        prompt,
        ..request.clone()
    };
    let task_id = task.id.clone();
    let hook = move |run: &Run, _: &Artifact| {
        vec![dispatch_marker(
            &task_id,
            &run.id,
            "review",
            None,
            continuation_refs(&continuation),
        )]
    };
    let outcome = run_ask(
        store,
        agents.reviewer,
        &review_request,
        agents.review_model.clone(),
        Some(agents.review_name),
        Some(&hook),
    )
    .await?;
    let Some(response) = &outcome.response else {
        return Ok(ReviewStage {
            task: task.clone(),
            result: result(ReviewDisposition::RunFailed),
        });
    };

    // A review run may answer with a stage signal instead of a verdict;
    // the signal branch never mints review artifacts.
    let invalid_code = match classify_output(&response.output, outcome.run.role) {
        StageOutput::Ordinary => None,
        StageOutput::Blocking => {
            return Ok(ReviewStage {
                task: task.clone(),
                result: result(ReviewDisposition::Signal),
            });
        }
        // Reviewer notes are refused by stage legality.
        StageOutput::Note(_) => Some("kind_not_permitted"),
        StageOutput::Invalid(code) => Some(code),
    };
    if let Some(code) = invalid_code {
        let diagnostic = persist_signal_diagnostic(store, task, &outcome.run, "review", code)?;
        return Ok(ReviewStage {
            task: task.clone(),
            result: ReviewResult {
                diagnostic_artifact_id: Some(diagnostic.id),
                reason_code: Some(code.to_owned()),
                ..result(ReviewDisposition::SignalInvalid)
            },
        });
    }

    let outputs =
        rows::artifacts_for_run_kind(store.conn(), &outcome.run.id, ArtifactKind::RunOutput)?;
    let output_artifact = if outputs.len() == 1 {
        outputs.into_iter().next()
    } else {
        None
    };
    let parsed: Result<(ReviewReport, ReviewSources), ReviewContractError> = (|| {
        let output = output_artifact
            .as_ref()
            .ok_or_else(|| ReviewContractError::new("invalid_context"))?;
        let report = parse_review(&response.output)?;
        let sources = review_sources(subject, task, &outcome.run, output)?;
        Ok((report, sources))
    })();
    let (report, sources) = match parsed {
        Ok(pair) => pair,
        Err(err) => {
            persist_review_diagnostic(
                store,
                task,
                err.code,
                Some(&outcome.run.id),
                output_artifact.as_ref().map(|a| a.id.as_str()),
            )?;
            let context = [
                "foreign_task",
                "invalid_context",
                "missing_content",
                "source_mismatch",
                "digest_mismatch",
            ];
            let disposition = if context.contains(&err.code) {
                ReviewDisposition::InvalidContext
            } else {
                ReviewDisposition::InvalidOutput
            };
            return Ok(ReviewStage {
                task: task.clone(),
                result: ReviewResult {
                    reason_code: Some(err.code.to_owned()),
                    ..result(disposition)
                },
            });
        }
    };

    let record = encode_review_record(&task.id, &report, &sources);
    let review_artifact = task_artifact(
        ArtifactKind::ReviewFinding,
        &task.id,
        Some(&outcome.run.id),
        record.clone(),
    );
    let run_ref = format!("run:{}", outcome.run.id);
    let review_event = event(
        EventType::ArtifactCreated,
        "structured review persisted as REVIEW_FINDING",
        vec![
            format!("task:{}", task.id),
            run_ref.clone(),
            format!("artifact:{}", review_artifact.id),
        ],
    );

    if report.verdict == Verdict::Findings {
        let packet = encode_fix_packet(
            &task.id,
            &review_artifact.id,
            &sha256_hex(record.as_bytes()),
            &report,
            &sources,
        );
        let packet_artifact = task_artifact(ArtifactKind::FixPacket, &task.id, None, packet);
        let packet_event = event(
            EventType::ArtifactCreated,
            "fix packet generated from structured review",
            vec![
                format!("task:{}", task.id),
                run_ref,
                format!("artifact:{}", review_artifact.id),
                format!("artifact:{}", packet_artifact.id),
            ],
        );
        let finding_count = report.findings.len();
        let ids = (review_artifact.id.clone(), packet_artifact.id.clone());
        // P7.3: a Room-bound task's findings become canonical Room records
        // in the same transaction as the review artifacts.
        let (findings, finding_events) =
            build_review_findings(task, &review_artifact, &outcome.run, &report);
        let mut events = vec![review_event, packet_event];
        events.extend(finding_events);
        let updated = advance(
            store,
            task,
            TaskState::Implementing,
            Companions {
                artifacts: vec![review_artifact, packet_artifact],
                findings,
                events,
                ..Companions::default()
            },
        )?;
        return Ok(ReviewStage {
            task: updated,
            result: ReviewResult {
                review_artifact_id: Some(ids.0),
                fix_packet_artifact_id: Some(ids.1),
                finding_count,
                ..result(ReviewDisposition::Findings)
            },
        });
    }

    let review_passed = EvidenceRecord::new(
        EvidenceKind::ReviewPassed,
        &task.id,
        format!("agent:{}", outcome.run.agent),
    )
    .with_run(&outcome.run.id)
    .with_artifact(&review_artifact.id);
    let passed_event = event(
        EventType::EvidenceRecorded,
        "review_passed recorded for task",
        vec![
            format!("task:{}", task.id),
            run_ref,
            format!("artifact:{}", review_artifact.id),
        ],
    );
    let review_artifact_id = review_artifact.id.clone();
    let updated = if direct_approval {
        let no_pending =
            EvidenceRecord::new(EvidenceKind::NoPendingApprovals, &task.id, "ratchet:review");
        let no_pending_event = event(
            EventType::EvidenceRecorded,
            "no_pending_approvals recorded for task",
            vec![format!("task:{}", task.id)],
        );
        advance(
            store,
            task,
            TaskState::Done,
            Companions {
                evidence: vec![review_passed, no_pending],
                artifacts: vec![review_artifact],
                events: vec![review_event, passed_event, no_pending_event],
                ..Companions::default()
            },
        )?
    } else {
        let (approval, approval_event) = open_approval_gate(task);
        advance(
            store,
            task,
            TaskState::ApprovalRequired,
            Companions {
                created_approval: Some(approval),
                evidence: vec![review_passed],
                artifacts: vec![review_artifact],
                events: vec![review_event, passed_event, approval_event],
                ..Companions::default()
            },
        )?
    };
    Ok(ReviewStage {
        task: updated,
        result: ReviewResult {
            review_artifact_id: Some(review_artifact_id),
            ..result(ReviewDisposition::Passed)
        },
    })
}

/// Adapter-normalized tool observations → ToolRun rows (observability only).
fn record_observed_events(store: &Store, outcome: &AskOutcome) -> Result<Vec<String>, BuildError> {
    let Some(response) = &outcome.response else {
        return Ok(Vec::new());
    };
    let conn = store.conn();
    let mut ids = Vec::new();
    for obs in &response.tool_observations {
        let mut args = vec![("summary", Json::str(redact(&py::prefix(&obs.summary, 200))))];
        if let Some(command) = obs.command.as_deref().filter(|c| !c.is_empty()) {
            args.push(("command", Json::str(redact(&py::prefix(command, 200)))));
        }
        let tool_run = ToolRun {
            id: new_id(),
            parent_run_id: Some(outcome.run.id.clone()),
            tool: obs.kind.clone(),
            arguments_json: Json::object(args).python(),
            status: RunStatus::Succeeded,
            result_ref: None,
            error: None,
            started_at: Timestamp::now().to_string(),
            ended_at: None,
        };
        rows::insert_tool_run(conn, &tool_run)?;
        insert_event(
            conn,
            &event(
                EventType::ToolCompleted,
                format!(
                    "runner reported {}: {}",
                    obs.kind,
                    redact(&py::prefix(&obs.summary, 120))
                ),
                vec![
                    format!("run:{}", outcome.run.id),
                    format!("tool_run:{}", tool_run.id),
                ],
            ),
        )?;
        ids.push(tool_run.id);
    }
    Ok(ids)
}

struct Attempt {
    task: Task,
    ask: AskOutcome,
    tool_run_ids: Vec<String>,
    diff_artifact_id: Option<String>,
    /// The run emitted a valid blocking signal (resolved on next derive).
    signal: bool,
    /// The run's intended-but-invalid signal diagnostic.
    signal_invalid: Option<String>,
}

#[allow(clippy::too_many_arguments)]
async fn run_implementation_attempt(
    store: &mut Store,
    task: &Task,
    agents: &BuildAgents<'_>,
    request: &AgentRequest,
    root: &Path,
    baseline: &WorkspaceBaseline,
    previous_state_digest: &str,
    stage: &'static str,
    attempt_number: usize,
    continuation: Continuation,
) -> Result<Attempt, BuildError> {
    let task_id = task.id.clone();
    let hook = move |run: &Run, _: &Artifact| {
        vec![dispatch_marker(
            &task_id,
            &run.id,
            stage,
            Some(attempt_number),
            continuation_refs(&continuation),
        )]
    };
    let outcome = run_ask(
        store,
        agents.implementer,
        request,
        agents.model.clone(),
        Some(agents.implementer_name),
        Some(&hook),
    )
    .await?;
    let unchanged = |task: &Task, ask: AskOutcome, tool_run_ids: Vec<String>| Attempt {
        task: task.clone(),
        ask,
        tool_run_ids,
        diff_artifact_id: None,
        signal: false,
        signal_invalid: None,
    };
    let Some(response) = outcome.response.clone() else {
        return Ok(unchanged(task, outcome, Vec::new()));
    };
    let tool_run_ids = record_observed_events(store, &outcome)?;

    // A run may end its whole output with a stage signal instead of work;
    // detection precedes diff extraction so a signal run never mints a DIFF.
    match classify_output(&response.output, outcome.run.role) {
        StageOutput::Ordinary => {}
        StageOutput::Invalid(code) => {
            let diagnostic = persist_signal_diagnostic(store, task, &outcome.run, stage, code)?;
            return Ok(Attempt {
                signal_invalid: Some(diagnostic.id),
                ..unchanged(task, outcome, tool_run_ids)
            });
        }
        StageOutput::Blocking => {
            return Ok(Attempt {
                signal: true,
                ..unchanged(task, outcome, tool_run_ids)
            });
        }
        StageOutput::Note(signal) => {
            send_note_signal(
                store,
                agents.signals,
                task,
                &outcome.run,
                &signal,
                stage,
                Some(attempt_number),
            )?;
        }
    }

    let current = tracked_workspace_files(root, baseline);
    let diff_text = render_workspace_diff(&baseline.files, &current);
    let digest = workspace_state_digest(&current);
    if diff_text.trim().is_empty() || digest == previous_state_digest {
        return Ok(unchanged(task, outcome, tool_run_ids));
    }

    let diff = task_artifact(
        ArtifactKind::Diff,
        &task.id,
        Some(&outcome.run.id),
        diff_text,
    );
    let record = EvidenceRecord::new(
        EvidenceKind::ImplementationProduced,
        &task.id,
        format!("agent:{}", agents.implementer.name()),
    )
    .with_run(&outcome.run.id);
    store.transaction(|conn| {
        insert_artifact(conn, &diff)?;
        insert_event(
            conn,
            &event(
                EventType::ArtifactCreated,
                "diff extracted from workspace after build",
                vec![
                    format!("run:{}", outcome.run.id),
                    format!("artifact:{}", diff.id),
                    format!("task:{}", task.id),
                ],
            ),
        )?;
        rows::record_evidence(conn, &record)?;
        insert_event(
            conn,
            &event(
                EventType::EvidenceRecorded,
                "implementation_produced recorded for task",
                vec![
                    format!("task:{}", task.id),
                    format!("run:{}", outcome.run.id),
                ],
            ),
        )?;
        Ok(())
    })?;
    let task = advance(store, task, TaskState::Implemented, Companions::default())?;
    let task = advance(store, &task, TaskState::Verifying, Companions::default())?;
    Ok(Attempt {
        task,
        ask: outcome,
        tool_run_ids,
        diff_artifact_id: Some(diff.id),
        signal: false,
        signal_invalid: None,
    })
}

/// Ordered, de-duplicated context refs of one fix attempt (not persisted;
/// computed for parity of the request shape and packet decoding).
fn check_fix_packet(blocking: &Artifact) -> Result<(), BuildError> {
    if blocking.kind == ArtifactKind::FixPacket
        && let Some(content) = &blocking.content
    {
        decode_fix_packet(content).map_err(|e| BuildError::Refusal {
            code: None,
            message: e.message,
        })?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The driver
// ---------------------------------------------------------------------------

fn review_inputs(
    conn: &Connection,
    position: &BuildPosition,
    records: &AttemptRecords,
) -> Option<ReviewInputs> {
    let _ = conn;
    Some(ReviewInputs {
        plan_run: position.plan_run.clone()?,
        plan_artifact: position.plan_artifact.clone()?,
        implementation_run: records.run.clone(),
        diff_artifact: records.diff_artifact.clone()?,
        verification_evidence: records.tests_passed.clone()?,
        verification_tool_run: records.verification_tool_run.clone()?,
        test_result_artifact: records.test_result_artifact.clone()?,
    })
}

#[allow(clippy::too_many_arguments)]
async fn drive(
    store: &mut Store,
    mut task: Task,
    agents: &BuildAgents<'_>,
    request: &AgentRequest,
    root: &Path,
    policy: &BuildPolicy,
    mut baseline: Option<WorkspaceBaseline>,
    prior_attempts: usize,
    resumed_from: Option<TaskState>,
) -> Result<BuildOutcome, BuildError> {
    let mut stop: Option<LoopStop> = None;
    let mut last_ask: Option<AskOutcome> = None;
    let mut plan_outcome: Option<AskOutcome> = None;
    let mut tool_run_ids: Vec<String> = Vec::new();
    let mut diff_artifact_id: Option<String> = None;
    let mut review: Option<ReviewResult> = None;
    let mut signal_escalation_id: Option<String> = None;

    loop {
        let position = derive_position(store.conn(), &task.id)?;
        task = position.task.clone();
        match position.next_action {
            NextAction::CollectContext => {
                collect_context(store, &task, root)?;
                task = advance(store, &task, TaskState::ContextReady, Companions::default())?;
            }
            NextAction::Plan => {
                let plan_request = AgentRequest {
                    role: AgentRole::Planner,
                    prompt: format!("{PLAN_DIRECTIVE}{}", request.prompt),
                    ..request.clone()
                };
                let task_id = task.id.clone();
                let hook = move |run: &Run, _: &Artifact| {
                    vec![dispatch_marker(&task_id, &run.id, "plan", None, None)]
                };
                let outcome = run_ask(
                    store,
                    agents.planner,
                    &plan_request,
                    agents.model.clone(),
                    Some(agents.implementer_name),
                    Some(&hook),
                )
                .await?;
                let usable = outcome
                    .response
                    .as_ref()
                    .is_some_and(|r| !r.output.trim().is_empty());
                if usable {
                    freeze_plan(store, &task, &outcome)?;
                }
                plan_outcome = Some(outcome);
                if !usable {
                    break;
                }
                task = advance(store, &task, TaskState::PlanReady, Companions::default())?;
            }
            NextAction::Advance => {
                let target = position.advance_target.unwrap_or(task.state);
                task = advance(store, &task, target, Companions::default())?;
            }
            NextAction::Verify => {
                task = run_verification(store, &task, policy.verification.as_ref(), root).await?;
                if task.state == TaskState::Verifying {
                    stop = Some(LoopStop::VerificationBlocked);
                    break;
                }
            }
            NextAction::Review => {
                let records = position.latest_records.as_ref();
                let Some(inputs) = records.and_then(|r| review_inputs(store.conn(), &position, r))
                else {
                    return Err(BuildError::Refusal {
                        code: Some("ledger_inconsistent"),
                        message: format!(
                            "task '{}' is REVIEWING without its full pinned input set",
                            task.id
                        ),
                    });
                };
                let subject = match review_subject(store.conn(), &task, &inputs) {
                    Ok(subject) => subject,
                    Err(err) => {
                        persist_review_diagnostic(store, &task, err.code, None, None)?;
                        review = Some(ReviewResult {
                            reason_code: Some(err.code.to_owned()),
                            ..result(ReviewDisposition::InvalidContext)
                        });
                        stop = Some(LoopStop::ReviewBlocked);
                        break;
                    }
                };
                // An answered review-stage signal resumes the review as a
                // continuation run carrying the exchange's provenance.
                let continuation = position.pending_signal.as_ref().and_then(|s| {
                    Some((s.message.as_ref()?.id.clone(), s.reply.as_ref()?.id.clone()))
                });
                let mut suffix = signal_appendix(
                    store.conn(),
                    agents.signals,
                    &task,
                    AgentRole::Reviewer,
                    agents.review_name,
                )?;
                suffix += &exchange_appendix(&position.exchanges);
                suffix += &notes_appendix(store.conn(), &task.id, AgentRole::Reviewer)?;
                let stage = run_review(
                    store,
                    &task,
                    agents,
                    request,
                    &inputs,
                    subject,
                    policy.direct_approval,
                    &suffix,
                    continuation,
                )
                .await?;
                task = stage.task;
                let disposition = stage.result.disposition;
                if disposition == ReviewDisposition::SignalInvalid {
                    signal_escalation_id = stage.result.diagnostic_artifact_id.clone();
                }
                review = Some(stage.result);
                match (disposition, task.state) {
                    (ReviewDisposition::SignalInvalid, _) => {
                        stop = Some(LoopStop::CommunicationBlocked);
                        break;
                    }
                    (ReviewDisposition::Signal, _) | (_, TaskState::Implementing) => continue,
                    (_, TaskState::Reviewing) => {
                        stop = Some(LoopStop::ReviewBlocked);
                        break;
                    }
                    _ => {
                        stop = Some(LoopStop::PassPromoted);
                        break;
                    }
                }
            }
            NextAction::RecoverSignal => {
                // Crash-gap recovery: persist the lost diagnostic and park —
                // never a fresh attempt, never a diff or verdict.
                if let Some(invalid) = &position.invalid_signal {
                    let diagnostic = persist_signal_diagnostic(
                        store,
                        &task,
                        &invalid.run,
                        &invalid.stage,
                        invalid.code,
                    )?;
                    signal_escalation_id = Some(diagnostic.id);
                }
                stop = Some(LoopStop::CommunicationBlocked);
                break;
            }
            NextAction::ResolveSignal => {
                let Some(open) = &position.pending_signal else {
                    stop = Some(LoopStop::CommunicationBlocked);
                    break;
                };
                let context = SignalDeliveryContext {
                    plan_artifact_id: position.plan_artifact.as_ref().map(|p| p.id.clone()),
                    plan_content: position
                        .plan_artifact
                        .as_ref()
                        .and_then(|p| p.content.clone()),
                    request_prompt: Some(position.request.prompt.clone()),
                    blocker_artifact_id: position.pending_input.as_ref().map(|a| a.id.clone()),
                };
                match resolve_open_signal(store, agents.signals, &task, open, &context).await? {
                    SignalResolution::Escalated(artifact) => {
                        signal_escalation_id = Some(artifact.id);
                        stop = Some(LoopStop::CommunicationBlocked);
                        break;
                    }
                    SignalResolution::Answered { .. } => {}
                }
            }
            NextAction::Dispatch => {
                if baseline.is_none() {
                    baseline = Some(match &position.baseline_pin {
                        Some(pin) => {
                            load_baseline(root, &task.id, pin).map_err(|e| BuildError::Refusal {
                                code: Some("baseline_corrupt"),
                                message: e.message,
                            })?
                        }
                        None => {
                            let snapshot = capture_baseline(root);
                            let pin = persist_baseline(root, &task.id, &snapshot).map_err(|e| {
                                BuildError::Io(format!("cannot publish the build baseline: {e}"))
                            })?;
                            persist_report(
                                store,
                                &task,
                                pin.encode(),
                                "durable build baseline pinned",
                            )?;
                            snapshot
                        }
                    });
                }
                let Some(base) = baseline.as_ref() else { break };
                // An ANSWERED pending signal re-dispatches the same attempt
                // as a continuation; the fix budget is consulted only for a
                // genuinely new implementer/fix dispatch.
                let answered = position.pending_signal.as_ref().and_then(|s| {
                    Some((
                        s.message.as_ref()?.id.clone(),
                        s.reply.as_ref()?.id.clone(),
                        s.attempt?,
                    ))
                });
                let (continuation, attempt_number) = match answered {
                    Some((message, reply, attempt)) => (Some((message, reply)), attempt),
                    None => {
                        if position.attempts() >= 1
                            && position.fix_runs_used() >= policy.max_fix_loops
                        {
                            stop = Some(if policy.max_fix_loops > 0 {
                                LoopStop::BudgetExhausted
                            } else {
                                LoopStop::LoopDisabled
                            });
                            break;
                        }
                        (None, position.attempts() + 1)
                    }
                };
                let plan = position
                    .plan_artifact
                    .as_ref()
                    .and_then(|p| p.content.clone())
                    .unwrap_or_default();
                let (mut prompt, stage) = match &position.pending_input {
                    None => (implement_prompt(&plan, &request.prompt), "implement"),
                    Some(blocking) => {
                        check_fix_packet(blocking)?;
                        let label = if blocking.kind == ArtifactKind::FixPacket {
                            "FIX PACKET (ratchet.fix_packet.v1)"
                        } else {
                            "FAILED VERIFICATION OUTPUT"
                        };
                        (
                            fix_prompt(
                                attempt_number,
                                &plan,
                                label,
                                blocking.content.as_deref().unwrap_or_default(),
                                &request.prompt,
                            ),
                            "fix",
                        )
                    }
                };
                prompt += &signal_appendix(
                    store.conn(),
                    agents.signals,
                    &task,
                    AgentRole::Implementer,
                    agents.implementer_name,
                )?;
                prompt += &exchange_appendix(&position.exchanges);
                prompt += &notes_appendix(store.conn(), &task.id, AgentRole::Implementer)?;
                let previous_digest = workspace_state_digest(&tracked_workspace_files(root, base));
                let attempt_request = AgentRequest {
                    prompt,
                    ..request.clone()
                };
                let attempt = run_implementation_attempt(
                    store,
                    &task,
                    agents,
                    &attempt_request,
                    root,
                    base,
                    &previous_digest,
                    stage,
                    attempt_number,
                    continuation,
                )
                .await?;
                task = attempt.task;
                tool_run_ids = attempt.tool_run_ids;
                diff_artifact_id = attempt.diff_artifact_id.clone();
                review = None;
                let failed = attempt.ask.response.is_none();
                last_ask = Some(attempt.ask);
                if failed {
                    stop = Some(LoopStop::RunFailed);
                    break;
                }
                if let Some(diagnostic) = attempt.signal_invalid {
                    signal_escalation_id = Some(diagnostic);
                    stop = Some(LoopStop::CommunicationBlocked);
                    break;
                }
                if attempt.signal {
                    continue;
                }
                if attempt.diff_artifact_id.is_none() {
                    stop = Some(if position.attempts() == 0 {
                        LoopStop::NoBlockingInput
                    } else {
                        LoopStop::NoWorkspaceChange
                    });
                    break;
                }
            }
            NextAction::Stop => {
                stop = Some(LoopStop::PassPromoted);
                break;
            }
        }
    }

    let final_position = derive_position(store.conn(), &task.id)?;
    if let Some(reason @ (LoopStop::BudgetExhausted | LoopStop::NoWorkspaceChange)) = stop {
        let record = LoopRecord {
            task_id: final_position.task.id.clone(),
            reason: reason.as_str(),
            fix_runs_used: final_position.fix_runs_used(),
            last_review_artifact_id: final_position.last_review_artifact_id.clone(),
            last_fix_packet_artifact_id: final_position.last_fix_packet_artifact_id.clone(),
            last_diff_artifact_id: final_position.last_diff_artifact_id.clone(),
        };
        persist_report(
            store,
            &final_position.task,
            record.encode(),
            &format!("fix loop stopped: {}", reason.as_str()),
        )?;
    }
    Ok(BuildOutcome {
        attempts: final_position.attempts(),
        task: final_position.task,
        ask: last_ask,
        planner: plan_outcome,
        diff_artifact_id,
        tool_run_ids,
        review,
        prior_attempts,
        resumed_from,
        stop,
        signal_escalation_id,
    })
}

/// Pre-execution checks `build` and `continue` share: a runner-backed
/// implementer holding a write grant.
pub fn check_implementer(
    is_runner: bool,
    effective_grant_read_only: bool,
    grant_name: &str,
) -> Result<(), BuildError> {
    if !is_runner {
        return Err(BuildError::Refusal {
            code: None,
            message: "build requires a runner-backed implementer".to_owned(),
        });
    }
    if effective_grant_read_only {
        return Err(BuildError::Refusal {
            code: None,
            message: format!(
                "build requires at least 'workspace_write' — configured grant '{grant_name}' cannot implement changes"
            ),
        });
    }
    Ok(())
}

/// Drive a freshly created task (reference `run_build`).
pub async fn run_build(
    store: &mut Store,
    task: Task,
    agents: &BuildAgents<'_>,
    request: &AgentRequest,
    root: &Path,
    policy: &BuildPolicy,
) -> Result<BuildOutcome, BuildError> {
    if task.state != TaskState::Created {
        return Err(BuildError::Refusal {
            code: None,
            message: format!(
                "task '{}' is at state '{}' — lifecycle already started; 'ratchet continue' resumes a parked build",
                task.id, task.state
            ),
        });
    }
    let record = BuildRequestRecord {
        task_id: task.id.clone(),
        prompt: request.prompt.clone(),
        implementer: agents.implementer_name.to_owned(),
        model: agents.model.clone(),
    };
    persist_report(
        store,
        &task,
        record.encode(),
        "build request persisted for resume",
    )?;
    drive(store, task, agents, request, root, policy, None, 0, None).await
}

/// Settle build-owned interrupted rows as cancelled (reference
/// `settle_interrupted_runs`).
fn settle_interrupted(store: &mut Store, position: &BuildPosition) -> Result<(), BuildError> {
    let task_id = position.task.id.clone();
    store.transaction(|conn| {
        for run in position
            .in_flight_runs
            .iter()
            .chain(&position.in_flight_delivery_runs)
        {
            let mut settled = run.clone();
            settled.status = RunStatus::Cancelled;
            settled.ended_at = Some(Timestamp::now().to_string());
            ratchet_store::records::update_run(conn, &settled)?;
            insert_event(
                conn,
                &event(
                    EventType::AgentRunFinished,
                    format!(
                        "agent '{}' interrupted; settled as cancelled by ratchet continue",
                        run.agent
                    ),
                    vec![format!("run:{}", run.id), format!("task:{task_id}")],
                ),
            )?;
        }
        for tool_run in &position.in_flight_tool_runs {
            let mut settled = tool_run.clone();
            settled.status = RunStatus::Cancelled;
            settled.ended_at = Some(Timestamp::now().to_string());
            settled.error =
                Some("interrupted; settled as cancelled by ratchet continue".to_owned());
            rows::update_tool_run(conn, &settled)?;
            insert_event(
                conn,
                &event(
                    EventType::ToolCompleted,
                    "verification interrupted; settled as cancelled by ratchet continue",
                    vec![
                        format!("task:{task_id}"),
                        format!("tool_run:{}", tool_run.id),
                    ],
                ),
            )?;
        }
        Ok(())
    })?;
    Ok(())
}

/// Interrupted build-owned runs, signal delivery runs and verification
/// tool runs, in the reference's listing order; `None` when there are none.
pub fn interrupted_ids(position: &BuildPosition) -> Option<Vec<String>> {
    let ids: Vec<String> = position
        .in_flight_runs
        .iter()
        .chain(&position.in_flight_delivery_runs)
        .map(|r| r.id.clone())
        .chain(position.in_flight_tool_runs.iter().map(|t| t.id.clone()))
        .collect();
    (!ids.is_empty()).then_some(ids)
}

/// Resume a parked build (reference `continue_build`).
pub async fn continue_build(
    store: &mut Store,
    task: Task,
    agents: &BuildAgents<'_>,
    root: &Path,
    policy: &BuildPolicy,
    settle: bool,
) -> Result<BuildOutcome, BuildError> {
    let refusal = |code: &'static str, message: String| {
        Err(BuildError::Refusal {
            code: Some(code),
            message,
        })
    };
    if task.state == TaskState::Done {
        return refusal(
            "terminal",
            format!("task '{}' is already DONE — nothing to resume", task.id),
        );
    }
    if task.state == TaskState::ApprovalRequired {
        return refusal(
            "awaiting_approval",
            format!(
                "task '{}' awaits human approval — 'ratchet approve {} --by <name>' closes it",
                task.id, task.id
            ),
        );
    }
    let mut position = derive_position(store.conn(), &task.id)?;
    if agents.implementer_name != position.request.implementer {
        return refusal(
            "implementer_mismatch",
            format!(
                "task '{}' was built by '{}' — this invocation resolves '{}'",
                task.id, position.request.implementer, agents.implementer_name
            ),
        );
    }
    if agents.model != position.request.model {
        let show = |m: &Option<String>| m.clone().unwrap_or_else(|| "None".to_owned());
        return refusal(
            "implementer_mismatch",
            format!(
                "task '{}' pinned model '{}' — this invocation resolves '{}'",
                task.id,
                show(&position.request.model),
                show(&agents.model)
            ),
        );
    }
    let baseline = match &position.baseline_pin {
        Some(pin) => Some(
            load_baseline(root, &task.id, pin).map_err(|e| BuildError::Refusal {
                code: Some("baseline_corrupt"),
                message: format!(
                    "baseline verification failed for task '{}': {}",
                    task.id, e.message
                ),
            })?,
        ),
        None => None,
    };
    if let Some(ids) = interrupted_ids(&position) {
        if !settle {
            return refusal(
                "run_in_flight",
                format!(
                    "task '{}' has interrupted build-owned/delivery runs ({}) — pass --settle-interrupted to mark them cancelled and resume",
                    task.id,
                    ids.join(", ")
                ),
            );
        }
        settle_interrupted(store, &position)?;
        position = derive_position(store.conn(), &task.id)?;
    }
    if position.next_action == NextAction::Dispatch
        && position.pending_signal.is_none()
        && position.attempts() >= 1
        && position.fix_runs_used() >= policy.max_fix_loops
    {
        return refusal(
            if policy.max_fix_loops > 0 {
                "budget_exhausted"
            } else {
                "loop_disabled"
            },
            format!(
                "fix budget exhausted: used {} of {} fix runs — raise 'budget.max_fix_loops' in ratchet.yaml to dispatch another fix",
                position.fix_runs_used(),
                policy.max_fix_loops
            ),
        );
    }
    let request = AgentRequest {
        task_id: Some(task.id.clone()),
        ..AgentRequest::new(position.request.prompt.clone(), AgentRole::Implementer)
    };
    let prior = position.attempts();
    let resumed_from = task.state;
    drive(
        store,
        task,
        agents,
        &request,
        root,
        policy,
        baseline,
        prior,
        Some(resumed_from),
    )
    .await
}

/// Record the human approval that closes a task (reference `approve`).
pub fn approve(store: &mut Store, task_id: &str, by: &str) -> Result<Task, BuildError> {
    let config_error = |message: String| BuildError::Refusal {
        code: None,
        message,
    };
    let Some(task) = rows::load_task(store.conn(), task_id)? else {
        return Err(config_error(format!("task '{task_id}' does not exist")));
    };
    if task.state != TaskState::ApprovalRequired {
        return Err(config_error(format!(
            "task '{task_id}' is at state '{}' - only a task at 'approval_required' can be approved",
            task.state
        )));
    }
    let Some(approval) = pending_approval(store, task_id)? else {
        return Err(config_error(format!(
            "task '{task_id}' has no pending approval to decide"
        )));
    };
    grant_approval(store, &task, approval, by, false)
}

/// The first pending approval of a task, in ledger order.
pub fn pending_approval(store: &Store, task_id: &str) -> Result<Option<Approval>, StoreError> {
    Ok(rows::all_approvals(store.conn())?
        .into_iter()
        .find(|a| a.task_id.as_deref() == Some(task_id) && a.status == ApprovalStatus::Pending))
}

/// Decide `approval` for `task` as `human:<by>`: the decision, the
/// `APPROVAL_GRANTED` evidence and event, and the DONE transition commit in
/// one transaction. `task_scoped` stamps the event with the task id (the
/// server operation does, the CLI command does not).
pub fn grant_approval(
    store: &mut Store,
    task: &Task,
    mut approval: Approval,
    by: &str,
    task_scoped: bool,
) -> Result<Task, BuildError> {
    approval.status = ApprovalStatus::Approved;
    approval.decided_by = Some(by.to_owned());
    approval.decided_at = Some(Timestamp::now().to_string());
    let granted = EvidenceRecord::new(
        EvidenceKind::ApprovalGranted,
        &task.id,
        format!("human:{by}"),
    );
    let mut granted_event = event(
        EventType::ApprovalGranted,
        format!("task completion approved by human:{by}"),
        vec![
            format!("task:{}", task.id),
            format!("approval:{}", approval.id),
        ],
    );
    if task_scoped {
        granted_event.task_id = Some(task.id.clone());
    }
    advance(
        store,
        task,
        TaskState::Done,
        Companions {
            updated_approval: Some(approval),
            evidence: vec![granted],
            events: vec![granted_event],
            ..Companions::default()
        },
    )
}
