//! Child-process environment policy (App. C.4): an explicit allowlist
//! baseline, never the raw parent environment. Provider auth variables are
//! stripped from every harness child unless an adapter self-whitelists one.

use std::collections::BTreeMap;

/// OS-required floor for locating executables, libraries and temp dirs.
pub const BASELINE_ALLOWLIST: &[&str] = &[
    "PATH",
    "PATHEXT",
    "COMSPEC",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "TEMP",
    "TMP",
    "HOME",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMFILES",
    "PROGRAMDATA",
    "LANG",
    "LC_ALL",
    "TERM",
];

/// Known provider auth variables, stripped from every harness child.
pub const DEFAULT_CONFLICT_VARIABLES: &[&str] = &[
    "OPENAI_API_KEY",
    "OPENAI_BASE_URL",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_APPLICATION_CREDENTIALS",
];

/// This process's environment as Python's `os.environ` presents it:
/// variable names are upper-cased on Windows.
pub fn parent_env() -> BTreeMap<String, String> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .map(|(k, v)| (if cfg!(windows) { k.to_uppercase() } else { k }, v))
        .collect()
}

/// One harness child's environment under the C.4 policy.
pub fn build_child_env(
    parent: &BTreeMap<String, String>,
    conflict_variables: &[&str],
    self_allowed: &[&str],
) -> BTreeMap<String, String> {
    parent
        .iter()
        .filter(|(name, _)| {
            BASELINE_ALLOWLIST.contains(&name.as_str())
                || (conflict_variables.contains(&name.as_str())
                    && self_allowed.contains(&name.as_str()))
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_and_self_whitelist() {
        let parent: BTreeMap<String, String> = [
            ("PATH", "/bin"),
            ("OPENAI_API_KEY", "k"),
            ("CODEX_HOME", "/c"),
            ("RANDOM", "x"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
        let conflicts = [DEFAULT_CONFLICT_VARIABLES, &["CODEX_HOME"]].concat();
        let env = build_child_env(&parent, &conflicts, &["CODEX_HOME"]);
        assert_eq!(env.keys().collect::<Vec<_>>(), vec!["CODEX_HOME", "PATH"]);
    }
}
