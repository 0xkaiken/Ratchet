//! Python value semantics the adapters' error texts depend on: `str()`,
//! `repr()` and truthiness of decoded JSON, `str.splitlines()`, and the
//! `:g` float format.

use serde_json::Value;

/// Python truthiness of a `json.loads` value.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python `str()` of a `json.loads` value.
pub fn str_of(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => repr(other),
    }
}

/// Python `repr()` of a `json.loads` value.
pub fn repr(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (_, Some(u), _) => u.to_string(),
            (_, _, Some(f)) => float_repr(f),
            _ => n.to_string(),
        },
        Value::String(s) => repr_str(s),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(repr).collect();
            format!("[{}]", parts.join(", "))
        }
        Value::Object(map) => {
            let parts: Vec<String> = map
                .iter()
                .map(|(k, v)| format!("{}: {}", repr_str(k), repr(v)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}

fn float_repr(f: f64) -> String {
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

pub use ratchet_domain::pytext::{prefix, repr_str, splitlines, suffix};

/// Python `format(value, "g")` for the timeouts Ratchet prints.
pub fn format_g(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e6 {
        return format!("{value:.0}");
    }
    let formatted = format!("{value:.6}");
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    // 6 significant digits, as `g` keeps.
    let digits: usize = trimmed.chars().filter(char::is_ascii_digit).count();
    if digits <= 6 {
        trimmed.to_owned()
    } else {
        let sig = format!("{:.*e}", 5, value);
        sig
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn python_semantics() {
        assert_eq!(repr(&json!("x")), "'x'");
        assert_eq!(repr(&json!("it's")), "\"it's\"");
        assert_eq!(str_of(&json!(null)), "None");
        assert_eq!(str_of(&json!(5)), "5");
        assert!(!truthy(&json!(0)));
        assert!(truthy(&json!("a")));
        assert_eq!(splitlines("a\r\nb\nc"), vec!["a", "b", "c"]);
        assert_eq!(format_g(30.0), "30");
        assert_eq!(format_g(2.5), "2.5");
        assert_eq!(format_g(0.1), "0.1");
        assert_eq!(suffix("abcdef", 2), "ef");
    }
}
