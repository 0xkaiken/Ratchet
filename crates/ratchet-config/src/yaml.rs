//! PyYAML-compatible YAML handling.
//!
//! The reference reads `ratchet.yaml` with `yaml.safe_load` (YAML 1.1
//! resolution: plain `yes`/`on` are booleans, `0x1F` and `1:30` are ints,
//! …) and writes `.ratchet/profile.yaml` with `yaml.safe_dump`. Both are
//! ported here on top of the `yaml-rust2` event parser, which reports the
//! scalar style the resolution depends on.

use std::sync::LazyLock;

use regex::Regex;
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser, Tag};
use yaml_rust2::scanner::{Marker, TScalarStyle};

/// A `safe_load`ed value. Mappings keep document order; a repeated key
/// keeps its first position and takes the last value (Python `dict`).
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    /// A plain scalar resolved as `timestamp` (Python date/datetime).
    Timestamp(String),
    Seq(Vec<Value>),
    Map(Vec<(Value, Value)>),
}

impl Value {
    /// Python `str()` of a mapping key, as pydantic prints it in error locations.
    pub fn key_text(&self) -> String {
        match self {
            Value::Null => "None".to_owned(),
            Value::Bool(true) => "True".to_owned(),
            Value::Bool(false) => "False".to_owned(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => python_float_repr(*f),
            Value::Str(s) | Value::Timestamp(s) => s.clone(),
            Value::Seq(_) | Value::Map(_) => "<unhashable>".to_owned(),
        }
    }

    pub fn as_map(&self) -> Option<&[(Value, Value)]> {
        match self {
            Value::Map(entries) => Some(entries),
            _ => None,
        }
    }
}

fn python_float_repr(f: f64) -> String {
    if f.is_nan() {
        "nan".to_owned()
    } else if f.is_infinite() {
        if f > 0.0 {
            "inf".to_owned()
        } else {
            "-inf".to_owned()
        }
    } else if f.fract() == 0.0 && f.abs() < 1e16 {
        format!("{f:.1}")
    } else {
        format!("{f}")
    }
}

#[derive(Debug)]
pub struct LoadError(pub String);

/// `yaml.safe_load` of one document; an empty stream is `Null`.
pub fn load(text: &str) -> Result<Value, LoadError> {
    load_with(text, false)
}

/// Like [`load`], refusing a mapping that repeats a key (the reference's
/// strict protocol loader).
pub fn load_unique(text: &str) -> Result<Value, LoadError> {
    load_with(text, true)
}

fn load_with(text: &str, unique_keys: bool) -> Result<Value, LoadError> {
    let mut builder = Builder {
        unique_keys,
        ..Builder::default()
    };
    let mut parser = Parser::new_from_str(text);
    parser
        .load(&mut builder, false)
        .map_err(|err| LoadError(err.to_string()))?;
    if let Some(err) = builder.error {
        return Err(LoadError(err));
    }
    Ok(builder.document.unwrap_or(Value::Null))
}

#[derive(Default)]
struct Builder {
    stack: Vec<(Value, usize)>,
    pending_keys: Vec<Option<Value>>,
    anchors: std::collections::HashMap<usize, Value>,
    document: Option<Value>,
    error: Option<String>,
    unique_keys: bool,
}

impl Builder {
    fn push_value(&mut self, value: Value, anchor: usize) {
        if anchor != 0 {
            self.anchors.insert(anchor, value.clone());
        }
        let Some((parent, _)) = self.stack.last_mut() else {
            if self.document.is_none() {
                self.document = Some(value);
            }
            return;
        };
        match parent {
            Value::Seq(items) => items.push(value),
            Value::Map(entries) => {
                let slot = self
                    .pending_keys
                    .last_mut()
                    .expect("mapping has a key slot");
                match slot.take() {
                    None => *slot = Some(value),
                    Some(key) => {
                        if let Some(existing) = entries.iter_mut().find(|(k, _)| *k == key) {
                            if self.unique_keys {
                                self.error.get_or_insert(format!(
                                    "duplicate YAML key {}",
                                    key.key_text()
                                ));
                            }
                            existing.1 = value;
                        } else {
                            entries.push((key, value));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn close(&mut self) {
        if let Some((value, anchor)) = self.stack.pop() {
            if matches!(value, Value::Map(_)) {
                self.pending_keys.pop();
            }
            self.push_value(value, anchor);
        }
    }
}

impl MarkedEventReceiver for Builder {
    fn on_event(&mut self, event: Event, _mark: Marker) {
        match event {
            Event::Scalar(text, style, anchor, tag) => {
                let value = match resolve_scalar(&text, style, tag.as_ref()) {
                    Ok(value) => value,
                    Err(err) => {
                        self.error.get_or_insert(err);
                        Value::Null
                    }
                };
                self.push_value(value, anchor);
            }
            Event::SequenceStart(anchor, _) => self.stack.push((Value::Seq(Vec::new()), anchor)),
            Event::MappingStart(anchor, _) => {
                self.stack.push((Value::Map(Vec::new()), anchor));
                self.pending_keys.push(None);
            }
            Event::SequenceEnd | Event::MappingEnd => self.close(),
            Event::Alias(anchor) => {
                let value = self.anchors.get(&anchor).cloned().unwrap_or(Value::Null);
                self.push_value(value, 0);
            }
            _ => {}
        }
    }
}

fn resolve_scalar(text: &str, style: TScalarStyle, tag: Option<&Tag>) -> Result<Value, String> {
    if let Some(tag) = tag {
        let name = if tag.handle == "!!" {
            tag.suffix.clone()
        } else {
            format!("{}{}", tag.handle, tag.suffix)
        };
        return match name.as_str() {
            "str" => Ok(Value::Str(text.to_owned())),
            "int" => construct_int(text).ok_or_else(|| format!("invalid !!int '{text}'")),
            "float" => construct_float(text).ok_or_else(|| format!("invalid !!float '{text}'")),
            "bool" => Ok(Value::Bool(matches!(
                text.to_ascii_lowercase().as_str(),
                "yes" | "true" | "on"
            ))),
            "null" => Ok(Value::Null),
            other => Err(format!(
                "could not determine a constructor for the tag '{other}'"
            )),
        };
    }
    if style != TScalarStyle::Plain {
        return Ok(Value::Str(text.to_owned()));
    }
    Ok(match plain_kind(text) {
        PlainKind::Null => Value::Null,
        PlainKind::Bool => Value::Bool(matches!(
            text.to_ascii_lowercase().as_str(),
            "yes" | "true" | "on"
        )),
        PlainKind::Int => construct_int(text).unwrap_or_else(|| Value::Str(text.to_owned())),
        PlainKind::Float => construct_float(text).unwrap_or_else(|| Value::Str(text.to_owned())),
        PlainKind::Timestamp => Value::Timestamp(text.to_owned()),
        PlainKind::Str => Value::Str(text.to_owned()),
    })
}

#[derive(Debug, PartialEq, Eq)]
enum PlainKind {
    Null,
    Bool,
    Int,
    Float,
    Timestamp,
    Str,
}

static BOOL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:yes|Yes|YES|no|No|NO|true|True|TRUE|false|False|FALSE|on|On|ON|off|Off|OFF)$")
        .expect("bool regex")
});
static FLOAT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:[-+]?(?:[0-9][0-9_]*)\.[0-9_]*(?:[eE][-+][0-9]+)?|\.[0-9][0-9_]*(?:[eE][-+][0-9]+)?|[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+\.[0-9_]*|[-+]?\.(?:inf|Inf|INF)|\.(?:nan|NaN|NAN))$",
    )
    .expect("float regex")
});
static INT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:[-+]?0b[0-1_]+|[-+]?0[0-7_]+|[-+]?(?:0|[1-9][0-9_]*)|[-+]?0x[0-9a-fA-F_]+|[-+]?[1-9][0-9_]*(?::[0-5]?[0-9])+)$",
    )
    .expect("int regex")
});
static NULL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:~|null|Null|NULL|)$").expect("null regex"));
static TIMESTAMP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:[0-9][0-9][0-9][0-9]-[0-9][0-9]?-[0-9][0-9]?(?:[Tt]|[ \t]+)[0-9][0-9]?:[0-9][0-9]:[0-9][0-9](?:\.[0-9]*)?(?:[ \t]*(?:Z|[-+][0-9][0-9]?(?::[0-9][0-9])?))?|[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9])$",
    )
    .expect("timestamp regex")
});

/// PyYAML `Resolver` for a plain scalar: the implicit resolvers registered
/// for the scalar's first character, in registration order.
fn plain_kind(text: &str) -> PlainKind {
    let first = text.chars().next();
    let candidates: &[PlainKind] = match first {
        None => &[PlainKind::Null],
        Some('y' | 'Y' | 'n' | 'N' | 't' | 'T' | 'f' | 'F' | 'o' | 'O') => {
            &[PlainKind::Bool, PlainKind::Null]
        }
        Some('-' | '+' | '0'..='9') => &[PlainKind::Float, PlainKind::Int, PlainKind::Timestamp],
        Some('.') => &[PlainKind::Float],
        Some('~') => &[PlainKind::Null],
        _ => &[],
    };
    for kind in candidates {
        let matched = match kind {
            PlainKind::Bool => BOOL_RE.is_match(text),
            PlainKind::Float => FLOAT_RE.is_match(text),
            PlainKind::Int => INT_RE.is_match(text),
            PlainKind::Null => NULL_RE.is_match(text),
            PlainKind::Timestamp => TIMESTAMP_RE.is_match(text),
            PlainKind::Str => false,
        };
        if matched {
            return match kind {
                PlainKind::Bool => PlainKind::Bool,
                PlainKind::Float => PlainKind::Float,
                PlainKind::Int => PlainKind::Int,
                PlainKind::Null => PlainKind::Null,
                PlainKind::Timestamp => PlainKind::Timestamp,
                PlainKind::Str => PlainKind::Str,
            };
        }
    }
    PlainKind::Str
}

/// PyYAML `construct_yaml_int`.
fn construct_int(text: &str) -> Option<Value> {
    let cleaned = text.replace('_', "");
    let (sign, digits) = match cleaned.strip_prefix('-') {
        Some(rest) => (-1, rest.to_owned()),
        None => (1, cleaned.strip_prefix('+').unwrap_or(&cleaned).to_owned()),
    };
    let magnitude: i128 = if digits == "0" {
        0
    } else if let Some(bin) = digits.strip_prefix("0b") {
        i128::from_str_radix(bin, 2).ok()?
    } else if let Some(hex) = digits.strip_prefix("0x") {
        i128::from_str_radix(hex, 16).ok()?
    } else if let Some(oct) = digits.strip_prefix('0') {
        i128::from_str_radix(oct, 8).ok()?
    } else if digits.contains(':') {
        let mut value: i128 = 0;
        for part in digits.split(':') {
            value = value * 60 + part.parse::<i128>().ok()?;
        }
        value
    } else {
        digits.parse().ok()?
    };
    Some(Value::Int(sign * magnitude))
}

/// PyYAML `construct_yaml_float`.
fn construct_float(text: &str) -> Option<Value> {
    let cleaned = text.replace('_', "").to_lowercase();
    let (sign, digits) = match cleaned.strip_prefix('-') {
        Some(rest) => (-1.0, rest.to_owned()),
        None => (
            1.0,
            cleaned.strip_prefix('+').unwrap_or(&cleaned).to_owned(),
        ),
    };
    let magnitude = if digits == ".inf" {
        f64::INFINITY
    } else if digits == ".nan" {
        return Some(Value::Float(f64::NAN));
    } else if digits.contains(':') {
        let mut value = 0.0;
        for part in digits.split(':') {
            value = value * 60.0 + part.parse::<f64>().ok()?;
        }
        value
    } else {
        digits.parse::<f64>().ok()?
    };
    Some(Value::Float(sign * magnitude))
}

// ---------------------------------------------------------------------------
// Emitting (yaml.safe_dump, default settings: block style, width 80,
// allow_unicode=False)
// ---------------------------------------------------------------------------

/// Render one string scalar the way `safe_dump` would in block context.
pub fn emit_scalar(text: &str) -> String {
    let analysis = analyze(text);
    let resolves_to_str = !text.is_empty() && plain_kind(text) == PlainKind::Str;
    if resolves_to_str && analysis.allow_block_plain {
        text.to_owned()
    } else if analysis.allow_single_quoted {
        format!("'{}'", text.replace('\'', "''"))
    } else {
        double_quoted(text)
    }
}

struct Analysis {
    allow_block_plain: bool,
    allow_single_quoted: bool,
}

fn is_space_or_break(c: char) -> bool {
    matches!(
        c,
        '\0' | ' ' | '\t' | '\r' | '\n' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

fn is_break(c: char) -> bool {
    matches!(c, '\n' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// PyYAML `Emitter.analyze_scalar`, reduced to the two flags block-context
/// string scalars need.
fn analyze(text: &str) -> Analysis {
    if text.is_empty() {
        return Analysis {
            allow_block_plain: true,
            allow_single_quoted: true,
        };
    }
    let chars: Vec<char> = text.chars().collect();
    let mut block_indicators = text.starts_with("---") || text.starts_with("...");
    let mut line_breaks = false;
    let mut special_characters = false;
    let (mut leading_space, mut leading_break) = (false, false);
    let (mut trailing_space, mut trailing_break) = (false, false);
    let (mut break_space, mut space_break) = (false, false);
    let (mut previous_space, mut previous_break) = (false, false);
    let mut preceded_by_whitespace = true;
    let mut followed_by_whitespace = chars.len() == 1 || is_space_or_break(chars[1]);

    for (index, &ch) in chars.iter().enumerate() {
        if index == 0 {
            if "#,[]{}&*!|>'\"%@`".contains(ch) {
                block_indicators = true;
            }
            if "?:".contains(ch) && followed_by_whitespace {
                block_indicators = true;
            }
            if ch == '-' && followed_by_whitespace {
                block_indicators = true;
            }
        } else {
            if ch == ':' && followed_by_whitespace {
                block_indicators = true;
            }
            if ch == '#' && preceded_by_whitespace {
                block_indicators = true;
            }
        }
        if is_break(ch) {
            line_breaks = true;
        }
        if !(ch == '\n' || (' '..='~').contains(&ch)) {
            // allow_unicode=False: every non-ASCII character is "special".
            special_characters = true;
        }
        if ch == ' ' {
            if index == 0 {
                leading_space = true;
            }
            if index == chars.len() - 1 {
                trailing_space = true;
            }
            if previous_break {
                break_space = true;
            }
            previous_space = true;
            previous_break = false;
        } else if is_break(ch) {
            if index == 0 {
                leading_break = true;
            }
            if index == chars.len() - 1 {
                trailing_break = true;
            }
            if previous_space {
                space_break = true;
            }
            previous_space = false;
            previous_break = true;
        } else {
            previous_space = false;
            previous_break = false;
        }
        preceded_by_whitespace = is_space_or_break(ch);
        followed_by_whitespace = index + 2 >= chars.len() || is_space_or_break(chars[index + 2]);
    }

    let mut allow_block_plain = true;
    let mut allow_single_quoted = true;
    if leading_space || leading_break || trailing_space || trailing_break {
        allow_block_plain = false;
    }
    if break_space {
        allow_block_plain = false;
        allow_single_quoted = false;
    }
    if space_break || special_characters {
        allow_block_plain = false;
        allow_single_quoted = false;
    }
    if line_breaks || block_indicators {
        allow_block_plain = false;
    }
    Analysis {
        allow_block_plain,
        allow_single_quoted,
    }
}

/// PyYAML `write_double_quoted` escaping (without line folding).
fn double_quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        let escape = match ch {
            '\0' => Some("0"),
            '\u{07}' => Some("a"),
            '\u{08}' => Some("b"),
            '\t' => Some("t"),
            '\n' => Some("n"),
            '\u{0B}' => Some("v"),
            '\u{0C}' => Some("f"),
            '\r' => Some("r"),
            '\u{1B}' => Some("e"),
            '"' => Some("\""),
            '\\' => Some("\\"),
            '\u{85}' => Some("N"),
            '\u{A0}' => Some("_"),
            '\u{2028}' => Some("L"),
            '\u{2029}' => Some("P"),
            _ => None,
        };
        if let Some(escape) = escape {
            out.push('\\');
            out.push_str(escape);
        } else if (' '..='~').contains(&ch) {
            out.push(ch);
        } else {
            let code = u32::from(ch);
            if code <= 0xFF {
                out.push_str(&format!("\\x{code:02X}"));
            } else if code <= 0xFFFF {
                out.push_str(&format!("\\u{code:04X}"));
            } else {
                out.push_str(&format!("\\U{code:08X}"));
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
    fn emit_matches_safe_dump() {
        assert_eq!(emit_scalar("main"), "main");
        assert_eq!(emit_scalar("uv run pytest"), "uv run pytest");
        assert_eq!(emit_scalar("go test ./..."), "go test ./...");
        assert_eq!(emit_scalar("docs/AGENTS.md"), "docs/AGENTS.md");
        assert_eq!(emit_scalar("1.0"), "'1.0'");
        assert_eq!(emit_scalar("yes"), "'yes'");
        assert_eq!(emit_scalar("null"), "'null'");
        assert_eq!(emit_scalar("0x1F"), "'0x1F'");
        assert_eq!(emit_scalar("#hash"), "'#hash'");
        assert_eq!(emit_scalar("- dash"), "'- dash'");
        assert_eq!(emit_scalar("a: b"), "'a: b'");
        assert_eq!(emit_scalar(""), "''");
        assert_eq!(emit_scalar("it's"), "it's");
        assert_eq!(emit_scalar("özellik/ş-1"), "\"\\xF6zellik/\\u015F-1\"");
    }

    #[test]
    fn load_resolves_yaml_1_1_plain_scalars() {
        let doc =
            load("a: yes\nb: 'yes'\nc: 0x1F\nd: 1:30\ne: ~\nf: 1.5\ng: text\nh: 2026-01-02\n")
                .expect("load");
        let map = doc.as_map().expect("map");
        let values: Vec<&Value> = map.iter().map(|(_, v)| v).collect();
        assert_eq!(
            values,
            vec![
                &Value::Bool(true),
                &Value::Str("yes".to_owned()),
                &Value::Int(31),
                &Value::Int(90),
                &Value::Null,
                &Value::Float(1.5),
                &Value::Str("text".to_owned()),
                &Value::Timestamp("2026-01-02".to_owned()),
            ]
        );
    }

    #[test]
    fn load_keeps_first_position_for_duplicate_keys() {
        let doc = load("a: 1\nb: 2\na: 3\n").expect("load");
        assert_eq!(
            doc,
            Value::Map(vec![
                (Value::Str("a".into()), Value::Int(3)),
                (Value::Str("b".into()), Value::Int(2)),
            ])
        );
    }

    #[test]
    fn empty_document_is_null() {
        assert_eq!(load("").expect("load"), Value::Null);
        assert_eq!(load("# only a comment\n").expect("load"), Value::Null);
    }
}
