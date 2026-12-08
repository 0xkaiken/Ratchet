//! Crash-safe single-agent run (reference `ratchet/core/orchestrator.py::
//! run_ask`, SPEC §5, §25, App. B.1). Persistence order is the contract:
//!
//! 1. **Tx 1, before provider I/O** — the `Run(RUNNING)` row, its
//!    `run_input` artifact and `AGENT_RUN_STARTED` commit together, so the
//!    prompt survives any crash, timeout or failure;
//! 2. the provider call — nothing is persisted here;
//! 3. **final Tx** — success writes `run_output` + `SUCCEEDED` +
//!    `AGENT_RUN_FINISHED`; failure writes `FAILED` + `AGENT_RUN_FINISHED`
//!    with the sanitized error and no output artifact.
//!
//! Family-blind (App. B.2): API and runner agents take this same path. A
//! one-shot ask creates no Message and no Task (App. A.2/B.1).

use ratchet_domain::Timestamp;
use ratchet_domain::agent::{Agent, AgentError, AgentErrorKind, AgentRequest, AgentResponse};
use ratchet_domain::records::{Artifact, ArtifactKind, EventLogEntry, EventType, Run, RunStatus};
use ratchet_store::records::{insert_artifact, insert_event, insert_run, update_run};
use ratchet_store::{Store, StoreError};
use rusqlite::Connection;

#[derive(Debug, Clone)]
pub struct AskOutcome {
    pub run: Run,
    pub response: Option<AgentResponse>,
    /// Sanitized, persisted failure text.
    pub error: Option<String>,
    pub cause: Option<AgentError>,
}

/// Extra events committed inside Tx1 (e.g. the build dispatch marker that
/// binds the run to a build stage).
pub type PreProvider<'a> = &'a dyn Fn(&Run, &Artifact) -> Vec<EventLogEntry>;

/// A Tx1 hook that reads committed state and may veto the run: a refusal
/// rolls the staged run back atomically (reference delivery binding hook).
pub type BindingHook<'a, E> =
    &'a dyn Fn(&Connection, &Run, &Artifact) -> Result<Vec<EventLogEntry>, E>;

#[derive(Debug)]
pub enum AskError<E> {
    Store(StoreError),
    /// The binding hook vetoed the run; nothing was persisted.
    Hook(E),
}

impl<E> From<StoreError> for AskError<E> {
    fn from(err: StoreError) -> Self {
        AskError::Store(err)
    }
}

pub async fn run_ask(
    store: &mut Store,
    agent: &dyn Agent,
    request: &AgentRequest,
    model: Option<String>,
    agent_name: Option<&str>,
    pre_provider: Option<PreProvider<'_>>,
) -> Result<AskOutcome, StoreError> {
    let hook = pre_provider.map(|hook| {
        move |_: &Connection, run: &Run, input: &Artifact| {
            Ok::<_, std::convert::Infallible>(hook(run, input))
        }
    });
    let bound: Option<BindingHook<'_, std::convert::Infallible>> =
        hook.as_ref().map(|h| h as BindingHook<'_, _>);
    run_ask_bound(store, agent, request, model, agent_name, bound)
        .await
        .map_err(|err| match err {
            AskError::Store(err) => err,
            AskError::Hook(never) => match never {},
        })
}

pub async fn run_ask_bound<E>(
    store: &mut Store,
    agent: &dyn Agent,
    request: &AgentRequest,
    model: Option<String>,
    agent_name: Option<&str>,
    hook: Option<BindingHook<'_, E>>,
) -> Result<AskOutcome, AskError<E>> {
    let mut run = Run::started(
        agent_name.unwrap_or(agent.name()),
        request.role,
        model,
        request.task_id.clone(),
    );

    let mut vetoed: Option<E> = None;
    let staged = store.transaction(|conn| {
        insert_run(conn, &run)?;
        let input = Artifact::for_run(ArtifactKind::RunInput, &run.id, &request.prompt);
        insert_artifact(conn, &input)?;
        insert_event(
            conn,
            &EventLogEntry::new(
                EventType::AgentRunStarted,
                format!("agent '{}' started", run.agent),
                vec![format!("run:{}", run.id), format!("artifact:{}", input.id)],
            ),
        )?;
        if let Some(hook) = hook {
            match hook(conn, &run, &input) {
                Ok(entries) => {
                    for entry in entries {
                        insert_event(conn, &entry)?;
                    }
                }
                Err(refusal) => {
                    vetoed = Some(refusal);
                    return Err(StoreError::InvalidRow("binding hook refused".to_owned()));
                }
            }
        }
        Ok(())
    });
    if let Some(refusal) = vetoed {
        return Err(AskError::Hook(refusal));
    }
    staged?;

    match agent.run(request).await {
        Err(err) => {
            let safe_error = err.message.clone();
            run.status = RunStatus::Failed;
            run.ended_at = Some(Timestamp::now().to_string());
            store.transaction(|conn| {
                update_run(conn, &run)?;
                insert_event(
                    conn,
                    &EventLogEntry::new(
                        EventType::AgentRunFinished,
                        format!("agent '{}' failed: {safe_error}", run.agent),
                        vec![format!("run:{}", run.id)],
                    ),
                )?;
                if request.resume_session_ref.is_some()
                    && err.kind == AgentErrorKind::SessionResumeUnavailable
                {
                    // P7.4 durable eligibility: committed with the failure so
                    // the owed one-time fresh fallback survives a crash.
                    let mut rejected = EventLogEntry::new(
                        EventType::RunSessionResumeRejected,
                        format!(
                            "agent '{}' positively rejected the supplied session continuation reference — the delivery initiation's one-time fresh fallback remains owed",
                            run.agent
                        ),
                        vec![format!("run:{}", run.id)],
                    );
                    rejected.room_id = request.room_id.clone();
                    rejected.task_id = run.task_id.clone();
                    insert_event(conn, &rejected)?;
                }
                Ok(())
            })?;
            Ok(AskOutcome {
                run,
                response: None,
                error: Some(safe_error),
                cause: Some(err),
            })
        }
        Ok(response) => {
            run.status = RunStatus::Succeeded;
            let usage = response.usage.unwrap_or_default();
            if response.usage.is_some() {
                run.input_size = usage.input_tokens;
                run.output_size = usage.output_tokens;
                run.cost_usd = usage.cost_usd;
            }
            // App. C.6: runner observations land as nullable facts; an
            // absent observation keeps the row in its pre-C.6 shape.
            if let Some(observation) = &response.observation {
                run.resolved_model = observation.resolved_model.clone();
                run.adapter_version = observation.adapter_version.clone();
                run.backend = observation.backend.clone();
                run.external_session_ref = observation.external_session_ref.clone();
            }
            run.ended_at = Some(Timestamp::now().to_string());
            store.transaction(|conn| {
                update_run(conn, &run)?;
                let output = Artifact::for_run(ArtifactKind::RunOutput, &run.id, &response.output);
                insert_artifact(conn, &output)?;
                insert_event(
                    conn,
                    &EventLogEntry::new(
                        EventType::AgentRunFinished,
                        format!("agent '{}' succeeded", run.agent),
                        vec![format!("run:{}", run.id), format!("artifact:{}", output.id)],
                    ),
                )?;
                Ok(())
            })?;
            Ok(AskOutcome {
                run,
                response: Some(response),
                error: None,
                cause: None,
            })
        }
    }
}
