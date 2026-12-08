//! Runner adapter profiles. Product names live only here (App. C.1).

pub mod antigravity_cli;
pub mod claude_code;
pub mod codex_cli;

use serde_json::Value;

/// A sane token count: a non-negative JSON integer (never a bool/float).
pub(crate) fn positive_int(value: Option<&Value>) -> Option<i64> {
    match value {
        Some(Value::Number(n)) if n.is_i64() || n.is_u64() => n.as_i64().filter(|v| *v >= 0),
        _ => None,
    }
}

/// A canonical 8-4-4-4-12 hex UUID string, else `None`.
pub(crate) fn uuid_or_none(value: Option<&Value>) -> Option<String> {
    let Some(Value::String(text)) = value else {
        return None;
    };
    let parts: Vec<&str> = text.split('-').collect();
    let widths = [8, 4, 4, 4, 12];
    let valid = parts.len() == widths.len()
        && parts.iter().zip(widths).all(|(part, width)| {
            part.len() == width && part.chars().all(|c| c.is_ascii_hexdigit())
        });
    valid.then(|| text.clone())
}

/// Decode a single-JSON-object envelope (`json.loads(stdout.strip() or "{}")`).
pub(crate) fn decode_envelope(
    name: &str,
    stdout: &str,
) -> Result<serde_json::Map<String, Value>, ratchet_domain::agent::AgentError> {
    let trimmed = stdout.trim();
    let text = if trimmed.is_empty() { "{}" } else { trimmed };
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(crate::runtime::error(
            ratchet_domain::agent::AgentErrorKind::Output,
            format!("{name}: result envelope could not be decoded"),
        )),
    }
}
