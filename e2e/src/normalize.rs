//! Placeholder substitution that makes two runs comparable.
//!
//! Replaced: registered paths/literals, 32-hex ids (numbered by first
//! appearance), 8-hex prefixes of already-seen ids, ISO-8601 timestamps.
//! Everything else is compared verbatim.

use std::collections::HashMap;
use std::path::Path;

use regex::Regex;
use serde_json::Value;

#[derive(Debug)]
pub struct Normalizer {
    literals: Vec<(String, String)>,
    ids: HashMap<String, usize>,
    id_re: Regex,
    prefix_re: Regex,
    ts_re: Regex,
    digest_re: Regex,
    duration_re: Regex,
}

impl Default for Normalizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Normalizer {
    pub fn new() -> Normalizer {
        Normalizer {
            literals: Vec::new(),
            ids: HashMap::new(),
            // SHA-256 digests become one un-numbered placeholder: content with
            // timing data hashes differently on every run, and equal durations
            // would make numbering depend on luck. Oracle tests re-derive and
            // check every digest they depend on separately.
            digest_re: Regex::new(r"\b[0-9a-f]{64}\b").expect("digest regex"),
            duration_re: Regex::new(r"duration=\d+\.\d+s").expect("duration regex"),
            id_re: Regex::new(r"\b[0-9a-f]{32}\b").expect("id regex"),
            prefix_re: Regex::new(r"\b[0-9a-f]{8}\b").expect("prefix regex"),
            ts_re: Regex::new(
                r"\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})?",
            )
            .expect("timestamp regex"),
        }
    }

    /// Register a filesystem path in every spelling it may appear in:
    /// native, forward-slash, lower-case (Windows identity keys) and
    /// JSON-escaped (paths inside JSON-encoded ledger columns).
    pub fn path(&mut self, path: &Path, placeholder: &str) {
        let native = path.to_string_lossy().into_owned();
        let mut spellings = vec![
            native.clone(),
            native.replace('\\', "/"),
            native.to_lowercase(),
        ];
        spellings.push(native.replace('\\', r"\\"));
        spellings.push(native.to_lowercase().replace('\\', r"\\"));
        for spelling in spellings {
            self.literal(&spelling, placeholder);
        }
    }

    /// Register one literal to replace. Longer literals win over their
    /// prefixes regardless of registration order.
    pub fn literal(&mut self, literal: &str, placeholder: &str) {
        if literal.is_empty() || self.literals.iter().any(|(l, _)| l == literal) {
            return;
        }
        self.literals
            .push((literal.to_owned(), placeholder.to_owned()));
        self.literals
            .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    }

    pub fn text(&mut self, input: &str) -> String {
        // Timestamps first: their fractional seconds may contain a numeric
        // literal (a server port) by chance.
        let mut out = self.ts_re.replace_all(input, "<ts>").into_owned();
        for (literal, placeholder) in &self.literals {
            out = if literal.bytes().all(|b| b.is_ascii_digit()) {
                replace_standalone(&out, literal, placeholder)
            } else {
                out.replace(literal.as_str(), placeholder)
            };
        }

        out = self.digest_re.replace_all(&out, "<sha256>").into_owned();

        out = self
            .duration_re
            .replace_all(&out, "duration=<secs>s")
            .into_owned();

        let ids = &mut self.ids;
        out = self
            .id_re
            .replace_all(&out, |caps: &regex::Captures<'_>| {
                let next = ids.len() + 1;
                let n = *ids.entry(caps[0].to_owned()).or_insert(next);
                format!("<id:{n}>")
            })
            .into_owned();

        out = self
            .prefix_re
            .replace_all(&out, |caps: &regex::Captures<'_>| {
                let prefix = &caps[0];
                let known = ids
                    .iter()
                    .filter(|(id, _)| id.starts_with(prefix))
                    .map(|(_, n)| *n)
                    .min();
                match known {
                    Some(n) => format!("<id:{n}:8>"),
                    None => prefix.to_owned(),
                }
            })
            .into_owned();
        out
    }

    /// Normalize every string (and object key) in a JSON value, depth-first
    /// in document order.
    pub fn value(&mut self, value: Value) -> Value {
        match value {
            Value::String(s) => Value::String(self.text(&s)),
            Value::Array(items) => Value::Array(items.into_iter().map(|v| self.value(v)).collect()),
            Value::Object(map) => Value::Object(
                map.into_iter()
                    .map(|(k, v)| (self.text(&k), self.value(v)))
                    .collect(),
            ),
            other => other,
        }
    }
}

/// Replace a numeric literal only where it is not part of a longer
/// alphanumeric run (a port inside an id, digest or count is not the port).
fn replace_standalone(text: &str, literal: &str, placeholder: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (start, _) in text.match_indices(literal) {
        if start < last {
            continue;
        }
        let end = start + literal.len();
        let joined = |i: Option<&u8>| i.is_some_and(u8::is_ascii_alphanumeric);
        if joined(start.checked_sub(1).and_then(|i| bytes.get(i))) || joined(bytes.get(end)) {
            continue;
        }
        out.push_str(&text[last..start]);
        out.push_str(placeholder);
        last = end;
    }
    out.push_str(&text[last..]);
    out
}

/// Layout-insensitive form of human output: drop box-drawing characters and
/// collapse all whitespace, keeping content and its order.
pub fn layout_free(text: &str) -> String {
    let without_boxes: String = text
        .chars()
        .map(|c| {
            if ('\u{2500}'..='\u{257F}').contains(&c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    without_boxes
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_numbered_by_first_appearance_and_prefixes_follow() {
        let mut n = Normalizer::new();
        let a = "0123456789abcdef0123456789abcdef";
        let b = "fedcba9876543210fedcba9876543210";
        assert_eq!(n.text(&format!("{b} {a} {b}")), "<id:1> <id:2> <id:1>");
        assert_eq!(
            n.text("run 01234567... | deadbeef"),
            "run <id:2:8>... | deadbeef"
        );
    }

    #[test]
    fn longest_literal_wins() {
        let mut n = Normalizer::new();
        n.literal("/tmp/x", "<root>");
        n.literal("/tmp/x/ws", "<workspace>");
        assert_eq!(n.text("/tmp/x/ws/a /tmp/x/b"), "<workspace>/a <root>/b");
    }

    #[test]
    fn numeric_literals_only_replace_standalone_numbers() {
        let mut n = Normalizer::new();
        n.literal("53281", "<port>");
        assert_eq!(
            n.text("2026-10-01T00:28:12.553281+00:00 http://127.0.0.1:53281/v1 x53281"),
            "<ts> http://127.0.0.1:<port>/v1 x53281"
        );
    }

    #[test]
    fn layout_free_drops_boxes_and_whitespace() {
        assert_eq!(layout_free("┏━━┓\n┃ a  b ┃\n"), "a b");
    }
}
