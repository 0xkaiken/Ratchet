//! Python `json.dumps` with default settings: `", "` / `": "` separators and
//! `ensure_ascii=True`. JSON columns (e.g. `references_json`) are written
//! this way by the reference, so the text must match byte for byte.

use std::fmt::Write;

/// `json.dumps(list_of_strings)`.
pub fn dumps_str_list(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|s| dumps_str(s)).collect();
    format!("[{}]", parts.join(", "))
}

/// `json.dumps(string)` (ensure_ascii).
pub fn dumps_str(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (' '..='~').contains(&c) => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_python_json_dumps() {
        assert_eq!(dumps_str_list(&[]), "[]");
        assert_eq!(
            dumps_str_list(&["run:abc".into(), "artifact:def".into()]),
            r#"["run:abc", "artifact:def"]"#
        );
        assert_eq!(
            dumps_str("\u{15f}\"\n\u{1f600}"),
            "\"\\u015f\\\"\\n\\ud83d\\ude00\""
        );
    }
}
