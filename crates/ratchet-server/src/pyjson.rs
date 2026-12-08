//! Request bodies as CPython's `json.loads` reads them (the reference
//! server parses with it): `NaN`/`Infinity` accepted, a repeated key keeps
//! its first position with the last value, and every syntax error carries
//! CPython 3.13's message and character position (FastAPI echoes both in a
//! `json_invalid` validation error).

use ratchet_domain::json::Json;

/// A `json.JSONDecodeError`: its `msg` and `pos` (in characters).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError {
    pub message: &'static str,
    pub position: usize,
}

/// Why a body could not be decoded at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyError {
    /// Invalid JSON text (a 422 `json_invalid` error).
    Syntax(DecodeError),
    /// Not UTF-8 (FastAPI: 400 "There was an error parsing the body").
    Encoding,
    /// A lone surrogate escape: Python builds the string but can never
    /// encode it back (an HTTP 500 there).
    Surrogate,
}

pub fn loads(bytes: &[u8]) -> Result<Json, BodyError> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| BodyError::Encoding)?;
    let chars: Vec<char> = text.chars().collect();
    let mut decoder = Decoder {
        chars: &chars,
        surrogate: false,
    };
    let start = decoder.skip_ws(0);
    let (value, end) = decoder.value(start).map_err(decode_error)?;
    let end = decoder.skip_ws(end);
    if end != chars.len() {
        return Err(BodyError::Syntax(DecodeError {
            message: "Extra data",
            position: end,
        }));
    }
    if decoder.surrogate {
        return Err(BodyError::Surrogate);
    }
    Ok(value)
}

/// A failed scan: `Stop(idx)` is CPython's `StopIteration(idx)` ("Expecting
/// value"), `Error` a raised `JSONDecodeError`.
enum Scan {
    Stop(usize),
    Error(DecodeError),
}

fn decode_error(err: Scan) -> BodyError {
    BodyError::Syntax(match err {
        Scan::Stop(position) => DecodeError {
            message: "Expecting value",
            position,
        },
        Scan::Error(err) => err,
    })
}

fn fail<T>(message: &'static str, position: usize) -> Result<T, Scan> {
    Err(Scan::Error(DecodeError { message, position }))
}

struct Decoder<'a> {
    chars: &'a [char],
    surrogate: bool,
}

impl Decoder<'_> {
    fn at(&self, idx: usize) -> Option<char> {
        self.chars.get(idx).copied()
    }

    fn skip_ws(&self, mut idx: usize) -> usize {
        while matches!(self.at(idx), Some(' ' | '\t' | '\n' | '\r')) {
            idx += 1;
        }
        idx
    }

    fn starts_with(&self, idx: usize, word: &str) -> bool {
        word.chars()
            .enumerate()
            .all(|(i, c)| self.at(idx + i) == Some(c))
    }

    /// `scan_once`: one value starting exactly at `idx`.
    fn value(&mut self, idx: usize) -> Result<(Json, usize), Scan> {
        match self.at(idx) {
            None => Err(Scan::Stop(idx)),
            Some('"') => {
                let (text, end) = self.string(idx + 1)?;
                Ok((Json::Str(text), end))
            }
            Some('{') => self.object(idx + 1),
            Some('[') => self.array(idx + 1),
            Some('n') if self.starts_with(idx, "null") => Ok((Json::Null, idx + 4)),
            Some('t') if self.starts_with(idx, "true") => Ok((Json::Bool(true), idx + 4)),
            Some('f') if self.starts_with(idx, "false") => Ok((Json::Bool(false), idx + 5)),
            Some('N') if self.starts_with(idx, "NaN") => Ok((Json::Float(f64::NAN), idx + 3)),
            Some('I') if self.starts_with(idx, "Infinity") => {
                Ok((Json::Float(f64::INFINITY), idx + 8))
            }
            Some('-') if self.starts_with(idx, "-Infinity") => {
                Ok((Json::Float(f64::NEG_INFINITY), idx + 9))
            }
            Some(_) => self.number(idx),
        }
    }

    fn digits(&self, mut idx: usize) -> usize {
        while self.at(idx).is_some_and(|c| c.is_ascii_digit()) {
            idx += 1;
        }
        idx
    }

    /// `_match_number_unicode`: `-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][-+]?[0-9]+)?`.
    fn number(&self, start: usize) -> Result<(Json, usize), Scan> {
        let mut idx = start;
        if self.at(idx) == Some('-') {
            idx += 1;
        }
        match self.at(idx) {
            Some('0') => idx += 1,
            Some('1'..='9') => idx = self.digits(idx + 1),
            _ => return Err(Scan::Stop(start)),
        }
        let mut float = false;
        if self.at(idx) == Some('.') && self.at(idx + 1).is_some_and(|c| c.is_ascii_digit()) {
            idx = self.digits(idx + 1);
            float = true;
        }
        if matches!(self.at(idx), Some('e' | 'E')) {
            let mut exp = idx + 1;
            if matches!(self.at(exp), Some('+' | '-')) {
                exp += 1;
            }
            let end = self.digits(exp);
            if end > exp {
                idx = end;
                float = true;
            }
        }
        let text: String = self.chars[start..idx].iter().collect();
        let value = if float {
            Json::Float(text.parse().unwrap_or(f64::NAN))
        } else if text == "-0" {
            Json::Int("0".to_owned())
        } else {
            Json::Int(text)
        };
        Ok((value, idx))
    }

    /// `scanstring`: `idx` is just past the opening quote.
    fn string(&mut self, idx: usize) -> Result<(String, usize), Scan> {
        let begin = idx - 1;
        let mut out = String::new();
        let mut idx = idx;
        loop {
            let Some(c) = self.at(idx) else {
                return fail("Unterminated string starting at", begin);
            };
            match c {
                '"' => return Ok((out, idx + 1)),
                '\\' => {
                    let Some(escape) = self.at(idx + 1) else {
                        return fail("Unterminated string starting at", begin);
                    };
                    if escape == 'u' {
                        let (unit, next) = self.unit(idx + 1)?;
                        let mut code = unit;
                        let mut end = next;
                        if (0xd800..0xdc00).contains(&unit)
                            && self.at(next) == Some('\\')
                            && self.at(next + 1) == Some('u')
                        {
                            let (low, after) = self.unit(next + 1)?;
                            if (0xdc00..0xe000).contains(&low) {
                                code = 0x10000 + ((unit - 0xd800) << 10) + (low - 0xdc00);
                                end = after;
                            }
                        }
                        match char::from_u32(code) {
                            Some(decoded) => out.push(decoded),
                            None => {
                                self.surrogate = true;
                                out.push('\u{fffd}');
                            }
                        }
                        idx = end;
                        continue;
                    }
                    let decoded = match escape {
                        '"' => '"',
                        '\\' => '\\',
                        '/' => '/',
                        'b' => '\u{8}',
                        'f' => '\u{c}',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        _ => return fail("Invalid \\escape", idx),
                    };
                    out.push(decoded);
                    idx += 2;
                }
                c if (c as u32) < 0x20 => return fail("Invalid control character at", idx),
                c => {
                    out.push(c);
                    idx += 1;
                }
            }
        }
    }

    /// Four hex digits after the `u` at `u_idx`; CPython also needs one
    /// more character after them.
    fn unit(&self, u_idx: usize) -> Result<(u32, usize), Scan> {
        let end = u_idx + 5;
        if end >= self.chars.len() {
            return fail("Invalid \\uXXXX escape", u_idx);
        }
        let hex: String = self.chars[u_idx + 1..end].iter().collect();
        match u32::from_str_radix(&hex, 16) {
            Ok(unit) if hex.chars().all(|c| c.is_ascii_hexdigit()) => Ok((unit, end)),
            _ => fail("Invalid \\uXXXX escape", u_idx),
        }
    }

    fn object(&mut self, idx: usize) -> Result<(Json, usize), Scan> {
        let mut pairs: Vec<(String, Json)> = Vec::new();
        let mut idx = self.skip_ws(idx);
        if self.at(idx) == Some('}') {
            return Ok((Json::Object(pairs), idx + 1));
        }
        loop {
            if self.at(idx) != Some('"') {
                return fail("Expecting property name enclosed in double quotes", idx);
            }
            let (key, next) = self.string(idx + 1)?;
            idx = self.skip_ws(next);
            if self.at(idx) != Some(':') {
                return fail("Expecting ':' delimiter", idx);
            }
            idx = self.skip_ws(idx + 1);
            let (value, next) = self.value(idx)?;
            match pairs.iter_mut().find(|(k, _)| *k == key) {
                Some(pair) => pair.1 = value,
                None => pairs.push((key, value)),
            }
            idx = self.skip_ws(next);
            match self.at(idx) {
                Some('}') => return Ok((Json::Object(pairs), idx + 1)),
                Some(',') => {}
                _ => return fail("Expecting ',' delimiter", idx),
            }
            let comma = idx;
            idx = self.skip_ws(idx + 1);
            if self.at(idx) == Some('}') {
                return fail("Illegal trailing comma before end of object", comma);
            }
        }
    }

    fn array(&mut self, idx: usize) -> Result<(Json, usize), Scan> {
        let mut items = Vec::new();
        let mut idx = self.skip_ws(idx);
        if self.at(idx) == Some(']') {
            return Ok((Json::Array(items), idx + 1));
        }
        loop {
            let (value, next) = self.value(idx)?;
            items.push(value);
            idx = self.skip_ws(next);
            match self.at(idx) {
                Some(']') => return Ok((Json::Array(items), idx + 1)),
                Some(',') => {}
                _ => return fail("Expecting ',' delimiter", idx),
            }
            let comma = idx;
            idx = self.skip_ws(idx + 1);
            if self.at(idx) == Some(']') {
                return fail("Illegal trailing comma before end of array", comma);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(text: &str) -> (&'static str, usize) {
        match loads(text.as_bytes()) {
            Err(BodyError::Syntax(err)) => (err.message, err.position),
            other => panic!("{text}: {other:?}"),
        }
    }

    /// Messages and positions observed from CPython 3.13 via FastAPI.
    #[test]
    fn errors_match_cpython() {
        assert_eq!(error("{\"title\": "), ("Expecting value", 10));
        assert_eq!(error("  "), ("Expecting value", 2));
        assert_eq!(
            error("[1,]"),
            ("Illegal trailing comma before end of array", 2)
        );
        assert_eq!(error("{\"title\":\"a\"} x"), ("Extra data", 14));
        assert_eq!(error("{\"t\\q\":1}"), ("Invalid \\escape", 3));
        assert_eq!(
            error("{\"title\": \"Ö\" ,}"),
            ("Illegal trailing comma before end of object", 14)
        );
        assert_eq!(
            error("{title:1}"),
            ("Expecting property name enclosed in double quotes", 1)
        );
        assert_eq!(error("{\"title\" 1}"), ("Expecting ':' delimiter", 9));
        assert_eq!(
            error("{\"title\":\"a\" \"b\":1}"),
            ("Expecting ',' delimiter", 13)
        );
        assert_eq!(
            error("{\"title\":\"ab"),
            ("Unterminated string starting at", 9)
        );
        assert_eq!(
            error("{\"title\":\"\u{1}\"}"),
            ("Invalid control character at", 10)
        );
    }

    #[test]
    fn values_follow_python() {
        let value = loads(b"{\"a\": 1, \"b\": 2, \"a\": -0, \"c\": 1.5e3}").expect("json");
        assert_eq!(value.compact(), "{\"a\":0,\"b\":2,\"c\":1500.0}");
        assert_eq!(loads(b"\xff"), Err(BodyError::Encoding));
        assert_eq!(loads(b"\"\\ud800\""), Err(BodyError::Surrogate));
        assert_eq!(
            loads(b"\"\\ud83d\\ude00\"").expect("pair"),
            Json::str("\u{1f600}")
        );
    }
}
