//! Persisted-error sanitization (App. C.4): anything that may reach
//! canonical history or the terminal passes [`redact`] first. Patterns and
//! their order are the reference's (`ratchet/runner/sanitization.py`).

use std::sync::LazyLock;

use regex::Regex;

const MASK: &str = "[REDACTED]";

static ASSIGNMENT_CANDIDATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([A-Z][A-Z0-9_]{2,})(\s*[:=]\s*)(\S+)").expect("regex"));

static KEYWORD_WITHIN_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"KEY|TOKEN|SECRET|PASSWORD|CREDENTIALS?|BEARER|AUTH|COOKIE|SESSION").expect("regex")
});

static SECRET_LITERALS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\bsk-[A-Za-z0-9_-]{8,}\b",
        r"\bghp_[A-Za-z0-9]{20,}\b",
        r"\bgithub_pat_[A-Za-z0-9_]{20,}\b",
        r"\bAKIA[0-9A-Z]{16}\b",
        r"(?i)\bBearer\s+\S+",
        r"\beyJ[A-Za-z0-9_-]{15,}\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+",
    ]
    .iter()
    .map(|p| Regex::new(p).expect("regex"))
    .collect()
});

fn mask_credential_assignments(text: &str) -> String {
    ASSIGNMENT_CANDIDATE
        .replace_all(text, |caps: &regex::Captures<'_>| {
            if KEYWORD_WITHIN_NAME.is_match(&caps[1]) {
                format!("{}{}{MASK}", &caps[1], &caps[2])
            } else {
                caps[0].to_owned()
            }
        })
        .into_owned()
}

/// Home-directory prefixes to shorten, in both separator spellings,
/// longest first (reference `_home_prefixes`).
fn home_prefixes(home: Option<&str>) -> Vec<String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(home) = home {
        candidates.push(home.to_owned());
    }
    for key in ["USERPROFILE", "HOME"] {
        if let Ok(value) = std::env::var(key)
            && !value.is_empty()
        {
            candidates.push(value);
        }
    }
    let mut variants: Vec<String> = Vec::new();
    for prefix in candidates {
        let expanded = prefix.trim_end_matches(['/', '\\']).to_owned();
        if expanded.chars().count() <= 2 {
            continue;
        }
        for base in [
            expanded.clone(),
            expanded.replace('\\', "/"),
            expanded.replace('/', "\\"),
        ] {
            if base.chars().count() > 2 {
                for variant in [format!("{base}/"), format!("{base}\\")] {
                    if !variants.contains(&variant) {
                        variants.push(variant);
                    }
                }
            }
        }
    }
    variants.sort_by_key(|v| std::cmp::Reverse(v.chars().count()));
    variants
}

fn shorten_paths(text: &str, home: Option<&str>) -> String {
    let mut result = text.to_owned();
    for prefix in home_prefixes(home) {
        if !result.to_lowercase().contains(&prefix.to_lowercase()) {
            continue;
        }
        let Ok(pattern) = Regex::new(&format!("(?i){}", regex::escape(&prefix))) else {
            continue;
        };
        let replacement = if prefix.ends_with('\\') { "~\\" } else { "~/" };
        result = pattern
            .replace_all(&result, regex::NoExpand(replacement))
            .into_owned();
    }
    result
}

/// Text safe to persist and render: caller-known secrets, then credential
/// assignments and literals, then home-path shortening.
pub fn redact_with(text: &str, secrets: &[&str], home: Option<&str>) -> String {
    let mut result = text.to_owned();
    for secret in secrets {
        if secret.chars().count() >= 6 && result.contains(secret) {
            result = result.replace(secret, MASK);
        }
    }
    result = mask_credential_assignments(&result);
    for pattern in SECRET_LITERALS.iter() {
        result = pattern.replace_all(&result, MASK).into_owned();
    }
    shorten_paths(&result, home)
}

pub fn redact(text: &str) -> String {
    redact_with(text, &[], None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_like_the_reference() {
        assert_eq!(
            redact_with(
                "Authorization: Bearer sk-live-should-be-redacted-123456",
                &[],
                None
            ),
            "Authorization: [REDACTED]"
        );
        assert_eq!(
            redact_with("OPENAI_API_KEY=abc123 PATH=/bin", &[], None),
            "OPENAI_API_KEY=[REDACTED] PATH=/bin"
        );
        assert_eq!(
            redact_with("token ghp_abcdefghijklmnopqrstuvwx", &[], None),
            "token [REDACTED]"
        );
        assert_eq!(
            redact_with("see C:\\Users\\me\\x", &[], Some("C:\\Users\\me")),
            "see ~\\x"
        );
    }
}
