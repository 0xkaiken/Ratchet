//! OpenAI-compatible chat completions (reference `ratchet/agents/openai.py`).
//! One adapter serves OpenAI, DeepSeek and local compatible servers.
//!
//! Secrets: the key is read from the environment at call time and lives
//! only in memory. Error texts are sanitized — provider bodies never enter
//! a message that may be persisted.

use std::time::Duration;

use ratchet_domain::agent::{
    Agent, AgentError, AgentErrorKind, AgentRequest, AgentResponse, AgentSettings, BoxFuture,
    TokenUsage,
};
use ratchet_domain::vocab::BackendType;
use serde_json::{Value, json};

pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
const DEFAULT_MODEL: &str = "gpt-4o-mini";
const TIMEOUT: Duration = Duration::from_secs(120);
const NAME: &str = "openai";

/// Read model IDs from the same API that serves chat completions.
pub async fn list_model_ids(base_url: &str, api_key: &str) -> Result<Vec<String>, &'static str> {
    const TRANSPORT: &str = "Could not reach the model catalog.";
    const INVALID: &str = "The provider returned an invalid model catalog.";
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| TRANSPORT)?;
    let mut response = client
        .get(format!("{}/models", base_url.trim_end_matches('/')))
        .bearer_auth(api_key)
        .send()
        .await
        .map_err(|_| TRANSPORT)?;
    match response.status().as_u16() {
        200 => {}
        401 | 403 => return Err("The API key could not access the model catalog."),
        _ => return Err("The provider did not return a model catalog."),
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| TRANSPORT)? {
        if body.len() + chunk.len() > 2 * 1024 * 1024 {
            return Err(INVALID);
        }
        body.extend_from_slice(&chunk);
    }
    let json: Value = serde_json::from_slice(&body).map_err(|_| INVALID)?;
    Ok(json["data"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .filter_map(|model| model["id"].as_str().map(str::to_owned))
        .collect())
}

#[derive(Debug, Clone)]
pub struct OpenAiCompatible {
    settings: AgentSettings,
}

impl OpenAiCompatible {
    pub fn new(settings: AgentSettings) -> OpenAiCompatible {
        OpenAiCompatible { settings }
    }

    fn endpoint(&self) -> String {
        let base = self
            .settings
            .base_url
            .as_deref()
            .unwrap_or(DEFAULT_BASE_URL);
        format!("{}/chat/completions", base.trim_end_matches('/'))
    }

    fn fail(message: impl Into<String>) -> AgentError {
        AgentError::new(AgentErrorKind::Generic, message)
    }

    async fn run_inner(&self, request: &AgentRequest) -> Result<AgentResponse, AgentError> {
        let key_env = &self.settings.api_key_env;
        let api_key = std::env::var(key_env).ok().filter(|k| !k.is_empty()).ok_or_else(|| {
            AgentError::new(
                AgentErrorKind::NotConfigured,
                format!(
                    "{NAME}: {key_env} is not set — configure it in the environment (secrets are never stored by Ratchet)"
                ),
            )
        })?;
        let payload = json!({
            "model": self.settings.model.as_deref().filter(|m| !m.is_empty()).unwrap_or(DEFAULT_MODEL),
            "messages": [{ "role": "user", "content": request.prompt }],
        });
        let endpoint = self.endpoint();

        let client = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| Self::fail(format!("{NAME}: HTTP transport failure")))?;
        let response = client
            .post(&endpoint)
            .bearer_auth(api_key)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(payload.to_string())
            .send()
            .await
            .map_err(|err| {
                if err.is_timeout() {
                    Self::fail(format!(
                        "{NAME}: provider timed out after {:.1}s",
                        TIMEOUT.as_secs_f64()
                    ))
                } else if err.is_connect() {
                    Self::fail(format!(
                        "{NAME}: cannot reach {endpoint} — check the base URL / network"
                    ))
                } else {
                    Self::fail(format!("{NAME}: HTTP transport failure"))
                }
            })?;

        let status = response.status().as_u16();
        if status == 401 {
            return Err(Self::fail(format!(
                "{NAME}: authentication failed (401) — check {key_env} and that the key is valid for the configured base URL"
            )));
        }
        if status == 429 {
            return Err(Self::fail(format!(
                "{NAME}: rate limited (429) — retry later or lower concurrency"
            )));
        }
        if status >= 400 {
            return Err(Self::fail(format!(
                "{NAME}: provider returned HTTP {status}"
            )));
        }

        let body = response
            .bytes()
            .await
            .map_err(|_| Self::fail(format!("{NAME}: HTTP transport failure")))?;
        let completion = parse_completion(&body)
            .ok_or_else(|| Self::fail(format!("{NAME}: malformed provider response")))?;
        let Some(output) = completion.first_content else {
            return Err(Self::fail(format!(
                "{NAME}: provider returned no completion content"
            )));
        };
        Ok(AgentResponse {
            agent: NAME.to_owned(),
            role: request.role,
            output,
            usage: completion.usage.map(|(input, output)| TokenUsage {
                input_tokens: Some(input),
                output_tokens: Some(output),
                cost_usd: None,
            }),
            observation: None,
            tool_observations: Vec::new(),
        })
    }
}

impl Agent for OpenAiCompatible {
    fn name(&self) -> &'static str {
        NAME
    }

    fn backend(&self) -> BackendType {
        BackendType::Api
    }

    fn run<'a>(
        &'a self,
        request: &'a AgentRequest,
    ) -> BoxFuture<'a, Result<AgentResponse, AgentError>> {
        Box::pin(self.run_inner(request))
    }
}

struct Completion {
    /// Content of the first choice; `None` when there are no choices.
    first_content: Option<String>,
    usage: Option<(i64, i64)>,
}

/// pydantic lax `int`: integers, integral floats and integer strings.
fn lax_int(value: Option<&Value>) -> Option<i64> {
    match value {
        None => Some(0),
        Some(Value::Number(n)) => n.as_i64().or_else(|| {
            n.as_f64()
                .filter(|f| f.fract() == 0.0 && f.is_finite())
                .map(|f| f as i64)
        }),
        Some(Value::Bool(b)) => Some(i64::from(*b)),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Validate the envelope the way the reference's pydantic models do; `None`
/// is "malformed provider response".
fn parse_completion(body: &[u8]) -> Option<Completion> {
    let Value::Object(root) = serde_json::from_slice::<Value>(body).ok()? else {
        return None;
    };
    let choices = match root.get("choices") {
        None => Vec::new(),
        Some(Value::Array(items)) => items.clone(),
        Some(_) => return None,
    };
    let mut contents = Vec::new();
    for choice in &choices {
        let Value::Object(choice) = choice else {
            return None;
        };
        let Some(Value::Object(message)) = choice.get("message") else {
            return None;
        };
        let content = match message.get("content") {
            None => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(_) => return None,
        };
        contents.push(content);
    }
    let usage = match root.get("usage") {
        None | Some(Value::Null) => None,
        Some(Value::Object(usage)) => Some((
            lax_int(usage.get("prompt_tokens"))?,
            lax_int(usage.get("completion_tokens"))?,
        )),
        Some(_) => return None,
    };
    Some(Completion {
        first_content: contents.into_iter().next(),
        usage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_validation_matches_reference() {
        assert!(parse_completion(b"not json").is_none());
        assert!(parse_completion(b"[]").is_none());
        let empty = parse_completion(br#"{"choices":[]}"#).expect("valid");
        assert!(empty.first_content.is_none());
        let ok = parse_completion(
            br#"{"choices":[{"message":{"content":"hi"}}],"usage":{"prompt_tokens":2,"completion_tokens":1}}"#,
        )
        .expect("valid");
        assert_eq!(ok.first_content.as_deref(), Some("hi"));
        assert_eq!(ok.usage, Some((2, 1)));
        assert!(parse_completion(br#"{"choices":[{"message":{"content":null}}]}"#).is_none());
        let missing = parse_completion(br#"{"choices":[{"message":{}}]}"#).expect("valid");
        assert_eq!(missing.first_content.as_deref(), Some(""));
    }
}
