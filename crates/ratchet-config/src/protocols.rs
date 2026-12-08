//! Explicit-path, strict standalone protocol YAML loading (reference
//! `ratchet/context/protocols.py`): duplicate keys are refused, and the
//! document is validated like the reference's pydantic dataclasses —
//! `extra="forbid"`, strict strings/ints/bools, enum values by name.
//!
//! The bundled three-round debate ships inside the binary.

use std::path::Path;

use ratchet_domain::protocol::{
    ExpectedOutput, ParticipantRequirement, ProtocolDefinition, ProtocolRepeat, StageBudgets,
    StageCompletion, StageDefinition, StageEdge,
};
use ratchet_domain::vocab::{AgentRole, MessageType, RunnerCapability};

use crate::yaml::{self, Value};

/// The packaged default protocol (`protocols/debate.yaml`).
pub const BUNDLED_DEBATE: &str = include_str!("../../../protocols/debate.yaml");

/// Invalid protocol file (reference `ProtocolLoadError`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ProtocolLoadError(pub String);

pub fn load_protocol(path: &Path) -> Result<ProtocolDefinition, ProtocolLoadError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| ProtocolLoadError(format!("{}: {e}", path.display())))?;
    parse_protocol(&text).map_err(|e| ProtocolLoadError(format!("{}: {e}", path.display())))
}

pub fn bundled_debate() -> ProtocolDefinition {
    parse_protocol(BUNDLED_DEBATE).expect("the bundled debate protocol is valid")
}

pub fn parse_protocol(text: &str) -> Result<ProtocolDefinition, String> {
    let value = yaml::load_unique(text).map_err(|e| e.0)?;
    let definition = definition(&value)?;
    definition.validate()?;
    Ok(definition)
}

/// A dataclass input: a mapping with string keys and no unknown fields.
struct Fields<'a> {
    entries: &'a [(Value, Value)],
}

impl<'a> Fields<'a> {
    fn of(value: &'a Value, known: &[&str]) -> Result<Fields<'a>, String> {
        let Value::Map(entries) = value else {
            return Err("expected a mapping".to_owned());
        };
        for (key, _) in entries {
            match key {
                Value::Str(k) if known.contains(&k.as_str()) => {}
                other => return Err(format!("unexpected field {}", other.key_text())),
            }
        }
        Ok(Fields { entries })
    }

    fn get(&self, name: &str) -> Option<&'a Value> {
        self.entries
            .iter()
            .find(|(k, _)| matches!(k, Value::Str(s) if s == name))
            .map(|(_, v)| v)
    }

    fn required(&self, name: &str) -> Result<&'a Value, String> {
        self.get(name)
            .ok_or_else(|| format!("{name}: field required"))
    }
}

fn name(value: &Value) -> Result<String, String> {
    match value {
        Value::Str(s) if !s.is_empty() => Ok(s.clone()),
        _ => Err("expected a nonempty string".to_owned()),
    }
}

fn strict_int(value: &Value) -> Result<i64, String> {
    match value {
        Value::Int(i) => i64::try_from(*i).map_err(|_| "integer out of range".to_owned()),
        _ => Err("expected an integer".to_owned()),
    }
}

fn strict_bool(value: &Value) -> Result<bool, String> {
    match value {
        Value::Bool(b) => Ok(*b),
        _ => Err("expected a boolean".to_owned()),
    }
}

fn opt_bool(fields: &Fields<'_>, key: &str) -> Result<bool, String> {
    fields.get(key).map_or(Ok(false), strict_bool)
}

fn enum_value<T>(value: &Value, parse: fn(&str) -> Option<T>) -> Result<T, String> {
    match value {
        Value::Str(s) => parse(s).ok_or_else(|| format!("invalid enum value '{s}'")),
        _ => Err("expected an enum value".to_owned()),
    }
}

fn seq<T>(value: &Value, each: impl Fn(&Value) -> Result<T, String>) -> Result<Vec<T>, String> {
    match value {
        Value::Seq(items) => items.iter().map(each).collect(),
        _ => Err("expected a sequence".to_owned()),
    }
}

fn role(value: &Value) -> Result<AgentRole, String> {
    enum_value(value, AgentRole::parse)
}

fn message_type(value: &Value) -> Result<MessageType, String> {
    enum_value(value, MessageType::parse)
}

fn edge(value: &Value) -> Result<StageEdge, String> {
    let f = Fields::of(value, &["sender", "recipient", "types", "blocking_allowed"])?;
    StageEdge::new(
        role(f.required("sender")?)?,
        role(f.required("recipient")?)?,
        seq(f.required("types")?, message_type)?,
        opt_bool(&f, "blocking_allowed")?,
    )
}

fn stage(value: &Value) -> Result<StageDefinition, String> {
    let f = Fields::of(
        value,
        &[
            "id",
            "participants",
            "edges",
            "allowed_message_types",
            "budgets",
            "expected_outputs",
            "completion",
        ],
    )?;
    let budgets = Fields::of(
        f.required("budgets")?,
        &["max_agent_turns", "max_blocking_messages"],
    )?;
    let completion = match f.get("completion") {
        None => StageCompletion::default(),
        Some(value) => {
            let c = Fields::of(value, &["require_synthesis", "early_stop_on_answered"])?;
            StageCompletion {
                require_synthesis: opt_bool(&c, "require_synthesis")?,
                early_stop_on_answered: opt_bool(&c, "early_stop_on_answered")?,
            }
        }
    };
    let stage = StageDefinition {
        id: name(f.required("id")?)?,
        participants: seq(f.required("participants")?, role)?,
        edges: seq(f.required("edges")?, edge)?,
        allowed_message_types: seq(f.required("allowed_message_types")?, message_type)?,
        budgets: StageBudgets::new(
            strict_int(budgets.required("max_agent_turns")?)?,
            strict_int(budgets.required("max_blocking_messages")?)?,
        )?,
        expected_outputs: seq(f.required("expected_outputs")?, |o| {
            let o = Fields::of(o, &["role", "type"])?;
            Ok(ExpectedOutput {
                role: role(o.required("role")?)?,
                kind: message_type(o.required("type")?)?,
            })
        })?,
        completion,
    };
    stage.validate()?;
    Ok(stage)
}

fn definition(value: &Value) -> Result<ProtocolDefinition, String> {
    let f = Fields::of(
        value,
        &[
            "name",
            "version",
            "participants",
            "stages",
            "completion",
            "repeat",
        ],
    )?;
    let participants = seq(f.required("participants")?, |p| {
        let p = Fields::of(p, &["role", "required_capabilities"])?;
        Ok(ParticipantRequirement {
            role: role(p.required("role")?)?,
            required_capabilities: match p.get("required_capabilities") {
                None => Vec::new(),
                Some(caps) => seq(caps, |c| enum_value(c, RunnerCapability::parse))?,
            },
        })
    })?;
    let require_synthesis = match f.get("completion") {
        None => false,
        Some(value) => opt_bool(
            &Fields::of(value, &["require_synthesis"])?,
            "require_synthesis",
        )?,
    };
    let repeat = match f.get("repeat") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let r = Fields::of(value, &["stages", "rounds"])?;
            let rounds = strict_int(r.required("rounds")?)?;
            if !(1..=100).contains(&rounds) {
                return Err("rounds must be between 1 and 100".to_owned());
            }
            Some(ProtocolRepeat {
                stages: seq(r.required("stages")?, name)?,
                rounds,
            })
        }
    };
    Ok(ProtocolDefinition {
        name: name(f.required("name")?)?,
        version: name(f.required("version")?)?,
        participants,
        stages: seq(f.required("stages")?, stage)?,
        require_synthesis,
        repeat,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_debate_has_a_22_turn_schedule() {
        let debate = bundled_debate();
        let turns: usize = ratchet_domain::protocol::protocol_schedule(&debate)
            .iter()
            .map(|(stage, _)| stage.participants.len())
            .sum();
        assert_eq!(turns, 22);
    }

    #[test]
    fn strictness() {
        let ok = BUNDLED_DEBATE;
        assert!(parse_protocol(&ok.replacen("version: \"1\"", "version: 1", 1)).is_err());
        assert!(parse_protocol(&ok.replacen("name: debate", "name: debate\nname: x", 1)).is_err());
        assert!(parse_protocol(&format!("{ok}extra: 1\n")).is_err());
        assert!(parse_protocol(&ok.replacen("rounds: 3", "rounds: true", 1)).is_err());
    }
}
