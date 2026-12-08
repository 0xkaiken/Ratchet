//! Fake-runner script steps shared by the build and signal oracles: codex
//! `exec --json` transcripts, workspace edits and the stage outputs a build
//! consumes (plan, review verdicts, stage signals).

use serde_json::{Map, Value, json};

/// A codex `exec --json` transcript whose final agent message is `text`.
pub fn codex_step(text: &str) -> Value {
    json!({
        "stdout": [
            json!({"type": "thread.started", "thread_id": "oracle-thread"}).to_string(),
            json!({"type": "item.completed", "item": {"id": "item_1", "type": "agent_message", "text": text}}).to_string(),
            json!({"type": "turn.completed", "usage": {"input_tokens": 10, "output_tokens": 5}}).to_string(),
        ],
    })
}

/// A codex step that also edits the workspace.
pub fn codex_edit(text: &str, files: &[(&str, &str)]) -> Value {
    let mut step = codex_step(text);
    let writes: Map<String, Value> = files
        .iter()
        .map(|(path, content)| ((*path).to_owned(), json!(content)))
        .collect();
    step["write_files"] = Value::Object(writes);
    step
}

/// A runner run that fails (non-zero exit, no transcript).
pub fn failing_step() -> Value {
    json!({"stderr": "fake runner failure", "exit_code": 1})
}

pub fn plan_step() -> Value {
    codex_step(
        "## Goal\nGreet.\n## Steps\n1. Write hello.txt\n## Files\nhello.txt\n## Verification\nhello.txt contains hello",
    )
}

pub fn review_pass() -> Value {
    codex_step(
        &json!({"schema_version": "ratchet.review.v1", "verdict": "pass", "summary": "Looks right.", "findings": []})
            .to_string(),
    )
}

pub fn review_findings() -> Value {
    codex_step(
        &json!({
            "schema_version": "ratchet.review.v1",
            "verdict": "findings",
            "summary": "Greeting is not polite enough.",
            "findings": [{
                "id": "F1",
                "severity": "medium",
                "title": "Missing please",
                "description": "The greeting lacks courtesy.",
                "requested_change": "Append ', please' to the greeting.",
                "validation_expectation": "hello.txt contains 'please'.",
                "location": {"path": "hello.txt", "start_line": 1, "end_line": 1}
            }]
        })
        .to_string(),
    )
}

/// A `ratchet.stage_signal.v1` object as a run's whole output.
pub fn signal(kind: &str, to_role: &str, body: &str) -> String {
    json!({
        "schema_version": "ratchet.stage_signal.v1",
        "kind": kind,
        "to_role": to_role,
        "body": body,
        "references": []
    })
    .to_string()
}
