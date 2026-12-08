//! Immutable discussion definitions and pure completion decisions
//! (reference `ratchet/core/protocols.py`, P5.2), their frozen v1 array
//! encodings (`ratchet/core/protocol_encoding.py`) and the typed outcome
//! observation (`ratchet/core/protocol_outcomes.py`).
//!
//! Facts are supplied by a trusted collector; nothing here reads the ledger
//! or schedules work.

use sha2::{Digest, Sha256};

use crate::json::{Json, parse_strict};
use crate::policy::{CommunicationBudgets, PolicyEdge};
use crate::vocab::{AgentRole, BackendType, MessageType, RunnerCapability};

/// Inconsistent definition, context or facts (reference `ProtocolFactsError`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ProtocolFactsError(pub String);

fn facts_error<T>(message: &str) -> Result<T, ProtocolFactsError> {
    Err(ProtocolFactsError(message.to_owned()))
}

fn invalid<T>(message: &str) -> Result<T, String> {
    Err(message.to_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StageBudgets {
    pub max_agent_turns: i64,
    pub max_blocking_messages: i64,
}

impl StageBudgets {
    pub fn new(max_agent_turns: i64, max_blocking_messages: i64) -> Result<StageBudgets, String> {
        if !(1..=1000).contains(&max_agent_turns) {
            return invalid("max_agent_turns must be between 1 and 1000");
        }
        if !(0..=1000).contains(&max_blocking_messages) {
            return invalid("max_blocking_messages must be between 0 and 1000");
        }
        Ok(StageBudgets {
            max_agent_turns,
            max_blocking_messages,
        })
    }

    pub fn policy_budgets(self) -> CommunicationBudgets {
        CommunicationBudgets {
            max_agent_turns: self.max_agent_turns,
            max_blocking_messages: self.max_blocking_messages,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageEdge {
    pub sender: AgentRole,
    pub recipient: AgentRole,
    pub types: Vec<MessageType>,
    pub blocking_allowed: bool,
}

impl StageEdge {
    pub fn new(
        sender: AgentRole,
        recipient: AgentRole,
        types: Vec<MessageType>,
        blocking_allowed: bool,
    ) -> Result<StageEdge, String> {
        if sender == recipient {
            return invalid("self-pairs are not permitted");
        }
        if types.contains(&MessageType::System) {
            return invalid("system is not a stage message type");
        }
        if blocking_allowed && !types.iter().any(|t| t.is_blocking_capable()) {
            return invalid("blocking edge requires a blocking-capable type");
        }
        Ok(StageEdge {
            sender,
            recipient,
            types,
            blocking_allowed,
        })
    }

    pub fn policy_edge(&self) -> PolicyEdge {
        PolicyEdge {
            sender: self.sender,
            recipient: self.recipient,
            types: self.types.clone(),
            blocking_allowed: self.blocking_allowed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParticipantRequirement {
    pub role: AgentRole,
    pub required_capabilities: Vec<RunnerCapability>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpectedOutput {
    pub role: AgentRole,
    pub kind: MessageType,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StageCompletion {
    pub require_synthesis: bool,
    pub early_stop_on_answered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageDefinition {
    pub id: String,
    pub participants: Vec<AgentRole>,
    pub edges: Vec<StageEdge>,
    pub allowed_message_types: Vec<MessageType>,
    pub budgets: StageBudgets,
    pub expected_outputs: Vec<ExpectedOutput>,
    pub completion: StageCompletion,
}

fn has_duplicates<T: PartialEq>(items: &[T]) -> bool {
    items
        .iter()
        .enumerate()
        .any(|(i, item)| items[..i].contains(item))
}

impl StageDefinition {
    /// The reference's `__post_init__` invariants.
    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_empty() {
            return invalid("stage id must be nonempty");
        }
        if self.participants.is_empty() || has_duplicates(&self.participants) {
            return invalid("stage participants must be nonempty and unique");
        }
        let outputs: Vec<AgentRole> = self.expected_outputs.iter().map(|o| o.role).collect();
        if has_duplicates(&outputs)
            || outputs.len() != self.participants.len()
            || !outputs.iter().all(|r| self.participants.contains(r))
        {
            return invalid("expected_outputs must declare exactly one output per stage role");
        }
        let allowed = &self.allowed_message_types;
        if allowed.is_empty() || allowed.contains(&MessageType::System) {
            return invalid("stage types must be nonempty and exclude system");
        }
        if self
            .expected_outputs
            .iter()
            .any(|o| !allowed.contains(&o.kind))
        {
            return invalid("expected output type is outside the stage schedule");
        }
        let pairs: Vec<(AgentRole, AgentRole)> =
            self.edges.iter().map(|e| (e.sender, e.recipient)).collect();
        if has_duplicates(&pairs) {
            return invalid("duplicate stage edge");
        }
        for edge in &self.edges {
            if !self.participants.contains(&edge.sender)
                || !self.participants.contains(&edge.recipient)
            {
                return invalid("stage edge references an undeclared participant");
            }
            if !edge.types.iter().all(|t| allowed.contains(t)) {
                return invalid("edge type is outside the stage schedule");
            }
        }
        if self.completion.require_synthesis && !self.declares_synthesis() {
            return invalid("require_synthesis needs a declared synthesis output");
        }
        Ok(())
    }

    pub fn declares_synthesis(&self) -> bool {
        self.expected_outputs
            .iter()
            .any(|o| o.kind == MessageType::Synthesis)
    }

    pub fn expected_type(&self, role: AgentRole) -> Option<MessageType> {
        self.expected_outputs
            .iter()
            .find(|o| o.role == role)
            .map(|o| o.kind)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolRepeat {
    pub stages: Vec<String>,
    pub rounds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolDefinition {
    pub name: String,
    pub version: String,
    pub participants: Vec<ParticipantRequirement>,
    pub stages: Vec<StageDefinition>,
    /// `completion.require_synthesis`.
    pub require_synthesis: bool,
    pub repeat: Option<ProtocolRepeat>,
}

impl ProtocolDefinition {
    /// Every stage's invariants, then the protocol's own.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.is_empty() || self.version.is_empty() {
            return invalid("protocol name and version must be nonempty");
        }
        for stage in &self.stages {
            stage.validate()?;
        }
        let roles: Vec<AgentRole> = self.participants.iter().map(|p| p.role).collect();
        if roles.is_empty() || has_duplicates(&roles) {
            return invalid("protocol participants must be nonempty and unique");
        }
        let ids: Vec<&str> = self.stages.iter().map(|s| s.id.as_str()).collect();
        if ids.is_empty() || has_duplicates(&ids) {
            return invalid("protocol stages must be nonempty with unique IDs");
        }
        if let Some(repeat) = &self.repeat {
            if !(1..=100).contains(&repeat.rounds) || repeat.stages.iter().any(String::is_empty) {
                return invalid("repeat rounds must be between 1 and 100");
            }
            let block: Vec<&str> = repeat.stages.iter().map(String::as_str).collect();
            let Some(start) = block
                .first()
                .and_then(|first| ids.iter().position(|i| i == first))
            else {
                return invalid("repeat must name a nonempty contiguous stage block");
            };
            if ids.get(start..start + block.len()) != Some(block.as_slice()) {
                return invalid("repeat stages must be unique, contiguous, and in order");
            }
        }
        if self
            .stages
            .iter()
            .any(|s| !s.participants.iter().all(|r| roles.contains(r)))
        {
            return invalid("stage references an undeclared protocol participant");
        }
        if self.require_synthesis && !self.stages.iter().any(StageDefinition::declares_synthesis) {
            return invalid("require_synthesis needs a declared synthesis output");
        }
        Ok(())
    }

    pub fn stage(&self, id: &str) -> Option<&StageDefinition> {
        self.stages.iter().find(|s| s.id == id)
    }
}

/// `"<prefix><sha256 hex>"`.
pub fn digest(prefix: &str, content: &str) -> String {
    let hash = Sha256::digest(content.as_bytes());
    let mut out = String::with_capacity(prefix.len() + 64);
    out.push_str(prefix);
    for byte in hash {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Stage identity within one execution and scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageContext {
    pub protocol_name: String,
    pub protocol_version: String,
    pub execution_key: String,
    pub stage_id: String,
    pub occurrence_index: i64,
    pub room_id: Option<String>,
    pub task_id: Option<String>,
}

impl StageContext {
    pub fn canonical_bytes(&self) -> String {
        Json::Array(vec![
            Json::str("ratchet.stage.identity.v1"),
            Json::str(&self.protocol_name),
            Json::str(&self.protocol_version),
            Json::str(&self.execution_key),
            Json::str(&self.stage_id),
            Json::int(self.occurrence_index),
            Json::opt_str(self.room_id.as_deref()),
            Json::opt_str(self.task_id.as_deref()),
        ])
        .compact()
    }

    pub fn stage_key(&self) -> String {
        digest("stage:v1:", &self.canonical_bytes())
    }
}

pub fn stage_for_context<'a>(
    definition: &'a ProtocolDefinition,
    context: &StageContext,
) -> Result<&'a StageDefinition, ProtocolFactsError> {
    if (definition.name.as_str(), definition.version.as_str())
        != (
            context.protocol_name.as_str(),
            context.protocol_version.as_str(),
        )
    {
        return facts_error("context does not identify this protocol");
    }
    match definition.stage(&context.stage_id) {
        Some(stage) => Ok(stage),
        None => facts_error("context references an undeclared stage"),
    }
}

crate::vocab::string_enum! {
    RequestState { Missing = "missing", Pending = "pending", Failed = "failed", Succeeded = "succeeded" }
}

crate::vocab::string_enum! {
    EvaluationStatus { Continue = "continue", Complete = "complete", Blocked = "blocked" }
}

crate::vocab::string_enum! {
    EvaluationReason {
        OutputsComplete = "outputs_complete",
        Answered = "answered",
        AwaitingOutputs = "awaiting_outputs",
        SynthesisRequired = "synthesis_required",
        RequestFailed = "request_failed",
        BudgetExhausted = "budget_exhausted",
        StagesIncomplete = "stages_incomplete",
        ProtocolComplete = "protocol_complete",
    }
}

crate::vocab::string_enum! {
    BudgetScope { Aggregate = "aggregate", Stage = "stage" }
}

crate::vocab::string_enum! {
    BudgetDimension { Turn = "turn", Blocking = "blocking" }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetExhaustionFact {
    pub scope: BudgetScope,
    pub dimension: BudgetDimension,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageRequestFact {
    pub role: AgentRole,
    pub request_id: Option<String>,
    pub state: RequestState,
    pub reply_id: Option<String>,
    pub reply_type: Option<MessageType>,
}

impl StageRequestFact {
    pub fn new(
        role: AgentRole,
        request_id: Option<String>,
        state: RequestState,
    ) -> StageRequestFact {
        StageRequestFact {
            role,
            request_id,
            state,
            reply_id: None,
            reply_type: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageAnswerFact {
    pub seed_id: String,
    pub answering_reply_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageFacts {
    pub context: StageContext,
    pub stage_key: String,
    pub requests: Vec<StageRequestFact>,
    pub answers: Vec<StageAnswerFact>,
    pub budget_exhaustion: Option<BudgetExhaustionFact>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageEvaluation {
    pub context: StageContext,
    pub stage_key: String,
    pub status: EvaluationStatus,
    pub reason: EvaluationReason,
    pub supporting_message_ids: Vec<String>,
    pub synthesis_message_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolEvaluation {
    pub status: EvaluationStatus,
    pub reason: EvaluationReason,
    pub supporting_message_ids: Vec<String>,
    pub synthesis_message_ids: Vec<String>,
}

pub fn evaluate_stage(
    definition: &ProtocolDefinition,
    facts: &StageFacts,
) -> Result<StageEvaluation, ProtocolFactsError> {
    let stage = stage_for_context(definition, &facts.context)?;
    if facts.stage_key != facts.context.stage_key() {
        return facts_error("facts stage key does not match context");
    }
    let roles: Vec<AgentRole> = facts.requests.iter().map(|r| r.role).collect();
    if has_duplicates(&roles)
        || roles.len() != stage.participants.len()
        || !roles.iter().all(|r| stage.participants.contains(r))
    {
        return facts_error("facts must include exactly one request per expected role");
    }
    let request_ids: Vec<&String> = facts
        .requests
        .iter()
        .filter_map(|r| r.request_id.as_ref())
        .collect();
    let reply_ids: Vec<&String> = facts
        .requests
        .iter()
        .filter_map(|r| r.reply_id.as_ref())
        .collect();
    let seeds: Vec<&String> = facts.answers.iter().map(|a| &a.seed_id).collect();
    if has_duplicates(&request_ids) || has_duplicates(&reply_ids) || has_duplicates(&seeds) {
        return facts_error("duplicate request, reply, or clarification seed");
    }
    let qualifying: Vec<&StageRequestFact> = facts
        .requests
        .iter()
        .filter(|r| {
            r.state == RequestState::Succeeded && r.reply_type == stage.expected_type(r.role)
        })
        .collect();
    let synthesis: Vec<String> = qualifying
        .iter()
        .filter(|r| r.reply_type == Some(MessageType::Synthesis))
        .filter_map(|r| r.reply_id.clone())
        .collect();
    let mut support: Vec<String> = qualifying
        .iter()
        .filter_map(|r| r.reply_id.clone())
        .collect();
    let synthesis_ok = !stage.completion.require_synthesis || !synthesis.is_empty();
    let answered = stage.completion.early_stop_on_answered
        && !facts.answers.is_empty()
        && facts.answers.iter().all(|a| a.answering_reply_id.is_some());
    let (status, reason) = if qualifying.len() == stage.expected_outputs.len() && synthesis_ok {
        (
            EvaluationStatus::Complete,
            EvaluationReason::OutputsComplete,
        )
    } else if answered && synthesis_ok {
        support.extend(
            facts
                .answers
                .iter()
                .filter_map(|a| a.answering_reply_id.clone()),
        );
        (EvaluationStatus::Complete, EvaluationReason::Answered)
    } else if facts
        .requests
        .iter()
        .any(|r| r.state == RequestState::Failed)
    {
        (EvaluationStatus::Blocked, EvaluationReason::RequestFailed)
    } else if facts.budget_exhaustion.is_some() {
        (EvaluationStatus::Blocked, EvaluationReason::BudgetExhausted)
    } else if synthesis_ok {
        (
            EvaluationStatus::Continue,
            EvaluationReason::AwaitingOutputs,
        )
    } else {
        (
            EvaluationStatus::Continue,
            EvaluationReason::SynthesisRequired,
        )
    };
    Ok(StageEvaluation {
        context: facts.context.clone(),
        stage_key: facts.stage_key.clone(),
        status,
        reason,
        supporting_message_ids: support,
        synthesis_message_ids: synthesis,
    })
}

/// Expand the one finite repeat block; occurrence indexes stay stage-local.
pub fn protocol_schedule(definition: &ProtocolDefinition) -> Vec<(&StageDefinition, i64)> {
    let mut schedule = Vec::new();
    for stage in &definition.stages {
        match &definition.repeat {
            Some(repeat) if repeat.stages.contains(&stage.id) => {
                if repeat.stages.first() == Some(&stage.id) {
                    let block: Vec<&StageDefinition> = definition
                        .stages
                        .iter()
                        .filter(|s| repeat.stages.contains(&s.id))
                        .collect();
                    for index in 0..repeat.rounds {
                        schedule.extend(block.iter().map(|s| (*s, index)));
                    }
                }
            }
            _ => schedule.push((stage, 0)),
        }
    }
    schedule
}

pub fn evaluate_protocol(
    definition: &ProtocolDefinition,
    stage_results: &[StageEvaluation],
) -> Result<ProtocolEvaluation, ProtocolFactsError> {
    let schedule = protocol_schedule(definition);
    if stage_results.len() > schedule.len() {
        return facts_error("too many stage results");
    }
    let mut execution: Option<(&str, Option<&str>, Option<&str>)> = None;
    for ((stage, occurrence), result) in schedule.iter().zip(stage_results) {
        let resolved = stage_for_context(definition, &result.context)?;
        if resolved.id != stage.id || result.stage_key != result.context.stage_key() {
            return facts_error("stage results are out of order or have an invalid key");
        }
        if result.context.occurrence_index != *occurrence {
            return facts_error("stage occurrence is out of order");
        }
        let identity = (
            result.context.execution_key.as_str(),
            result.context.room_id.as_deref(),
            result.context.task_id.as_deref(),
        );
        if execution.is_some_and(|e| e != identity) {
            return facts_error("stage results belong to different executions/scopes");
        }
        execution = Some(identity);
        if !result.synthesis_message_ids.is_empty() && !stage.declares_synthesis() {
            return facts_error("synthesis evidence belongs to a non-synthesis stage");
        }
    }
    let support: Vec<String> = stage_results
        .iter()
        .flat_map(|r| r.supporting_message_ids.iter().cloned())
        .collect();
    let synthesis: Vec<String> = stage_results
        .iter()
        .flat_map(|r| r.synthesis_message_ids.iter().cloned())
        .collect();
    let (status, reason) = if stage_results
        .iter()
        .any(|r| r.status == EvaluationStatus::Blocked)
    {
        (
            EvaluationStatus::Blocked,
            EvaluationReason::StagesIncomplete,
        )
    } else if stage_results.len() != schedule.len()
        || stage_results
            .iter()
            .any(|r| r.status != EvaluationStatus::Complete)
    {
        (
            EvaluationStatus::Continue,
            EvaluationReason::StagesIncomplete,
        )
    } else if definition.require_synthesis && synthesis.is_empty() {
        (
            EvaluationStatus::Continue,
            EvaluationReason::SynthesisRequired,
        )
    } else {
        (
            EvaluationStatus::Complete,
            EvaluationReason::ProtocolComplete,
        )
    };
    Ok(ProtocolEvaluation {
        status,
        reason,
        supporting_message_ids: support,
        synthesis_message_ids: synthesis,
    })
}

// ---------------------------------------------------------------------------
// Frozen v1 array encodings. Changing a position requires a new version.
// ---------------------------------------------------------------------------

fn strs<T>(items: &[T], name: impl Fn(&T) -> &str) -> Json {
    Json::Array(items.iter().map(|i| Json::str(name(i))).collect())
}

pub fn definition_json(definition: &ProtocolDefinition) -> Json {
    let participants = definition
        .participants
        .iter()
        .map(|p| {
            Json::Array(vec![
                Json::str(p.role.as_str()),
                strs(&p.required_capabilities, |c| c.as_str()),
            ])
        })
        .collect();
    let stages = definition
        .stages
        .iter()
        .map(|s| {
            Json::Array(vec![
                Json::str(&s.id),
                strs(&s.participants, |r| r.as_str()),
                Json::Array(
                    s.edges
                        .iter()
                        .map(|e| {
                            Json::Array(vec![
                                Json::str(e.sender.as_str()),
                                Json::str(e.recipient.as_str()),
                                strs(&e.types, |t| t.as_str()),
                                Json::Bool(e.blocking_allowed),
                            ])
                        })
                        .collect(),
                ),
                strs(&s.allowed_message_types, |t| t.as_str()),
                Json::Array(vec![
                    Json::int(s.budgets.max_agent_turns),
                    Json::int(s.budgets.max_blocking_messages),
                ]),
                Json::Array(
                    s.expected_outputs
                        .iter()
                        .map(|o| {
                            Json::Array(vec![
                                Json::str(o.role.as_str()),
                                Json::str(o.kind.as_str()),
                            ])
                        })
                        .collect(),
                ),
                Json::Array(vec![
                    Json::Bool(s.completion.require_synthesis),
                    Json::Bool(s.completion.early_stop_on_answered),
                ]),
            ])
        })
        .collect();
    Json::Array(vec![
        Json::str("ratchet.protocol.definition.v1"),
        Json::str(&definition.name),
        Json::str(&definition.version),
        Json::Array(participants),
        Json::Array(stages),
        Json::Array(vec![Json::Bool(definition.require_synthesis)]),
        definition.repeat.as_ref().map_or(Json::Null, |r| {
            Json::Array(vec![strs(&r.stages, String::as_str), Json::int(r.rounds)])
        }),
    ])
}

pub fn definition_bytes(definition: &ProtocolDefinition) -> String {
    definition_json(definition).compact()
}

pub fn definition_digest(definition: &ProtocolDefinition) -> String {
    digest("protocol-definition:v1:", &definition_bytes(definition))
}

fn items(value: &Json) -> Result<&[Json], String> {
    match value {
        Json::Array(items) => Ok(items),
        _ => invalid("expected an array"),
    }
}

fn exactly<const N: usize>(value: &Json) -> Result<&[Json; N], String> {
    items(value)?
        .try_into()
        .map_err(|_| "wrong arity".to_owned())
}

fn text(value: &Json) -> Result<String, String> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "expected a string".to_owned())
}

fn strict_int(value: &Json) -> Result<i64, String> {
    match value {
        Json::Int(digits) => digits
            .parse()
            .map_err(|_| "integer out of range".to_owned()),
        _ => invalid("expected an integer"),
    }
}

fn strict_bool(value: &Json) -> Result<bool, String> {
    match value {
        Json::Bool(b) => Ok(*b),
        _ => invalid("expected a boolean"),
    }
}

fn parsed<T>(value: &Json, parse: fn(&str) -> Option<T>) -> Result<T, String> {
    value
        .as_str()
        .and_then(parse)
        .ok_or_else(|| "unknown enum value".to_owned())
}

fn list<T>(value: &Json, each: impl Fn(&Json) -> Result<T, String>) -> Result<Vec<T>, String> {
    items(value)?.iter().map(each).collect()
}

fn decode(snapshot: &str) -> Result<ProtocolDefinition, String> {
    let root = parse_strict(snapshot, 64).map_err(|_| "malformed snapshot".to_owned())?;
    let [
        version,
        name,
        revision,
        participants,
        stages,
        completion,
        repeat,
    ] = exactly::<7>(&root)?;
    if version.as_str() != Some("ratchet.protocol.definition.v1") {
        return invalid("unsupported definition encoding");
    }
    let participants = list(participants, |p| {
        let [role, caps] = exactly::<2>(p)?;
        Ok(ParticipantRequirement {
            role: parsed(role, AgentRole::parse)?,
            required_capabilities: list(caps, |c| parsed(c, RunnerCapability::parse))?,
        })
    })?;
    let stages = list(stages, |s| {
        let [id, roles, edges, types, budgets, outputs, done] = exactly::<7>(s)?;
        let [turns, blocking] = exactly::<2>(budgets)?;
        let [require, early] = exactly::<2>(done)?;
        Ok(StageDefinition {
            id: text(id)?,
            participants: list(roles, |r| parsed(r, AgentRole::parse))?,
            edges: list(edges, |e| {
                let [a, b, t, blk] = exactly::<4>(e)?;
                StageEdge::new(
                    parsed(a, AgentRole::parse)?,
                    parsed(b, AgentRole::parse)?,
                    list(t, |x| parsed(x, MessageType::parse))?,
                    strict_bool(blk)?,
                )
            })?,
            allowed_message_types: list(types, |t| parsed(t, MessageType::parse))?,
            budgets: StageBudgets::new(strict_int(turns)?, strict_int(blocking)?)?,
            expected_outputs: list(outputs, |o| {
                let [role, kind] = exactly::<2>(o)?;
                Ok(ExpectedOutput {
                    role: parsed(role, AgentRole::parse)?,
                    kind: parsed(kind, MessageType::parse)?,
                })
            })?,
            completion: StageCompletion {
                require_synthesis: strict_bool(require)?,
                early_stop_on_answered: strict_bool(early)?,
            },
        })
    })?;
    let [require_synthesis] = exactly::<1>(completion)?;
    let repeat = match repeat {
        Json::Null => None,
        other => {
            let [block, rounds] = exactly::<2>(other)?;
            Some(ProtocolRepeat {
                stages: list(block, text)?,
                rounds: strict_int(rounds)?,
            })
        }
    };
    let definition = ProtocolDefinition {
        name: text(name)?,
        version: text(revision)?,
        participants,
        stages,
        require_synthesis: strict_bool(require_synthesis)?,
        repeat,
    };
    definition.validate()?;
    Ok(definition)
}

/// Reject corruption, unsupported versions and noncanonical
/// representations of a pinned definition.
pub fn decode_definition(
    snapshot: &str,
    expected_digest: &str,
) -> Result<ProtocolDefinition, String> {
    let definition = decode(snapshot).map_err(|_| "invalid persisted protocol definition")?;
    if definition_bytes(&definition) != snapshot
        || definition_digest(&definition) != expected_digest
    {
        return invalid("invalid persisted protocol definition");
    }
    Ok(definition)
}

/// Explicit non-secret projection of one participant's effective delivery
/// configuration; capabilities encode as a sorted set.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticipantConfig {
    pub agent: String,
    pub backend: BackendType,
    pub adapter: String,
    pub model: Option<String>,
    pub endpoint: Option<String>,
    pub executable: Option<String>,
    pub timeout: Option<f64>,
    pub auth_probe: Option<bool>,
    pub capabilities: Vec<RunnerCapability>,
    pub grant: Option<String>,
    pub workspace_root: Option<String>,
}

impl ParticipantConfig {
    pub fn canonical_bytes(&self) -> String {
        let mut caps: Vec<&str> = self.capabilities.iter().map(|c| c.as_str()).collect();
        caps.sort_unstable();
        caps.dedup();
        Json::Array(vec![
            Json::str("ratchet.protocol.participant-config.v1"),
            Json::str(&self.agent),
            Json::str(self.backend.as_str()),
            Json::str(&self.adapter),
            Json::opt_str(self.model.as_deref()),
            Json::opt_str(self.endpoint.as_deref()),
            Json::opt_str(self.executable.as_deref()),
            self.timeout.map_or(Json::Null, Json::Float),
            self.auth_probe.map_or(Json::Null, Json::Bool),
            Json::Array(caps.into_iter().map(Json::str).collect()),
            Json::opt_str(self.grant.as_deref()),
            Json::opt_str(self.workspace_root.as_deref()),
        ])
        .compact()
    }

    pub fn fingerprint(&self) -> String {
        digest("participant-config:v1:", &self.canonical_bytes())
    }
}

pub fn request_id(execution_id: &str, stage_key: &str, role: AgentRole) -> String {
    digest(
        "protocol-request:v1:",
        &Json::Array(vec![
            Json::str("ratchet.protocol.request.v1"),
            Json::str(execution_id),
            Json::str(stage_key),
            Json::str(role.as_str()),
        ])
        .compact(),
    )
}

// ---------------------------------------------------------------------------
// Typed discussion observations; history never grants execution authority.
// ---------------------------------------------------------------------------

pub const OUTCOME_VERSION: &str = "ratchet.protocol.outcome.v1";

const STOP_REASONS: [&str; 6] = [
    "complete",
    "delivery_pending",
    "request_failed",
    "policy_refused",
    "budget_exhausted",
    "input_refused",
];

const REFUSAL_CODES: [&str; 5] = [
    "invalid_input",
    "configuration_drift",
    "policy_refused",
    "budget_exhausted",
    "request_failed",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtocolOutcome {
    pub execution_id: String,
    pub stop_reason: String,
    pub stage_key: Option<String>,
    pub stage: Option<String>,
    pub occurrence: Option<i64>,
    pub output_ids: Vec<String>,
    pub refusal_code: Option<String>,
    pub budget_scope: Option<BudgetScope>,
    pub budget_dimension: Option<BudgetDimension>,
    pub ledger_revision: String,
}

impl ProtocolOutcome {
    /// `model_dump(mode="json")` field order.
    pub fn to_json(&self) -> Json {
        Json::object(vec![
            ("version", Json::str(OUTCOME_VERSION)),
            ("execution_id", Json::str(&self.execution_id)),
            ("stop_reason", Json::str(&self.stop_reason)),
            ("stage_key", Json::opt_str(self.stage_key.as_deref())),
            ("stage", Json::opt_str(self.stage.as_deref())),
            ("occurrence", self.occurrence.map_or(Json::Null, Json::int)),
            (
                "output_ids",
                Json::Array(self.output_ids.iter().map(Json::str).collect()),
            ),
            ("refusal_code", Json::opt_str(self.refusal_code.as_deref())),
            (
                "budget_scope",
                Json::opt_str(self.budget_scope.map(BudgetScope::as_str)),
            ),
            (
                "budget_dimension",
                Json::opt_str(self.budget_dimension.map(BudgetDimension::as_str)),
            ),
            ("ledger_revision", Json::str(&self.ledger_revision)),
        ])
    }

    /// `model_validate_json`: frozen, `extra="forbid"`, literal fields.
    pub fn parse(content: &str) -> Result<ProtocolOutcome, String> {
        let value = parse_strict(content, 64).map_err(|_| "malformed outcome".to_owned())?;
        let Json::Object(pairs) = &value else {
            return invalid("outcome must be an object");
        };
        const FIELDS: [&str; 11] = [
            "version",
            "execution_id",
            "stop_reason",
            "stage_key",
            "stage",
            "occurrence",
            "output_ids",
            "refusal_code",
            "budget_scope",
            "budget_dimension",
            "ledger_revision",
        ];
        if pairs.iter().any(|(k, _)| !FIELDS.contains(&k.as_str())) {
            return invalid("extra outcome field");
        }
        let field = |name: &str| value.get(name);
        let opt_text = |name: &str| -> Result<Option<String>, String> {
            match field(name) {
                None | Some(Json::Null) => Ok(None),
                Some(Json::Str(s)) => Ok(Some(s.clone())),
                Some(_) => invalid("expected a string"),
            }
        };
        let required = |name: &str| -> Result<String, String> {
            match field(name) {
                Some(Json::Str(s)) => Ok(s.clone()),
                _ => invalid("missing required outcome field"),
            }
        };
        if let Some(version) = field("version")
            && version.as_str() != Some(OUTCOME_VERSION)
        {
            return invalid("unsupported outcome version");
        }
        let stop_reason = required("stop_reason")?;
        if !STOP_REASONS.contains(&stop_reason.as_str()) {
            return invalid("unknown stop reason");
        }
        let refusal_code = opt_text("refusal_code")?;
        if refusal_code
            .as_deref()
            .is_some_and(|c| !REFUSAL_CODES.contains(&c))
        {
            return invalid("unknown refusal code");
        }
        let occurrence = match field("occurrence") {
            None | Some(Json::Null) => None,
            Some(Json::Int(_)) => Some(strict_int(field("occurrence").unwrap_or(&Json::Null))?),
            Some(_) => return invalid("expected an integer"),
        };
        let output_ids = match field("output_ids") {
            None => Vec::new(),
            Some(ids) => list(ids, text)?,
        };
        let budget_scope = match opt_text("budget_scope")? {
            None => None,
            Some(s) => Some(BudgetScope::parse(&s).ok_or("unknown budget scope")?),
        };
        let budget_dimension = match opt_text("budget_dimension")? {
            None => None,
            Some(s) => Some(BudgetDimension::parse(&s).ok_or("unknown budget dimension")?),
        };
        Ok(ProtocolOutcome {
            execution_id: required("execution_id")?,
            stop_reason,
            stage_key: opt_text("stage_key")?,
            stage: opt_text("stage")?,
            occurrence,
            output_ids,
            refusal_code,
            budget_scope,
            budget_dimension,
            ledger_revision: required("ledger_revision")?,
        })
    }

    pub fn needs_human(&self) -> bool {
        !matches!(self.stop_reason.as_str(), "complete" | "delivery_pending")
    }

    pub fn next_action(&self) -> String {
        match self.stop_reason.as_str() {
            "complete" => {
                "Review the synthesis and outputs; protocol completion is not task approval."
                    .to_owned()
            }
            "delivery_pending" => format!(
                "Inspect delivery progress, then run ratchet discuss --resume {}.",
                self.execution_id
            ),
            _ if self.refusal_code.as_deref() == Some("configuration_drift") => {
                "Restore the pinned participant configuration, then resume; or start a new discussion."
                    .to_owned()
            }
            "budget_exhausted" if self.budget_scope == Some(BudgetScope::Stage) => {
                "Review partial outputs. A changed stage budget requires a new discussion."
                    .to_owned()
            }
            "budget_exhausted" => "Review partial outputs and explicitly adjust communication.budgets if appropriate, then resume. Ratchet never increases the allowance automatically.".to_owned(),
            "policy_refused" => "Review communication policy; restore permitted settings before resume, or start anew.".to_owned(),
            "request_failed" => "Inspect the failed run and correct its cause, then start a new discussion; no retries.".to_owned(),
            _ => "Check role bindings and pinned inputs or ledger integrity. Restore valid settings before resume; changed protocol inputs require a new discussion.".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(id: &str, kind: MessageType) -> StageDefinition {
        StageDefinition {
            id: id.to_owned(),
            participants: vec![AgentRole::Architect],
            edges: Vec::new(),
            allowed_message_types: vec![MessageType::Note, kind],
            budgets: StageBudgets::new(1, 0).expect("budgets"),
            expected_outputs: vec![ExpectedOutput {
                role: AgentRole::Architect,
                kind,
            }],
            completion: StageCompletion::default(),
        }
    }

    fn definition() -> ProtocolDefinition {
        ProtocolDefinition {
            name: "p".to_owned(),
            version: "1".to_owned(),
            participants: vec![ParticipantRequirement {
                role: AgentRole::Architect,
                required_capabilities: Vec::new(),
            }],
            stages: vec![
                stage("a", MessageType::Opinion),
                stage("b", MessageType::Challenge),
                stage("c", MessageType::Synthesis),
            ],
            require_synthesis: true,
            repeat: Some(ProtocolRepeat {
                stages: vec!["b".to_owned()],
                rounds: 2,
            }),
        }
    }

    #[test]
    fn schedule_expands_the_repeat_block_and_round_trips() {
        let d = definition();
        d.validate().expect("valid");
        let schedule: Vec<(&str, i64)> = protocol_schedule(&d)
            .into_iter()
            .map(|(s, i)| (s.id.as_str(), i))
            .collect();
        assert_eq!(schedule, [("a", 0), ("b", 0), ("b", 1), ("c", 0)]);
        let snapshot = definition_bytes(&d);
        assert_eq!(
            decode_definition(&snapshot, &definition_digest(&d)).expect("decode"),
            d
        );
        assert!(decode_definition(&snapshot.replace(",", ", "), &definition_digest(&d)).is_err());
    }

    #[test]
    fn invalid_repeat_blocks_are_refused() {
        let mut d = definition();
        d.repeat = Some(ProtocolRepeat {
            stages: vec!["c".to_owned(), "b".to_owned()],
            rounds: 1,
        });
        assert!(d.validate().is_err());
    }
}
