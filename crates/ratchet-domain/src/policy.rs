//! Declarative communication policy (reference `ratchet/core/policy.py`,
//! P5.1): roles, message types, scopes and the two bounded counts. Pair
//! evaluation is pure; the ledger-backed budget counts live with the store.

use std::fmt;

use crate::protocol::{BudgetDimension, BudgetScope};
use crate::pytext::{repr_opt, repr_str};
use crate::vocab::{AgentRole, MessageType};

/// A policy principal: an agent role, or the human / Ratchet classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Principal {
    Role(AgentRole),
    Human,
    Ratchet,
}

impl Principal {
    pub fn value(self) -> &'static str {
        match self {
            Principal::Role(role) => role.as_str(),
            Principal::Human => "human",
            Principal::Ratchet => "ratchet",
        }
    }
}

/// One exact sender-role → recipient-role edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyEdge {
    pub sender: AgentRole,
    pub recipient: AgentRole,
    pub types: Vec<MessageType>,
    pub blocking_allowed: bool,
}

/// Ledger-derived limits for one room/task scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommunicationBudgets {
    pub max_agent_turns: i64,
    pub max_blocking_messages: i64,
}

pub const DEFAULT_BUDGETS: CommunicationBudgets = CommunicationBudgets {
    max_agent_turns: 16,
    max_blocking_messages: 3,
};

/// Frozen policy values; `edges: None` leaves role pairs unrestricted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationPolicy {
    pub budgets: CommunicationBudgets,
    pub edges: Option<Vec<PolicyEdge>>,
}

impl Default for CommunicationPolicy {
    fn default() -> Self {
        CommunicationPolicy {
            budgets: DEFAULT_BUDGETS,
            edges: None,
        }
    }
}

/// The complete pure-evaluation input for one prospective message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PolicyEnvelope {
    pub sender: Principal,
    pub recipient: Principal,
    pub kind: MessageType,
    pub blocking: bool,
    pub room_id: Option<String>,
    pub task_id: Option<String>,
}

/// A communication edge or budget not admitted by policy (reference
/// `CommunicationPolicyRefusal` family). Displays the reference's message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyRefusal {
    EdgeNotPermitted(String),
    TypeNotPermitted(String),
    BlockingNotPermitted(String),
    TurnBudgetExhausted(String),
    BlockingBudgetExhausted(String),
    /// Stage-scoped budgets (reference `scope="stage"`).
    StageTurnBudgetExhausted(String),
    StageBlockingBudgetExhausted(String),
    /// Stage identity or service configuration mismatch
    /// (reference `StageContextRefusal`).
    StageContext(String),
    /// Traffic outside the declared stage schedule/participants
    /// (reference `StageScheduleRefusal`).
    StageSchedule(String),
}

impl PolicyRefusal {
    /// `(scope, dimension)` of a budget refusal.
    pub fn budget(&self) -> Option<(BudgetScope, BudgetDimension)> {
        match self {
            PolicyRefusal::TurnBudgetExhausted(_) => {
                Some((BudgetScope::Aggregate, BudgetDimension::Turn))
            }
            PolicyRefusal::BlockingBudgetExhausted(_) => {
                Some((BudgetScope::Aggregate, BudgetDimension::Blocking))
            }
            PolicyRefusal::StageTurnBudgetExhausted(_) => {
                Some((BudgetScope::Stage, BudgetDimension::Turn))
            }
            PolicyRefusal::StageBlockingBudgetExhausted(_) => {
                Some((BudgetScope::Stage, BudgetDimension::Blocking))
            }
            _ => None,
        }
    }
}

impl fmt::Display for PolicyRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PolicyRefusal::EdgeNotPermitted(m)
            | PolicyRefusal::TypeNotPermitted(m)
            | PolicyRefusal::BlockingNotPermitted(m)
            | PolicyRefusal::TurnBudgetExhausted(m)
            | PolicyRefusal::BlockingBudgetExhausted(m)
            | PolicyRefusal::StageTurnBudgetExhausted(m)
            | PolicyRefusal::StageBlockingBudgetExhausted(m)
            | PolicyRefusal::StageContext(m)
            | PolicyRefusal::StageSchedule(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for PolicyRefusal {}

/// A `MESSAGE_DELIVERED` marker may carry exactly one of these references
/// when delivery admitted a prospective reply type before provider I/O.
pub const REPLY_ADMISSION_REFERENCE_PREFIX: &str = "reply-type:";

pub fn reply_admission_reference(reply_type: MessageType) -> String {
    format!("{REPLY_ADMISSION_REFERENCE_PREFIX}{reply_type}")
}

/// Evaluate one envelope deterministically without I/O.
pub fn evaluate_edge(
    policy: &CommunicationPolicy,
    envelope: &PolicyEnvelope,
) -> Result<(), PolicyRefusal> {
    // Pair policy governs role-to-role collaboration only.
    let (Principal::Role(sender), Principal::Role(recipient)) =
        (envelope.sender, envelope.recipient)
    else {
        return Ok(());
    };
    let Some(edges) = &policy.edges else {
        return Ok(());
    };
    let pair = format!(
        "{} -> {}",
        repr_str(sender.as_str()),
        repr_str(recipient.as_str())
    );
    let Some(edge) = edges
        .iter()
        .find(|e| e.sender == sender && e.recipient == recipient)
    else {
        return Err(PolicyRefusal::EdgeNotPermitted(format!(
            "communication edge {pair} is not permitted"
        )));
    };
    if envelope.kind == MessageType::System || !edge.types.contains(&envelope.kind) {
        return Err(PolicyRefusal::TypeNotPermitted(format!(
            "message type {} is not permitted on communication edge {pair}",
            repr_str(envelope.kind.as_str())
        )));
    }
    if envelope.blocking && !edge.blocking_allowed {
        return Err(PolicyRefusal::BlockingNotPermitted(format!(
            "blocking messages are not permitted on communication edge {pair}"
        )));
    }
    Ok(())
}

/// Sender principal from its prefix or its authorship Run role.
pub fn principal_for_sender(sender: &str, run_role: Option<&str>) -> Result<Principal, String> {
    if sender.starts_with("human:") {
        return Ok(Principal::Human);
    }
    if sender.starts_with("ratchet:") {
        return Ok(Principal::Ratchet);
    }
    match run_role {
        None => Err(format!(
            "bare sender {} requires the authorship Run role as run_role",
            repr_str(sender)
        )),
        Some(role) => coerce_role(role),
    }
}

/// Recipient principal from role provenance or identity prefix.
pub fn principal_for_recipient(
    recipient: Option<&str>,
    recipient_role: Option<&str>,
) -> Result<Principal, String> {
    if let Some(role) = recipient_role {
        return coerce_role(role);
    }
    match recipient {
        Some(r) if r.starts_with("human:") => Ok(Principal::Human),
        Some(r) if r.starts_with("ratchet:") => Ok(Principal::Ratchet),
        _ => Ok(Principal::Role(AgentRole::Participant)),
    }
}

fn coerce_role(value: &str) -> Result<Principal, String> {
    AgentRole::parse(value)
        .map(Principal::Role)
        .ok_or_else(|| format!("invalid AgentRole policy principal {}", repr_str(value)))
}

/// Budget refusal text for one exact room/task scope.
pub fn turn_budget_exhausted(
    room_id: Option<&str>,
    task_id: Option<&str>,
    used: i64,
    limit: i64,
) -> PolicyRefusal {
    PolicyRefusal::TurnBudgetExhausted(format!(
        "agent-turn budget exhausted for scope (room_id={}, task_id={}): {used} of {limit} used",
        repr_opt(room_id),
        repr_opt(task_id)
    ))
}

pub fn blocking_budget_exhausted(
    room_id: Option<&str>,
    task_id: Option<&str>,
    used: i64,
    limit: i64,
) -> PolicyRefusal {
    PolicyRefusal::BlockingBudgetExhausted(format!(
        "blocking-message budget exhausted for scope (room_id={}, task_id={}): {used} of {limit} used",
        repr_opt(room_id),
        repr_opt(task_id)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope(sender: Principal, recipient: Principal, blocking: bool) -> PolicyEnvelope {
        PolicyEnvelope {
            sender,
            recipient,
            kind: MessageType::Challenge,
            blocking,
            room_id: None,
            task_id: Some("t".to_owned()),
        }
    }

    #[test]
    fn pair_policy_is_role_to_role_only() {
        let policy = CommunicationPolicy {
            budgets: DEFAULT_BUDGETS,
            edges: Some(vec![PolicyEdge {
                sender: AgentRole::Reviewer,
                recipient: AgentRole::Planner,
                types: vec![MessageType::Challenge],
                blocking_allowed: false,
            }]),
        };
        let reviewer = Principal::Role(AgentRole::Reviewer);
        let planner = Principal::Role(AgentRole::Planner);
        assert!(evaluate_edge(&policy, &envelope(Principal::Human, planner, true)).is_ok());
        assert_eq!(
            evaluate_edge(&policy, &envelope(reviewer, planner, true))
                .expect_err("blocking is not allowed")
                .to_string(),
            "blocking messages are not permitted on communication edge 'reviewer' -> 'planner'"
        );
        assert_eq!(
            evaluate_edge(&policy, &envelope(planner, reviewer, false))
                .expect_err("the reverse pair is undeclared")
                .to_string(),
            "communication edge 'planner' -> 'reviewer' is not permitted"
        );
    }

    #[test]
    fn principals() {
        assert_eq!(principal_for_sender("human:u", None), Ok(Principal::Human));
        assert!(principal_for_sender("codex", None).is_err());
        assert_eq!(
            principal_for_recipient(Some("codex"), None),
            Ok(Principal::Role(AgentRole::Participant))
        );
        assert_eq!(
            turn_budget_exhausted(None, Some("t"), 16, 16).to_string(),
            "agent-turn budget exhausted for scope (room_id=None, task_id='t'): 16 of 16 used"
        );
    }
}
