//! Python `str` semantics that user-visible texts and contract checks depend
//! on: `repr()`, slicing by code point, `str.isspace`/`str.strip` and
//! `str.splitlines()`.

/// Python `repr(str)`: single quotes unless the text holds `'` but no `"`.
pub fn repr_str(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// Python `repr()` of an optional string: `None` or the quoted text.
pub fn repr_opt(text: Option<&str>) -> String {
    text.map_or_else(|| "None".to_owned(), repr_str)
}

/// First `n` characters (Python `s[:n]`).
pub fn prefix(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// Last `n` characters (Python `s[-n:]`).
pub fn suffix(text: &str, n: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(n)).collect()
}

/// Python `str.isspace()` for one character: bidi classes WS/B/S or
/// general category Zs.
pub fn isspace(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '\u{1C}'..='\u{1F}')
}

/// Python `str.strip()`.
pub fn strip(text: &str) -> &str {
    text.trim_matches(isspace)
}

/// `not text.strip()`.
pub fn is_blank(text: &str) -> bool {
    strip(text).is_empty()
}

/// `any(c.isspace() for c in text)`.
pub fn has_space(text: &str) -> bool {
    text.chars().any(isspace)
}

/// Python `str.splitlines()`.
pub fn splitlines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                lines.push(std::mem::take(&mut current));
            }
            '\n' | '\u{0B}' | '\u{0C}' | '\u{1C}' | '\u{1D}' | '\u{1E}' | '\u{85}' | '\u{2028}'
            | '\u{2029}' => lines.push(std::mem::take(&mut current)),
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_str_semantics() {
        assert_eq!(repr_str("x"), "'x'");
        assert_eq!(repr_str("it's"), "\"it's\"");
        assert_eq!(repr_opt(None), "None");
        assert_eq!(strip("\u{1f} a \u{a0}"), "a");
        assert!(is_blank(" \t\u{3000}"));
        assert!(has_space("a b"));
        assert_eq!(splitlines("a\r\nb\nc"), vec!["a", "b", "c"]);
        assert_eq!(suffix("abcdef", 2), "ef");
    }
}
