//! Request validation as the reference's FastAPI app performs it: the body
//! read per its content type, the pydantic input models checked field by
//! field in declaration order, and the `last_sequence` query parameter. A
//! failure carries FastAPI's exact `detail` items.

use ratchet_domain::json::Json;
use ratchet_domain::pytext;
use ratchet_domain::vocab::{AgentRole, MessageType};

use crate::pyjson::{self, BodyError};

/// Why a request was rejected before reaching its operation.
#[derive(Debug, Clone)]
pub enum Rejection {
    /// 422 with these `detail` items.
    Invalid(Vec<Json>),
    /// 400 "There was an error parsing the body".
    Unparsable,
    /// The reference fails with an unhandled exception (HTTP 500).
    Internal,
}

/// A pydantic input field's type.
#[derive(Debug, Clone, Copy)]
pub enum Field {
    /// `str`, required.
    Str,
    /// `str | None = None`.
    OptStr,
    /// `MessageType = MessageType.NOTE`.
    MessageType,
    /// `AgentRole = AgentRole.RESEARCHER` (native-only endpoints).
    Role,
    /// `bool = False`, strict (native-only endpoints); `"true"`/`"false"`.
    Bool,
}

fn error(kind: &str, loc: Vec<Json>, msg: &str, input: Json, ctx: Option<Json>) -> Json {
    let mut pairs = vec![
        ("type", Json::str(kind)),
        ("loc", Json::Array(loc)),
        ("msg", Json::str(msg)),
        ("input", input),
    ];
    if let Some(ctx) = ctx {
        pairs.push(("ctx", ctx));
    }
    Json::object(pairs)
}

/// FastAPI treats a body as JSON for `application/json` and
/// `application/*+json` only.
fn is_json(content_type: Option<&str>) -> bool {
    let Some(value) = content_type else {
        return false;
    };
    let media = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match media.split_once('/') {
        Some(("application", subtype)) => subtype == "json" || subtype.ends_with("+json"),
        _ => false,
    }
}

/// The body value the model sees: `None` when the body is empty.
pub fn body(content_type: Option<&str>, bytes: &[u8]) -> Result<Option<Json>, Rejection> {
    if bytes.is_empty() {
        return Ok(None);
    }
    if !is_json(content_type) {
        // Raw bytes reach pydantic; the error echo decodes them.
        return match std::str::from_utf8(bytes) {
            Ok(text) => Ok(Some(Json::str(text))),
            Err(_) => Err(Rejection::Internal),
        };
    }
    match pyjson::loads(bytes) {
        Ok(Json::Null) => Ok(None),
        Ok(value) => Ok(Some(value)),
        Err(BodyError::Syntax(err)) => Err(Rejection::Invalid(vec![error(
            "json_invalid",
            vec![Json::str("body"), Json::int(err.position as i64)],
            "JSON decode error",
            Json::Object(Vec::new()),
            Some(Json::object(vec![("error", Json::str(err.message))])),
        )])),
        Err(BodyError::Encoding) => Err(Rejection::Unparsable),
        Err(BodyError::Surrogate) => Err(Rejection::Internal),
    }
}

fn message_types() -> String {
    let names: Vec<String> = MessageType::ALL
        .iter()
        .map(|t| format!("'{}'", t.as_str()))
        .collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => names.join(""),
    }
}

/// Validate `body` against a model's `fields`; the validated value of each
/// field in order (`None` for an absent optional).
pub fn model(
    body: Option<&Json>,
    fields: &[(&str, Field)],
) -> Result<Vec<Option<String>>, Rejection> {
    let pairs = match body {
        None => {
            return Err(Rejection::Invalid(vec![error(
                "missing",
                vec![Json::str("body")],
                "Field required",
                Json::Null,
                None,
            )]));
        }
        Some(Json::Object(pairs)) => pairs,
        Some(other) => {
            return Err(Rejection::Invalid(vec![error(
                "model_attributes_type",
                vec![Json::str("body")],
                "Input should be a valid dictionary or object to extract fields from",
                other.clone(),
                None,
            )]));
        }
    };
    let whole = body.cloned().unwrap_or(Json::Null);
    let mut values = Vec::new();
    let mut errors = Vec::new();
    for (name, field) in fields {
        let loc = || vec![Json::str("body"), Json::str(*name)];
        let value = pairs.iter().find(|(k, _)| k == name).map(|(_, v)| v);
        match (field, value) {
            (Field::Str, None) => {
                errors.push(error(
                    "missing",
                    loc(),
                    "Field required",
                    whole.clone(),
                    None,
                ));
            }
            (Field::OptStr, None | Some(Json::Null)) => values.push(None),
            (Field::MessageType, None) => values.push(Some(MessageType::Note.as_str().to_owned())),
            (Field::Role, None) => values.push(Some(AgentRole::Researcher.as_str().to_owned())),
            (Field::Role, Some(Json::Str(text))) if AgentRole::parse(text).is_some() => {
                values.push(Some(text.clone()));
            }
            (Field::Role, Some(other)) => {
                let expected = AgentRole::ALL
                    .iter()
                    .map(|r| format!("'{}'", r.as_str()))
                    .collect::<Vec<_>>()
                    .join(", ");
                errors.push(error(
                    "enum",
                    loc(),
                    &format!("Input should be one of {expected}"),
                    other.clone(),
                    None,
                ));
            }
            (Field::Bool, None) => values.push(Some("false".to_owned())),
            (Field::Bool, Some(Json::Bool(flag))) => values.push(Some(flag.to_string())),
            (Field::Bool, Some(other)) => errors.push(error(
                "bool_type",
                loc(),
                "Input should be a valid boolean",
                other.clone(),
                None,
            )),
            (Field::Str | Field::OptStr, Some(Json::Str(text))) => values.push(Some(text.clone())),
            (Field::Str | Field::OptStr, Some(other)) => errors.push(error(
                "string_type",
                loc(),
                "Input should be a valid string",
                other.clone(),
                None,
            )),
            (Field::MessageType, Some(Json::Str(text))) if MessageType::parse(text).is_some() => {
                values.push(Some(text.clone()));
            }
            (Field::MessageType, Some(other)) => {
                let expected = message_types();
                errors.push(error(
                    "enum",
                    loc(),
                    &format!("Input should be {expected}"),
                    other.clone(),
                    Some(Json::object(vec![("expected", Json::str(expected))])),
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(values)
    } else {
        Err(Rejection::Invalid(errors))
    }
}

/// The last value of `name` in a query string, `+` and `%XX` decoded
/// (Starlette's `QueryParams.get`).
pub fn query_param(query: Option<&str>, name: &str) -> Option<String> {
    query?.split('&').rev().find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (percent_decode(key) == name).then(|| percent_decode(value))
    })
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = |b: u8| char::from(b).to_digit(16);
                if let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                    out.push(u8::try_from(high * 16 + low).unwrap_or_default());
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Digits with single underscores between them, after an optional sign
/// (Python `int()` and pydantic's integer strings).
fn integer(text: &str) -> Option<i128> {
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    if unsigned.is_empty()
        || unsigned.starts_with('_')
        || unsigned.ends_with('_')
        || unsigned.contains("__")
        || !unsigned.chars().all(|c| c.is_ascii_digit() || c == '_')
    {
        return None;
    }
    let digits: String = unsigned.chars().filter(|c| *c != '_').collect();
    let value: i128 = digits.parse().ok()?;
    Some(if text.starts_with('-') { -value } else { value })
}

/// The `/history` `limit` query parameter (native-only): a positive
/// integer, default 10.
pub fn history_limit(query: Option<&str>) -> Result<usize, Rejection> {
    let Some(raw) = query_param(query, "limit") else {
        return Ok(10);
    };
    match integer(pytext::strip(&raw)).and_then(|n| usize::try_from(n).ok()) {
        Some(limit) if limit > 0 => Ok(limit),
        _ => Err(Rejection::Invalid(vec![error(
            "greater_than_equal",
            vec![Json::str("query"), Json::str("limit")],
            "Input should be a positive integer",
            Json::str(raw),
            None,
        )])),
    }
}

/// The `/events` `last_sequence` query parameter: pydantic's lax `int`
/// with `ge=0`, default 0.
pub fn last_sequence(query: Option<&str>) -> Result<i64, Rejection> {
    let Some(raw) = query_param(query, "last_sequence") else {
        return Ok(0);
    };
    let loc = || vec![Json::str("query"), Json::str("last_sequence")];
    let text = pytext::strip(&raw);
    // Pydantic also takes a decimal string whose fraction is all zeros.
    let whole = match text.split_once('.') {
        Some((head, tail)) if tail.chars().all(|c| c == '0') => head,
        _ => text,
    };
    let Some(value) = integer(whole) else {
        let fractional = text.parse::<f64>().is_ok_and(f64::is_finite);
        return Err(Rejection::Invalid(vec![if fractional {
            error(
                "int_from_float",
                loc(),
                "Input should be a valid integer, got a number with a fractional part",
                Json::str(raw),
                None,
            )
        } else {
            error(
                "int_parsing",
                loc(),
                "Input should be a valid integer, unable to parse string as an integer",
                Json::str(raw),
                None,
            )
        }]));
    };
    if value < 0 {
        return Err(Rejection::Invalid(vec![error(
            "greater_than_equal",
            loc(),
            "Input should be greater than or equal to 0",
            Json::str(raw),
            Some(Json::object(vec![("ge", Json::int(0))])),
        )]));
    }
    // SQLite integers stop at i64; the reference fails past it.
    i64::try_from(value).map_err(|_| Rejection::Internal)
}

/// The WebSocket's `last_sequence` (Python `int()`; default 0), or `None`
/// when the reference closes the handshake.
pub fn stream_start(query: Option<&str>) -> Option<i64> {
    let raw = query_param(query, "last_sequence").unwrap_or_else(|| "0".to_owned());
    let value = integer(pytext::strip(&raw))?;
    if value < 0 {
        return None;
    }
    i64::try_from(value).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_follows_starlette_and_pydantic() {
        let parse = |q: &str| last_sequence(Some(q)).ok();
        assert_eq!(parse("last_sequence=+5"), Some(5));
        assert_eq!(parse("last_sequence=%205%20"), Some(5));
        assert_eq!(parse("last_sequence=1_0"), Some(10));
        assert_eq!(parse("last_sequence=1.0"), Some(1));
        assert_eq!(parse("last_sequence=5&last_sequence=7"), Some(7));
        assert_eq!(parse("other=1"), Some(0));
        for invalid in [
            "last_sequence=",
            "last_sequence=0x1",
            "last_sequence=abc",
            "last_sequence=-1",
        ] {
            assert!(parse(invalid).is_none(), "{invalid}");
        }
        assert_eq!(stream_start(Some("last_sequence=1_0")), Some(10));
        assert_eq!(stream_start(Some("last_sequence=1.0")), None);
        assert_eq!(stream_start(None), Some(0));
    }

    #[test]
    fn message_type_list_matches_pydantic() {
        assert_eq!(
            message_types(),
            "'opinion', 'challenge', 'rebuttal', 'final_position', 'synthesis', 'review_finding', \
             'clarification_request', 'clarification_response', 'proposal', 'note' or 'system'"
        );
    }
}
