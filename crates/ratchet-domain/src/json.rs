//! JSON with Python's exact semantics where Ratchet's contracts depend on
//! them:
//!
//! * [`parse_strict`] — `json.loads` with the reference's strict hooks:
//!   duplicate keys, `NaN`/`Infinity` and over-deep documents are refused;
//! * [`Json::canonical`] — `json.dumps(sort_keys=True, ensure_ascii=True,
//!   separators=(",", ":"))`, the byte form every canonical payload and its
//!   SHA-256 digest is computed over;
//! * [`Json::python`] — `json.dumps` defaults (`", "`/`": "`, insertion
//!   order), used for JSON columns such as `ToolRun.arguments_json`.

use std::fmt::Write;

/// A decoded JSON value. Objects keep document order; integers keep their
/// exact digits (Python ints are unbounded).
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(String),
    Float(f64),
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn str(value: impl Into<String>) -> Json {
        Json::Str(value.into())
    }

    pub fn int(value: i64) -> Json {
        Json::Int(value.to_string())
    }

    pub fn opt_str(value: Option<&str>) -> Json {
        value.map_or(Json::Null, Json::str)
    }

    pub fn object(pairs: Vec<(&str, Json)>) -> Json {
        Json::Object(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Canonical bytes: sorted keys, compact, ASCII-only.
    pub fn canonical(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, true, ",", ":");
        out
    }

    /// Python `json.dumps` defaults: insertion order, spaced separators.
    pub fn python(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, false, ", ", ": ");
        out
    }

    /// `json.dumps(ensure_ascii=True, separators=(",", ":"))`: insertion
    /// order, compact, ASCII-only (the protocol v1 array encodings).
    pub fn compact(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, false, ",", ":");
        out
    }

    /// Pydantic `model_dump_json()`: insertion order, compact, non-ASCII
    /// written raw (only quotes, backslashes and control characters are
    /// escaped).
    pub fn pydantic(&self) -> String {
        let mut out = String::new();
        self.write_raw(&mut out, ",", ":");
        out
    }

    /// `json.dumps(ensure_ascii=False)`: insertion order, spaced
    /// separators, non-ASCII written raw.
    pub fn python_unicode(&self) -> String {
        let mut out = String::new();
        self.write_raw(&mut out, ", ", ": ");
        out
    }

    fn write_raw(&self, out: &mut String, item_sep: &str, key_sep: &str) {
        match self {
            Json::Str(s) => write_raw_str(out, s),
            Json::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(item_sep);
                    }
                    item.write_raw(out, item_sep, key_sep);
                }
                out.push(']');
            }
            Json::Object(pairs) => {
                out.push('{');
                for (i, (key, value)) in pairs.iter().enumerate() {
                    if i > 0 {
                        out.push_str(item_sep);
                    }
                    write_raw_str(out, key);
                    out.push_str(key_sep);
                    value.write_raw(out, item_sep, key_sep);
                }
                out.push('}');
            }
            other => other.write(out, false, item_sep, key_sep),
        }
    }

    /// Python `json.dumps(value, indent=n)`: insertion order, `","` item
    /// separators with newlines, `": "` key separators, ASCII-only.
    pub fn python_indented(&self, indent: usize) -> String {
        let mut out = String::new();
        self.write_indented(&mut out, indent, 0);
        out
    }

    fn write_indented(&self, out: &mut String, indent: usize, level: usize) {
        let pad = |out: &mut String, level: usize| {
            out.push('\n');
            out.push_str(&" ".repeat(indent * level));
        };
        match self {
            Json::Array(items) if !items.is_empty() => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    pad(out, level + 1);
                    item.write_indented(out, indent, level + 1);
                }
                pad(out, level);
                out.push(']');
            }
            Json::Object(pairs) if !pairs.is_empty() => {
                out.push('{');
                for (i, (key, value)) in pairs.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    pad(out, level + 1);
                    write_str(out, key);
                    out.push_str(": ");
                    value.write_indented(out, indent, level + 1);
                }
                pad(out, level);
                out.push('}');
            }
            other => other.write(out, false, ", ", ": "),
        }
    }

    fn write(&self, out: &mut String, sort: bool, item_sep: &str, key_sep: &str) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(true) => out.push_str("true"),
            Json::Bool(false) => out.push_str("false"),
            Json::Int(digits) => out.push_str(digits),
            Json::Float(f) => out.push_str(&float_repr(*f)),
            Json::Str(s) => write_str(out, s),
            Json::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(item_sep);
                    }
                    item.write(out, sort, item_sep, key_sep);
                }
                out.push(']');
            }
            Json::Object(pairs) => {
                let mut ordered: Vec<&(String, Json)> = pairs.iter().collect();
                if sort {
                    ordered.sort_by(|a, b| a.0.cmp(&b.0));
                }
                out.push('{');
                for (i, (key, value)) in ordered.into_iter().enumerate() {
                    if i > 0 {
                        out.push_str(item_sep);
                    }
                    write_str(out, key);
                    out.push_str(key_sep);
                    value.write(out, sort, item_sep, key_sep);
                }
                out.push('}');
            }
        }
    }
}

fn float_repr(f: f64) -> String {
    if f.is_nan() {
        "NaN".to_owned()
    } else if f.is_infinite() {
        if f > 0.0 {
            "Infinity".to_owned()
        } else {
            "-Infinity".to_owned()
        }
    } else if f.fract() == 0.0 && f.abs() < 1e16 {
        format!("{f:.1}")
    } else {
        format!("{f}")
    }
}

/// `json.dumps` string escaping with `ensure_ascii=True`.
fn write_str(out: &mut String, text: &str) {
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
}

/// Serde-style string escaping without `ensure_ascii` (pydantic's JSON).
fn write_raw_str(out: &mut String, text: &str) {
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
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Why strict parsing refused a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonError {
    Malformed,
    DuplicateKey,
    NonFinite,
    TooDeep,
}

/// Documents this deep hit CPython's recursion limit; the reference maps
/// that to "too deep" as well.
const PARSER_DEPTH_CEILING: usize = 900;

/// `json.loads` with duplicate-key and non-finite-constant refusal, then a
/// depth check (`max_depth` counts the root as 1).
pub fn parse_strict(text: &str, max_depth: usize) -> Result<Json, JsonError> {
    let mut parser = Parser {
        bytes: text.as_bytes(),
        text,
        pos: 0,
    };
    parser.skip_ws();
    let value = parser.value(1)?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(JsonError::Malformed);
    }
    if depth(&value) > max_depth {
        return Err(JsonError::TooDeep);
    }
    Ok(value)
}

fn depth(value: &Json) -> usize {
    match value {
        Json::Array(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
        Json::Object(pairs) => 1 + pairs.iter().map(|(_, v)| depth(v)).max().unwrap_or(0),
        _ => 1,
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    text: &'a str,
    pos: usize,
}

impl Parser<'_> {
    fn skip_ws(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.bytes.get(self.pos) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, literal: &str) -> bool {
        if self.text[self.pos..].starts_with(literal) {
            self.pos += literal.len();
            true
        } else {
            false
        }
    }

    fn value(&mut self, level: usize) -> Result<Json, JsonError> {
        if level > PARSER_DEPTH_CEILING {
            return Err(JsonError::TooDeep);
        }
        match self.bytes.get(self.pos) {
            Some(b'{') => self.object(level),
            Some(b'[') => self.array(level),
            Some(b'"') => self.string().map(Json::Str),
            Some(b'n') if self.eat("null") => Ok(Json::Null),
            Some(b't') if self.eat("true") => Ok(Json::Bool(true)),
            Some(b'f') if self.eat("false") => Ok(Json::Bool(false)),
            Some(b'N') if self.eat("NaN") => Err(JsonError::NonFinite),
            Some(b'I') if self.eat("Infinity") => Err(JsonError::NonFinite),
            Some(b'-') if self.text[self.pos..].starts_with("-Infinity") => {
                Err(JsonError::NonFinite)
            }
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(JsonError::Malformed),
        }
    }

    fn object(&mut self, level: usize) -> Result<Json, JsonError> {
        self.pos += 1;
        let mut pairs: Vec<(String, Json)> = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(Json::Object(pairs));
        }
        loop {
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b'"') {
                return Err(JsonError::Malformed);
            }
            let key = self.string()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b':') {
                return Err(JsonError::Malformed);
            }
            self.pos += 1;
            self.skip_ws();
            let value = self.value(level + 1)?;
            pairs.push((key, value));
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(JsonError::Malformed),
            }
        }
        // object_pairs_hook runs once the object is complete.
        for (i, (key, _)) in pairs.iter().enumerate() {
            if pairs[..i].iter().any(|(k, _)| k == key) {
                return Err(JsonError::DuplicateKey);
            }
        }
        Ok(Json::Object(pairs))
    }

    fn array(&mut self, level: usize) -> Result<Json, JsonError> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(Json::Array(items));
        }
        loop {
            self.skip_ws();
            items.push(self.value(level + 1)?);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(JsonError::Malformed),
            }
        }
        Ok(Json::Array(items))
    }

    fn hex4(&mut self) -> Result<u32, JsonError> {
        let digits = self
            .text
            .get(self.pos..self.pos + 4)
            .ok_or(JsonError::Malformed)?;
        if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(JsonError::Malformed);
        }
        self.pos += 4;
        u32::from_str_radix(digits, 16).map_err(|_| JsonError::Malformed)
    }

    fn string(&mut self) -> Result<String, JsonError> {
        self.pos += 1;
        let mut out = String::new();
        loop {
            let rest = &self.text[self.pos..];
            let mut chars = rest.chars();
            let ch = chars.next().ok_or(JsonError::Malformed)?;
            self.pos += ch.len_utf8();
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let escape = self
                        .bytes
                        .get(self.pos)
                        .copied()
                        .ok_or(JsonError::Malformed)?;
                    self.pos += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let first = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&first)
                                && self.text[self.pos..].starts_with("\\u")
                            {
                                let saved = self.pos;
                                self.pos += 2;
                                let second = self.hex4()?;
                                if (0xDC00..0xE000).contains(&second) {
                                    0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
                                } else {
                                    self.pos = saved;
                                    first
                                }
                            } else {
                                first
                            };
                            // A lone surrogate cannot live in a Rust string.
                            out.push(char::from_u32(code).ok_or(JsonError::Malformed)?);
                        }
                        _ => return Err(JsonError::Malformed),
                    }
                }
                c if (c as u32) < 0x20 => return Err(JsonError::Malformed),
                c => out.push(c),
            }
        }
    }

    fn number(&mut self) -> Result<Json, JsonError> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        match self.bytes.get(self.pos) {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                while let Some(b'0'..=b'9') = self.bytes.get(self.pos) {
                    self.pos += 1;
                }
            }
            _ => return Err(JsonError::Malformed),
        }
        let mut is_float = false;
        if self.bytes.get(self.pos) == Some(&b'.')
            && matches!(self.bytes.get(self.pos + 1), Some(b'0'..=b'9'))
        {
            is_float = true;
            self.pos += 1;
            while let Some(b'0'..=b'9') = self.bytes.get(self.pos) {
                self.pos += 1;
            }
        }
        if let Some(b'e' | b'E') = self.bytes.get(self.pos) {
            let save = self.pos;
            self.pos += 1;
            if let Some(b'+' | b'-') = self.bytes.get(self.pos) {
                self.pos += 1;
            }
            if matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                is_float = true;
                while let Some(b'0'..=b'9') = self.bytes.get(self.pos) {
                    self.pos += 1;
                }
            } else {
                self.pos = save;
            }
        }
        let literal = &self.text[start..self.pos];
        if is_float {
            literal
                .parse::<f64>()
                .map(Json::Float)
                .map_err(|_| JsonError::Malformed)
        } else if literal == "-0" {
            Ok(Json::Int("0".to_owned()))
        } else {
            Ok(Json::Int(literal.to_owned()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_refusals() {
        assert_eq!(
            parse_strict(r#"{"a":1,"a":2}"#, 16),
            Err(JsonError::DuplicateKey)
        );
        assert_eq!(parse_strict(r#"{"a":NaN}"#, 16), Err(JsonError::NonFinite));
        // Scalars count as a level, as in the reference.
        assert_eq!(
            parse_strict("[[[1]]]", 4),
            Ok(Json::Array(vec![Json::Array(vec![Json::Array(vec![
                Json::Int("1".into())
            ])])]))
        );
        assert_eq!(parse_strict("[[[1]]]", 3), Err(JsonError::TooDeep));
        assert_eq!(parse_strict("{} x", 16), Err(JsonError::Malformed));
        assert_eq!(parse_strict("\"a\nb\"", 16), Err(JsonError::Malformed));
    }

    #[test]
    fn canonical_and_python_forms() {
        let value = parse_strict(r#" {"b": [1, "ş"], "a": null} "#, 16).expect("parse");
        assert_eq!(
            value.canonical(),
            format!(r#"{{"a":null,"b":[1,"{bs}u015f"]}}"#, bs = '\\')
        );
        assert_eq!(
            value.python(),
            format!(r#"{{"b": [1, "{bs}u015f"], "a": null}}"#, bs = '\\')
        );
    }
}
