//! Stage-signal detection (reference `relay/core/stage_signals.py::
//! parse_stage_signal`, P6.4). A build run may end its whole output with one
//! strict `relay.stage_signal.v1` object instead of its normal output.
//!
//! Only detection lives here; routing signals through the conversation bus
//! arrives with slice R4.

use crate::json::{Json, JsonError, parse_strict};

pub const SIGNAL_SCHEMA: &str = "relay.stage_signal.v1";
const SIGNAL_SCHEMA_PREFIX: &str = "relay.stage_signal.";
const MAX_SIGNAL_CHARS: usize = 20_000;
const MAX_SIGNAL_DEPTH: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageSignal {
    pub kind: String,
    pub to_role: String,
    pub body: String,
    pub references: Vec<String>,
}

/// `Ok(None)`: ordinary output. `Ok(Some)`: a valid signal. `Err(code)`:
/// output that *intends* to be a signal but fails strict validation.
pub fn parse_stage_signal(text: &str) -> Result<Option<StageSignal>, &'static str> {
    let stripped = text.trim();
    if stripped.is_empty() {
        return Ok(None);
    }
    let intended = stripped.contains(SIGNAL_SCHEMA_PREFIX);
    if stripped.chars().count() > MAX_SIGNAL_CHARS {
        return if intended { Err("oversized") } else { Ok(None) };
    }
    let value = match parse_strict(stripped, MAX_SIGNAL_DEPTH) {
        Ok(value) => value,
        Err(err) if intended => {
            return Err(match err {
                JsonError::DuplicateKey => "duplicate_key",
                JsonError::NonFinite => "nonfinite_json",
                JsonError::TooDeep => "json_too_deep",
                JsonError::Malformed => "malformed",
            });
        }
        Err(_) => return Ok(None),
    };
    if !matches!(value, Json::Object(_)) {
        return if intended { Err("malformed") } else { Ok(None) };
    }
    let Some(version) = value.get("schema_version").and_then(Json::as_str) else {
        return Ok(None);
    };
    if !version.starts_with(SIGNAL_SCHEMA_PREFIX) {
        return Ok(None);
    }
    if version != SIGNAL_SCHEMA {
        return Err("bad_schema_version");
    }
    validate(&value).map(Some).ok_or("invalid_signal")
}

fn validate(value: &Json) -> Option<StageSignal> {
    let Json::Object(pairs) = value else {
        return None;
    };
    let allowed = ["schema_version", "kind", "to_role", "body", "references"];
    if !pairs.iter().all(|(k, _)| allowed.contains(&k.as_str())) {
        return None;
    }
    let kind = value.get("kind")?.as_str()?;
    if !["clarification_request", "challenge", "proposal", "note"].contains(&kind) {
        return None;
    }
    let to_role = value.get("to_role")?.as_str()?;
    let body = value.get("body")?.as_str()?;
    if to_role.trim().is_empty() || body.trim().is_empty() || body.chars().count() > 4_000 {
        return None;
    }
    let references = match value.get("references") {
        None => Vec::new(),
        Some(Json::Array(items)) if items.len() <= 16 => items
            .iter()
            .map(|i| i.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?,
        Some(_) => return None,
    };
    Some(StageSignal {
        kind: kind.to_owned(),
        to_role: to_role.to_owned(),
        body: body.to_owned(),
        references,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection() {
        assert_eq!(parse_stage_signal("plain prose"), Ok(None));
        assert_eq!(
            parse_stage_signal(r#"{"schema_version":"relay.review.v1"}"#),
            Ok(None)
        );
        assert_eq!(
            parse_stage_signal("see relay.stage_signal.v1 please"),
            Err("malformed")
        );
        assert_eq!(
            parse_stage_signal(r#"{"schema_version":"relay.stage_signal.v2"}"#),
            Err("bad_schema_version")
        );
        assert!(matches!(
            parse_stage_signal(
                r#"{"schema_version":"relay.stage_signal.v1","kind":"note","to_role":"planner","body":"hi"}"#
            ),
            Ok(Some(_))
        ));
    }
}
