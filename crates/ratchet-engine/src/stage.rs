//! Stage admission shared by the bus and delivery (reference
//! `ratchet/core/stage_policy.py`): the active stage's identity, schedule,
//! edges and budgets. No scheduling.

use ratchet_domain::policy::{
    CommunicationPolicy, PolicyEnvelope, PolicyRefusal, Principal, evaluate_edge,
};
use ratchet_domain::protocol::{
    ProtocolDefinition, StageContext, StageDefinition, stage_for_context,
};
use ratchet_domain::vocab::MessageType;
use ratchet_store::rooms;
use rusqlite::Connection;

use crate::bus::BusError;

/// One active stage occurrence.
#[derive(Debug, Clone)]
pub struct StageAdmission {
    pub context: StageContext,
    pub stage_key: String,
    pub stage: StageDefinition,
    pub policy: CommunicationPolicy,
}

fn context_refusal<T>(message: &str) -> Result<T, PolicyRefusal> {
    Err(PolicyRefusal::StageContext(message.to_owned()))
}

impl StageAdmission {
    pub fn new(
        context: StageContext,
        definition: &ProtocolDefinition,
    ) -> Result<StageAdmission, PolicyRefusal> {
        let stage = stage_for_context(definition, &context)
            .map_err(|e| PolicyRefusal::StageContext(e.0))?
            .clone();
        let policy = CommunicationPolicy {
            budgets: stage.budgets.policy_budgets(),
            edges: Some(stage.edges.iter().map(|e| e.policy_edge()).collect()),
        };
        Ok(StageAdmission {
            stage_key: context.stage_key(),
            context,
            stage,
            policy,
        })
    }

    /// A record belongs to the active stage's scope and identity.
    pub fn check_record(
        &self,
        room_id: Option<&str>,
        task_id: Option<&str>,
        stage_key: Option<&str>,
        allow_unstamped: bool,
    ) -> Result<(), PolicyRefusal> {
        if (room_id, task_id)
            != (
                self.context.room_id.as_deref(),
                self.context.task_id.as_deref(),
            )
        {
            return context_refusal("record scope differs from active stage scope");
        }
        if stage_key != Some(self.stage_key.as_str()) && !(allow_unstamped && stage_key.is_none()) {
            return context_refusal("record stage key differs from active stage");
        }
        Ok(())
    }

    pub fn check_type(&self, kind: MessageType) -> Result<(), PolicyRefusal> {
        if !self.stage.allowed_message_types.contains(&kind) {
            return Err(PolicyRefusal::StageSchedule(format!(
                "{kind} is outside stage {}",
                self.stage.id
            )));
        }
        Ok(())
    }

    pub fn check_edge(&self, envelope: &PolicyEnvelope) -> Result<(), PolicyRefusal> {
        self.check_type(envelope.kind)?;
        for principal in [envelope.sender, envelope.recipient] {
            if let Principal::Role(role) = principal
                && !self.stage.participants.contains(&role)
            {
                return Err(PolicyRefusal::StageSchedule(format!(
                    "role {role} is not a stage participant"
                )));
            }
        }
        evaluate_edge(&self.policy, envelope)
    }

    pub fn check_turn_budget(&self, conn: &Connection) -> Result<(), BusError> {
        let used = rooms::count_stage_deliveries(
            conn,
            self.context.room_id.as_deref(),
            self.context.task_id.as_deref(),
            &self.stage_key,
        )?;
        if used >= self.policy.budgets.max_agent_turns {
            return Err(BusError::Policy(PolicyRefusal::StageTurnBudgetExhausted(
                format!("stage {}: agent-turn budget exhausted", self.stage_key),
            )));
        }
        Ok(())
    }

    pub fn check_blocking_budget(&self, conn: &Connection) -> Result<(), BusError> {
        let used = rooms::stage_blocking_senders(
            conn,
            self.context.room_id.as_deref(),
            self.context.task_id.as_deref(),
            &self.stage_key,
        )?
        .iter()
        .filter(|s| !s.starts_with("human:"))
        .count() as i64;
        if used >= self.policy.budgets.max_blocking_messages {
            return Err(BusError::Policy(
                PolicyRefusal::StageBlockingBudgetExhausted(format!(
                    "stage {}: blocking-message budget exhausted",
                    self.stage_key
                )),
            ));
        }
        Ok(())
    }
}
