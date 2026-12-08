//! The deterministic task state machine and the evidence contract
//! (reference `ratchet/core/state_machine.py`, `ratchet/core/evidence.py`;
//! SPEC §6, App. A.1/A.3).
//!
//! A machine is bound to one task and consults only evidence recorded for
//! that task: a kind in a caller's hand is a claim, a stored record is proof.

use std::collections::BTreeSet;
use std::fmt;

use crate::records::EvidenceRecord;
use crate::vocab::{EvidenceKind, TaskState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transition {
    pub target: TaskState,
    pub required: &'static [EvidenceKind],
}

const fn edge(target: TaskState, required: &'static [EvidenceKind]) -> Transition {
    Transition { target, required }
}

/// All legal edges, in the reference's declaration order.
pub fn transitions(state: TaskState) -> &'static [Transition] {
    use EvidenceKind as E;
    use TaskState as S;
    const CREATED: &[Transition] = &[edge(S::ContextReady, &[E::ContextCollected])];
    const CONTEXT_READY: &[Transition] = &[edge(S::PlanReady, &[E::PlanProduced])];
    const PLAN_READY: &[Transition] = &[edge(S::Implementing, &[])];
    const IMPLEMENTING: &[Transition] = &[edge(S::Implemented, &[E::ImplementationProduced])];
    const IMPLEMENTED: &[Transition] = &[edge(S::Verifying, &[])];
    const VERIFYING: &[Transition] = &[
        edge(S::Reviewing, &[E::TestsPassed]),
        edge(S::Implementing, &[]),
    ];
    const REVIEWING: &[Transition] = &[
        edge(S::ApprovalRequired, &[E::ReviewPassed]),
        edge(
            S::Done,
            &[E::TestsPassed, E::ReviewPassed, E::NoPendingApprovals],
        ),
        edge(S::Implementing, &[]),
    ];
    const APPROVAL_REQUIRED: &[Transition] = &[edge(S::Done, &[E::ApprovalGranted])];
    match state {
        S::Created => CREATED,
        S::ContextReady => CONTEXT_READY,
        S::PlanReady => PLAN_READY,
        S::Implementing => IMPLEMENTING,
        S::Implemented => IMPLEMENTED,
        S::Verifying => VERIFYING,
        S::Reviewing => REVIEWING,
        S::ApprovalRequired => APPROVAL_REQUIRED,
        S::Done => &[],
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateMachineError {
    Illegal {
        current: TaskState,
        target: TaskState,
    },
    MissingEvidence {
        current: TaskState,
        target: TaskState,
        missing: Vec<EvidenceKind>,
    },
}

impl fmt::Display for StateMachineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateMachineError::Illegal { current, target } => {
                write!(f, "Illegal transition: {current} -> {target}")
            }
            StateMachineError::MissingEvidence {
                current,
                target,
                missing,
            } => {
                let mut names: Vec<&str> = missing.iter().map(|k| k.as_str()).collect();
                names.sort_unstable();
                write!(
                    f,
                    "Transition {current} -> {target} blocked, missing stored evidence: {}",
                    names.join(", ")
                )
            }
        }
    }
}

impl std::error::Error for StateMachineError {}

/// Per-task guard over the transition table.
#[derive(Debug, Clone)]
pub struct TaskStateMachine {
    pub state: TaskState,
}

impl TaskStateMachine {
    pub fn new(state: TaskState) -> TaskStateMachine {
        TaskStateMachine { state }
    }

    pub fn is_terminal(&self) -> bool {
        transitions(self.state).is_empty()
    }

    fn lookup(&self, target: TaskState) -> Result<&'static Transition, StateMachineError> {
        transitions(self.state)
            .iter()
            .find(|t| t.target == target)
            .ok_or(StateMachineError::Illegal {
                current: self.state,
                target,
            })
    }

    /// Kinds still missing for an edge (`recorded`: this task's stored kinds).
    pub fn missing_evidence_for(
        &self,
        target: TaskState,
        recorded: &BTreeSet<EvidenceKind>,
    ) -> Result<Vec<EvidenceKind>, StateMachineError> {
        let edge = self.lookup(target)?;
        Ok(edge
            .required
            .iter()
            .copied()
            .filter(|k| !recorded.contains(k))
            .collect())
    }

    /// Move to `target` if the edge is legal and every gate has proof.
    pub fn transition(
        &mut self,
        target: TaskState,
        recorded: &BTreeSet<EvidenceKind>,
    ) -> Result<(), StateMachineError> {
        let missing = self.missing_evidence_for(target, recorded)?;
        if !missing.is_empty() {
            return Err(StateMachineError::MissingEvidence {
                current: self.state,
                target,
                missing,
            });
        }
        self.state = target;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceError(pub String);

impl fmt::Display for EvidenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EvidenceError {}

/// Refuse evidence lacking its kind's provenance or authored by a producer
/// that may not attest it (reference `validate_provenance`).
pub fn validate_provenance(record: &EvidenceRecord) -> Result<(), EvidenceError> {
    let mut missing: Vec<&str> = Vec::new();
    match record.kind {
        EvidenceKind::PlanProduced
        | EvidenceKind::ImplementationProduced
        | EvidenceKind::ReviewPassed
            if record.run_id.is_none() =>
        {
            missing.push("run_id");
        }
        EvidenceKind::TestsPassed if record.tool_run_id.is_none() => missing.push("tool_run_id"),
        _ => {}
    }
    if !missing.is_empty() {
        return Err(EvidenceError(format!(
            "Evidence kind '{}' requires provenance fields: {}",
            record.kind,
            missing.join(", ")
        )));
    }
    let allowed = match record.kind {
        EvidenceKind::ApprovalGranted => Some("human:"),
        EvidenceKind::NoPendingApprovals => Some("ratchet:"),
        _ => None,
    };
    if let Some(prefix) = allowed
        && !record.produced_by.starts_with(prefix)
    {
        return Err(EvidenceError(format!(
            "Evidence kind '{}' may only be produced by prefixes [{prefix}]; got '{}'",
            record.kind, record.produced_by
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gates_demand_recorded_evidence() {
        let mut machine = TaskStateMachine::new(TaskState::Reviewing);
        let none = BTreeSet::new();
        let err = machine
            .transition(TaskState::Done, &none)
            .expect_err("gated");
        assert_eq!(
            err.to_string(),
            "Transition reviewing -> done blocked, missing stored evidence: no_pending_approvals, review_passed, tests_passed"
        );
        assert!(machine.transition(TaskState::Implementing, &none).is_ok());
        assert_eq!(
            machine
                .transition(TaskState::Done, &none)
                .expect_err("illegal")
                .to_string(),
            "Illegal transition: implementing -> done"
        );
    }

    #[test]
    fn only_humans_approve() {
        let record = EvidenceRecord::new(EvidenceKind::ApprovalGranted, "t", "agent:codex");
        assert!(validate_provenance(&record).is_err());
        let human = EvidenceRecord::new(EvidenceKind::ApprovalGranted, "t", "human:utku");
        assert!(validate_provenance(&human).is_ok());
    }
}
