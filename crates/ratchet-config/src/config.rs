//! `ratchet.yaml` (reference `ratchet.context.config`): non-secret provider
//! facts. Validation reproduces the reference's pydantic behavior — the same
//! lax coercions, the same error order (declared fields, then unknown keys,
//! then model validators) and the same `loc: message` texts — because those
//! texts reach users verbatim in `ConfigError`.

use std::path::{Path, PathBuf};

use ratchet_domain::vocab::{AgentRole, BackendType, ExecutionGrantKind, MessageType};

use crate::yaml::{self, Value};

pub const DEFAULT_AGENT_NAME: &str = "gpt";
pub const DEFAULT_MODEL: &str = "gpt-4o-mini";
const MAX_RUNNER_TIMEOUT_S: f64 = 3600.0;

/// The `ratchet.yaml` that `ratchet init` writes when none exists.
pub const DEFAULT_RATCHET_YAML: &str = "# Ratchet configuration - non-secret provider facts only (SPEC App. B.3).\n\
# API keys come from the environment; never put them in this file.\n\
agents:\n\
\x20 gpt:\n\
\x20   backend: api\n\
\x20   adapter: openai\n\
\x20   model: gpt-4o-mini\n\
# Phase 2: runner-backed adapters own their own authentication.\n\
# codex:  {backend: runner, adapter: codex_cli}\n\
# claude: {backend: runner, adapter: claude_code}\n\
# agy:    {backend: runner, adapter: antigravity_cli}\n";

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct ConfigError(pub String);

/// A runner agent's invocation profile; the type is shared with the runner
/// runtime through `ratchet-domain`.
pub use ratchet_domain::agent::RunnerOptions as RunnerAgentConfig;

#[derive(Debug, Clone, PartialEq)]
pub struct AgentConfig {
    pub backend: BackendType,
    pub adapter: String,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub runner: Option<RunnerAgentConfig>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VerificationConfig {
    pub program: String,
    pub args: Vec<String>,
    pub timeout_seconds: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalMode {
    Gated,
    Direct,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetConfig {
    pub max_fix_loops: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommunicationBudgetsConfig {
    pub max_agent_turns: i64,
    pub max_blocking_messages: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationEdgeConfig {
    pub from: AgentRole,
    pub to: AgentRole,
    /// Distinct types, in first-appearance order.
    pub types: Vec<MessageType>,
    pub blocking: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationConfig {
    pub budgets: Option<CommunicationBudgetsConfig>,
    /// `None`: unrestricted pairs. `Some(empty)`: every pair denied.
    pub edges: Option<Vec<CommunicationEdgeConfig>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RatchetConfig {
    /// Configured agents, in document order.
    pub agents: Vec<(String, AgentConfig)>,
    pub verification: Option<VerificationConfig>,
    pub reviewer: Option<String>,
    pub approval: Option<ApprovalMode>,
    pub roles: Vec<(String, String)>,
    pub communication: Option<CommunicationConfig>,
    pub budget: Option<BudgetConfig>,
}

impl RatchetConfig {
    pub fn default_config() -> RatchetConfig {
        RatchetConfig {
            agents: vec![(
                DEFAULT_AGENT_NAME.to_owned(),
                AgentConfig {
                    backend: BackendType::Api,
                    adapter: "openai".to_owned(),
                    model: Some(DEFAULT_MODEL.to_owned()),
                    base_url: None,
                    runner: None,
                },
            )],
            verification: None,
            reviewer: None,
            approval: None,
            roles: Vec::new(),
            communication: None,
            budget: None,
        }
    }

    pub fn agent(&self, name: &str) -> Option<&AgentConfig> {
        self.agents.iter().find(|(n, _)| n == name).map(|(_, a)| a)
    }
}

/// Reference `load_config`: the default config when `ratchet.yaml` is absent.
pub fn load_config(root: &Path) -> Result<RatchetConfig, ConfigError> {
    let path = root.join("ratchet.yaml");
    if !path.is_file() {
        return Ok(RatchetConfig::default_config());
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|err| ConfigError(format!("cannot read {}: {err}", path.display())))?;
    parse_config_text(&text, &path)
}

pub fn parse_config_text(text: &str, path: &Path) -> Result<RatchetConfig, ConfigError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let data = yaml::load(text)
        .map_err(|err| ConfigError(format!("{}: invalid YAML — {}", path.display(), err.0)))?;
    parse_config(&data, &path.display().to_string())
}

fn parse_config(data: &Value, source: &str) -> Result<RatchetConfig, ConfigError> {
    let Some(map) = data.as_map() else {
        return Err(ConfigError(format!(
            "{source}: expected a YAML mapping at the top level"
        )));
    };
    if !lookup(map, "agents").is_some_and(|a| a.as_map().is_some()) {
        return Err(ConfigError(format!(
            "{source}: missing 'agents:' mapping (see SPEC §13, App. B.2)"
        )));
    }
    let mut v = Validator::default();
    let config = v.ratchet_config(map);
    if v.errors.is_empty()
        && let Some(config) = config
    {
        return Ok(config);
    }
    let problems: Vec<String> = v
        .errors
        .iter()
        .map(|(loc, msg)| format!("{loc}: {msg}"))
        .collect();
    Err(ConfigError(format!(
        "{source}: invalid agent config — {}",
        problems.join("; ")
    )))
}

fn lookup<'a>(map: &'a [(Value, Value)], key: &str) -> Option<&'a Value> {
    map.iter().find_map(|(k, v)| match k {
        Value::Str(s) if s == key => Some(v),
        _ => None,
    })
}

/// pydantic's `Input should be 'a', 'b' or 'c'`.
fn expected(values: &[&str]) -> String {
    let quoted: Vec<String> = values.iter().map(|v| format!("'{v}'")).collect();
    match quoted.split_last() {
        None => "Input should be one of nothing".to_owned(),
        Some((last, [])) => format!("Input should be {last}"),
        Some((last, rest)) => format!("Input should be {} or {last}", rest.join(", ")),
    }
}

fn number_text(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{n:.0}")
    } else {
        format!("{n}")
    }
}

#[derive(Default)]
struct Validator {
    errors: Vec<(String, String)>,
}

type Loc<'a> = &'a [String];

fn join(loc: Loc<'_>) -> String {
    loc.join(".")
}

fn child(loc: Loc<'_>, part: impl Into<String>) -> Vec<String> {
    let mut out = loc.to_vec();
    out.push(part.into());
    out
}

impl Validator {
    fn err(&mut self, loc: Loc<'_>, msg: impl Into<String>) {
        self.errors.push((join(loc), msg.into()));
    }

    /// A nested model field: a mapping, or pydantic's model-type error.
    fn model<'a>(
        &mut self,
        value: &'a Value,
        loc: Loc<'_>,
        model: &str,
    ) -> Option<&'a [(Value, Value)]> {
        match value {
            Value::Map(entries) => Some(entries),
            _ => {
                self.err(
                    loc,
                    format!("Input should be a valid dictionary or instance of {model}"),
                );
                None
            }
        }
    }

    /// Unknown keys under `extra="forbid"`, reported after the declared fields.
    fn forbid_extra(&mut self, map: &[(Value, Value)], loc: Loc<'_>, declared: &[&str]) {
        for (key, _) in map {
            let known = matches!(key, Value::Str(s) if declared.contains(&s.as_str()));
            if !known {
                self.err(
                    &child(loc, key.key_text()),
                    "Extra inputs are not permitted",
                );
            }
        }
    }

    fn string(&mut self, value: &Value, loc: Loc<'_>) -> Option<String> {
        match value {
            Value::Str(s) => Some(s.clone()),
            _ => {
                self.err(loc, "Input should be a valid string");
                None
            }
        }
    }

    fn optional_string(&mut self, value: Option<&Value>, loc: Loc<'_>) -> Option<Option<String>> {
        match value {
            None | Some(Value::Null) => Some(None),
            Some(v) => self.string(v, loc).map(Some),
        }
    }

    fn required<'a>(
        &mut self,
        map: &'a [(Value, Value)],
        key: &str,
        loc: Loc<'_>,
    ) -> Option<&'a Value> {
        let value = lookup(map, key);
        if value.is_none() {
            self.err(&child(loc, key), "Field required");
        }
        value
    }

    fn string_list(&mut self, value: Option<&Value>, loc: Loc<'_>) -> Option<Vec<String>> {
        let Some(value) = value else {
            return Some(Vec::new());
        };
        let Value::Seq(items) = value else {
            self.err(loc, "Input should be a valid list");
            return None;
        };
        let mut out = Vec::new();
        let mut ok = true;
        for (i, item) in items.iter().enumerate() {
            match self.string(item, &child(loc, i.to_string())) {
                Some(s) => out.push(s),
                None => ok = false,
            }
        }
        ok.then_some(out)
    }

    /// Lax `float` with `gt` / `le` constraints.
    fn float(
        &mut self,
        value: Option<&Value>,
        loc: Loc<'_>,
        default: f64,
        gt: f64,
        le: f64,
    ) -> Option<f64> {
        let Some(value) = value else {
            return Some(default);
        };
        let number = match value {
            Value::Int(i) => *i as f64,
            Value::Float(f) => *f,
            Value::Bool(b) => f64::from(u8::from(*b)),
            Value::Str(s) => match s.trim().parse::<f64>() {
                Ok(f) => f,
                Err(_) => {
                    self.err(
                        loc,
                        "Input should be a valid number, unable to parse string as a number",
                    );
                    return None;
                }
            },
            _ => {
                self.err(loc, "Input should be a valid number");
                return None;
            }
        };
        // NaN fails both bounds, as in pydantic.
        if number.partial_cmp(&gt) != Some(std::cmp::Ordering::Greater) {
            self.err(
                loc,
                format!("Input should be greater than {}", number_text(gt)),
            );
            return None;
        }
        if !matches!(
            number.partial_cmp(&le),
            Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
        ) {
            self.err(
                loc,
                format!("Input should be less than or equal to {}", number_text(le)),
            );
            return None;
        }
        Some(number)
    }

    /// Lax `bool`.
    fn lax_bool(&mut self, value: Option<&Value>, loc: Loc<'_>, default: bool) -> Option<bool> {
        let Some(value) = value else {
            return Some(default);
        };
        let parsed = match value {
            Value::Bool(b) => Some(*b),
            Value::Int(0) => Some(false),
            Value::Int(1) => Some(true),
            Value::Int(_) => None,
            Value::Float(f) if *f == 0.0 => Some(false),
            Value::Float(f) if *f == 1.0 => Some(true),
            Value::Float(_) => None,
            Value::Str(s) => match s.to_lowercase().as_str() {
                "0" | "off" | "f" | "false" | "n" | "no" => Some(false),
                "1" | "on" | "t" | "true" | "y" | "yes" => Some(true),
                _ => None,
            },
            _ => {
                self.err(loc, "Input should be a valid boolean");
                return None;
            }
        };
        if parsed.is_none() {
            self.err(
                loc,
                "Input should be a valid boolean, unable to interpret input",
            );
        }
        parsed
    }

    fn strict_bool(&mut self, value: Option<&Value>, loc: Loc<'_>, default: bool) -> Option<bool> {
        match value {
            None => Some(default),
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => {
                self.err(loc, "Input should be a valid boolean");
                None
            }
        }
    }

    fn strict_int(
        &mut self,
        value: Option<&Value>,
        loc: Loc<'_>,
        default: i64,
        ge: i64,
        le: i64,
    ) -> Option<i64> {
        let Some(value) = value else {
            return Some(default);
        };
        let Value::Int(i) = value else {
            self.err(loc, "Input should be a valid integer");
            return None;
        };
        if *i < i128::from(ge) {
            self.err(
                loc,
                format!("Input should be greater than or equal to {ge}"),
            );
            return None;
        }
        if *i > i128::from(le) {
            self.err(loc, format!("Input should be less than or equal to {le}"));
            return None;
        }
        i64::try_from(*i).ok()
    }

    fn enumerated<E: Copy>(
        &mut self,
        value: &Value,
        loc: Loc<'_>,
        all: &[E],
        as_str: fn(E) -> &'static str,
    ) -> Option<E> {
        if let Value::Str(s) = value
            && let Some(found) = all.iter().find(|e| as_str(**e) == s)
        {
            return Some(*found);
        }
        let names: Vec<&str> = all.iter().map(|e| as_str(*e)).collect();
        self.err(loc, expected(&names));
        None
    }

    fn ratchet_config(&mut self, map: &[(Value, Value)]) -> Option<RatchetConfig> {
        let root: Vec<String> = Vec::new();
        let agents = self.agents(lookup(map, "agents"), &child(&root, "agents"));
        let verification = match lookup(map, "verification") {
            None | Some(Value::Null) => Some(None),
            Some(v) => self
                .verification(v, &child(&root, "verification"))
                .map(Some),
        };
        let reviewer = self.optional_string(lookup(map, "reviewer"), &child(&root, "reviewer"));
        let approval = match lookup(map, "approval") {
            None | Some(Value::Null) => Some(None),
            Some(v) => self.approval(v, &child(&root, "approval")).map(Some),
        };
        let roles = self.roles(lookup(map, "roles"), &child(&root, "roles"));
        let communication = match lookup(map, "communication") {
            None | Some(Value::Null) => Some(None),
            Some(v) => self
                .communication(v, &child(&root, "communication"))
                .map(Some),
        };
        let budget = match lookup(map, "budget") {
            None | Some(Value::Null) => Some(None),
            Some(v) => self.budget(v, &child(&root, "budget")).map(Some),
        };
        self.forbid_extra(
            map,
            &root,
            &[
                "agents",
                "verification",
                "reviewer",
                "approval",
                "roles",
                "communication",
                "budget",
            ],
        );
        if !self.errors.is_empty() {
            return None;
        }
        let config = RatchetConfig {
            agents: agents?,
            verification: verification?,
            reviewer: reviewer?,
            approval: approval?,
            roles: roles?,
            communication: communication?,
            budget: budget?,
        };

        // Model validators, in declaration order; the first failure wins.
        if let Some(reviewer) = &config.reviewer
            && config.agent(reviewer).is_none()
        {
            self.err(
                &root,
                format!(
                    "Value error, reviewer '{reviewer}' is not a configured agent — add it under 'agents:' first"
                ),
            );
            return None;
        }
        let known_roles: Vec<&str> = AgentRole::ALL.iter().map(|r| r.as_str()).collect();
        for (role, agent) in &config.roles {
            if AgentRole::parse(role).is_none() {
                self.err(
                    &root,
                    format!(
                        "Value error, roles: '{role}' is not a valid role address — known roles: {}",
                        known_roles.join(", ")
                    ),
                );
                return None;
            }
            if config.agent(agent).is_none() {
                self.err(
                    &root,
                    format!(
                        "Value error, roles: role '{role}' targets agent '{agent}', which is not configured under 'agents:'"
                    ),
                );
                return None;
            }
        }
        Some(config)
    }

    fn agents(
        &mut self,
        value: Option<&Value>,
        loc: Loc<'_>,
    ) -> Option<Vec<(String, AgentConfig)>> {
        let Some(Value::Map(entries)) = value else {
            self.err(loc, "Input should be a valid dictionary");
            return None;
        };
        let mut out = Vec::new();
        let mut ok = true;
        for (key, value) in entries {
            let name = key.key_text();
            let agent_loc = child(loc, name.clone());
            if !matches!(key, Value::Str(_)) {
                self.err(
                    &child(&agent_loc, "[key]"),
                    "Input should be a valid string",
                );
                ok = false;
            }
            match self.agent(value, &agent_loc) {
                Some(agent) => out.push((name, agent)),
                None => ok = false,
            }
        }
        ok.then_some(out)
    }

    fn agent(&mut self, value: &Value, loc: Loc<'_>) -> Option<AgentConfig> {
        let map = self.model(value, loc, "AgentConfig")?;
        let before = self.errors.len();
        let backend = self.required(map, "backend", loc).and_then(|v| {
            if let Value::Str(s) = v
                && let Some(parsed) = BackendType::parse(s)
            {
                return Some(parsed);
            }
            let names: Vec<&str> = BackendType::ALL.iter().map(|e| e.as_str()).collect();
            self.err(&child(loc, "backend"), expected(&names));
            None
        });
        let adapter = self
            .required(map, "adapter", loc)
            .and_then(|v| self.string(v, &child(loc, "adapter")));
        let model = self.optional_string(lookup(map, "model"), &child(loc, "model"));
        let base_url = self.optional_string(lookup(map, "base_url"), &child(loc, "base_url"));
        let runner_entry = lookup(map, "runner");
        let legacy_entry = lookup(map, "harness");
        let used_legacy_key = runner_entry.is_none() && legacy_entry.is_some();
        let runner = match (runner_entry, legacy_entry) {
            (Some(_), Some(_)) => {
                self.err(
                    loc,
                    "Value error, cannot specify both 'runner:' and 'harness:' blocks",
                );
                None
            }
            (None | Some(Value::Null), None | Some(Value::Null)) => Some(None),
            (Some(v), None) => self.runner(v, &child(loc, "runner")).map(Some),
            (None, Some(v)) => self.runner(v, &child(loc, "harness")).map(Some),
        };
        self.forbid_extra(
            map,
            loc,
            &[
                "backend", "adapter", "model", "base_url", "runner", "harness",
            ],
        );
        if self.errors.len() != before {
            return None;
        }
        let agent = AgentConfig {
            backend: backend?,
            adapter: adapter?,
            model: model?,
            base_url: base_url?,
            runner: runner?,
        };
        if agent.backend == BackendType::Api && agent.runner.is_some() {
            let block = if used_legacy_key { "harness" } else { "runner" };
            self.err(
                loc,
                format!("Value error, '{block}:' block requires 'backend: runner'"),
            );
            return None;
        }
        Some(agent)
    }

    fn runner(&mut self, value: &Value, loc: Loc<'_>) -> Option<RunnerAgentConfig> {
        let map = self.model(value, loc, "RunnerAgentConfig")?;
        let before = self.errors.len();
        let executable_path = self.optional_string(
            lookup(map, "executable_path"),
            &child(loc, "executable_path"),
        );
        let extra_args = self.string_list(lookup(map, "extra_args"), &child(loc, "extra_args"));
        let timeout_seconds = self.float(
            lookup(map, "timeout_seconds"),
            &child(loc, "timeout_seconds"),
            300.0,
            0.0,
            MAX_RUNNER_TIMEOUT_S,
        );
        let grant = match lookup(map, "grant") {
            None | Some(Value::Null) => Some(None),
            Some(v) => self
                .enumerated(
                    v,
                    &child(loc, "grant"),
                    ExecutionGrantKind::ALL,
                    ExecutionGrantKind::as_str,
                )
                .map(Some),
        };
        let auth_probe = self.lax_bool(lookup(map, "auth_probe"), &child(loc, "auth_probe"), true);
        let persist_session_ref = self.lax_bool(
            lookup(map, "persist_session_ref"),
            &child(loc, "persist_session_ref"),
            false,
        );
        self.forbid_extra(
            map,
            loc,
            &[
                "executable_path",
                "extra_args",
                "timeout_seconds",
                "grant",
                "auth_probe",
                "persist_session_ref",
            ],
        );
        if self.errors.len() != before {
            return None;
        }
        Some(RunnerAgentConfig {
            executable_path: executable_path?,
            extra_args: extra_args?,
            timeout_seconds: timeout_seconds?,
            grant: grant?,
            auth_probe: auth_probe?,
            persist_session_ref: persist_session_ref?,
        })
    }

    fn verification(&mut self, value: &Value, loc: Loc<'_>) -> Option<VerificationConfig> {
        let map = self.model(value, loc, "VerificationConfig")?;
        let before = self.errors.len();
        let program = self.required(map, "program", loc).and_then(|v| {
            let s = self.string(v, &child(loc, "program"))?;
            if s.chars().count() < 1 {
                self.err(
                    &child(loc, "program"),
                    "String should have at least 1 character",
                );
                return None;
            }
            Some(s)
        });
        let args = self.string_list(lookup(map, "args"), &child(loc, "args"));
        let timeout_seconds = self.float(
            lookup(map, "timeout_seconds"),
            &child(loc, "timeout_seconds"),
            300.0,
            0.0,
            MAX_RUNNER_TIMEOUT_S,
        );
        self.forbid_extra(map, loc, &["program", "args", "timeout_seconds"]);
        if self.errors.len() != before {
            return None;
        }
        Some(VerificationConfig {
            program: program?,
            args: args?,
            timeout_seconds: timeout_seconds?,
        })
    }

    fn approval(&mut self, value: &Value, loc: Loc<'_>) -> Option<ApprovalMode> {
        let map = self.model(value, loc, "ApprovalPolicyConfig")?;
        let before = self.errors.len();
        let mode = match lookup(map, "mode") {
            None => Some(ApprovalMode::Gated),
            Some(Value::Str(s)) if s == "gated" => Some(ApprovalMode::Gated),
            Some(Value::Str(s)) if s == "direct" => Some(ApprovalMode::Direct),
            Some(_) => {
                self.err(&child(loc, "mode"), expected(&["gated", "direct"]));
                None
            }
        };
        self.forbid_extra(map, loc, &["mode"]);
        if self.errors.len() != before {
            return None;
        }
        mode
    }

    fn roles(&mut self, value: Option<&Value>, loc: Loc<'_>) -> Option<Vec<(String, String)>> {
        let Some(value) = value else {
            return Some(Vec::new());
        };
        let Value::Map(entries) = value else {
            self.err(loc, "Input should be a valid dictionary");
            return None;
        };
        let mut out = Vec::new();
        let mut ok = true;
        for (key, value) in entries {
            let entry_loc = child(loc, key.key_text());
            let role = match key {
                Value::Str(s) => Some(s.clone()),
                _ => {
                    self.err(
                        &child(&entry_loc, "[key]"),
                        "Input should be a valid string",
                    );
                    None
                }
            };
            let agent = self.string(value, &entry_loc);
            match (role, agent) {
                (Some(role), Some(agent)) => out.push((role, agent)),
                _ => ok = false,
            }
        }
        ok.then_some(out)
    }

    fn communication(&mut self, value: &Value, loc: Loc<'_>) -> Option<CommunicationConfig> {
        let map = self.model(value, loc, "CommunicationConfig")?;
        let before = self.errors.len();
        let budgets = match lookup(map, "budgets") {
            None | Some(Value::Null) => Some(None),
            Some(v) => self
                .communication_budgets(v, &child(loc, "budgets"))
                .map(Some),
        };
        let edges = match lookup(map, "edges") {
            None | Some(Value::Null) => Some(None),
            Some(Value::Seq(items)) => {
                let edges_loc = child(loc, "edges");
                let mut out = Vec::new();
                let mut ok = true;
                for (i, item) in items.iter().enumerate() {
                    match self.edge(item, &child(&edges_loc, i.to_string())) {
                        Some(edge) => out.push(edge),
                        None => ok = false,
                    }
                }
                ok.then_some(Some(out))
            }
            Some(_) => {
                self.err(&child(loc, "edges"), "Input should be a valid list");
                None
            }
        };
        self.forbid_extra(map, loc, &["budgets", "edges"]);
        if self.errors.len() != before {
            return None;
        }
        let config = CommunicationConfig {
            budgets: budgets?,
            edges: edges?,
        };
        if let Some(edges) = &config.edges {
            let mut seen = Vec::new();
            for edge in edges {
                let pair = (edge.from, edge.to);
                if seen.contains(&pair) {
                    self.err(
                        loc,
                        format!(
                            "Value error, duplicate communication edge '{}' -> '{}'",
                            edge.from, edge.to
                        ),
                    );
                    return None;
                }
                seen.push(pair);
            }
        }
        Some(config)
    }

    fn communication_budgets(
        &mut self,
        value: &Value,
        loc: Loc<'_>,
    ) -> Option<CommunicationBudgetsConfig> {
        let map = self.model(value, loc, "CommunicationBudgetsConfig")?;
        let before = self.errors.len();
        let max_agent_turns = self.strict_int(
            lookup(map, "max_agent_turns"),
            &child(loc, "max_agent_turns"),
            16,
            1,
            1000,
        );
        let max_blocking_messages = self.strict_int(
            lookup(map, "max_blocking_messages"),
            &child(loc, "max_blocking_messages"),
            3,
            0,
            1000,
        );
        self.forbid_extra(map, loc, &["max_agent_turns", "max_blocking_messages"]);
        if self.errors.len() != before {
            return None;
        }
        Some(CommunicationBudgetsConfig {
            max_agent_turns: max_agent_turns?,
            max_blocking_messages: max_blocking_messages?,
        })
    }

    fn edge(&mut self, value: &Value, loc: Loc<'_>) -> Option<CommunicationEdgeConfig> {
        let map = self.model(value, loc, "CommunicationEdgeConfig")?;
        let before = self.errors.len();
        let from = self.required(map, "from", loc).and_then(|v| {
            self.enumerated(v, &child(loc, "from"), AgentRole::ALL, AgentRole::as_str)
        });
        let to = self
            .required(map, "to", loc)
            .and_then(|v| self.enumerated(v, &child(loc, "to"), AgentRole::ALL, AgentRole::as_str));
        let types = self.required(map, "types", loc).and_then(|v| {
            let types_loc = child(loc, "types");
            let Value::Seq(items) = v else {
                self.err(&types_loc, "Input should be a valid frozenset");
                return None;
            };
            let mut out: Vec<MessageType> = Vec::new();
            let mut ok = true;
            for (i, item) in items.iter().enumerate() {
                match self.enumerated(
                    item,
                    &child(&types_loc, i.to_string()),
                    MessageType::ALL,
                    MessageType::as_str,
                ) {
                    Some(t) if !out.contains(&t) => out.push(t),
                    Some(_) => {}
                    None => ok = false,
                }
            }
            ok.then_some(out)
        });
        let blocking = self.strict_bool(lookup(map, "blocking"), &child(loc, "blocking"), false);
        self.forbid_extra(map, loc, &["from", "to", "types", "blocking"]);
        if self.errors.len() != before {
            return None;
        }
        let edge = CommunicationEdgeConfig {
            from: from?,
            to: to?,
            types: types?,
            blocking: blocking?,
        };
        let problem = if edge.types.is_empty() {
            Some("communication edge types must not be empty".to_owned())
        } else if edge.from == edge.to {
            Some(format!(
                "communication edge '{}' -> '{}' is a self-send",
                edge.from, edge.to
            ))
        } else if edge.types.contains(&MessageType::System) {
            Some("communication edges may not permit system messages".to_owned())
        } else if edge.blocking && !edge.types.iter().any(|t| t.is_blocking_capable()) {
            Some("blocking: true requires at least one blocking-capable message type".to_owned())
        } else {
            None
        };
        if let Some(problem) = problem {
            self.err(loc, format!("Value error, {problem}"));
            return None;
        }
        Some(edge)
    }

    fn budget(&mut self, value: &Value, loc: Loc<'_>) -> Option<BudgetConfig> {
        let map = self.model(value, loc, "BudgetConfig")?;
        let before = self.errors.len();
        let max_fix_loops = self.strict_int(
            lookup(map, "max_fix_loops"),
            &child(loc, "max_fix_loops"),
            3,
            0,
            100,
        );
        self.forbid_extra(map, loc, &["max_fix_loops"]);
        if self.errors.len() != before {
            return None;
        }
        Some(BudgetConfig {
            max_fix_loops: max_fix_loops?,
        })
    }
}

/// The path `load_config` reads, for messages that name it.
pub fn config_path(root: &Path) -> PathBuf {
    root.join("ratchet.yaml")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<RatchetConfig, ConfigError> {
        parse_config_text(text, Path::new("ratchet.yaml"))
    }

    #[test]
    fn default_yaml_parses_to_default_config() {
        assert_eq!(
            parse(DEFAULT_RATCHET_YAML).expect("parse"),
            RatchetConfig::default_config()
        );
    }

    #[test]
    fn runner_agent_with_defaults() {
        let config = parse(
            "agents:\n  codex:\n    backend: runner\n    adapter: codex_cli\n    runner:\n      grant: read_only\n",
        )
        .expect("parse");
        let runner = config
            .agent("codex")
            .and_then(|a| a.runner.clone())
            .expect("runner");
        assert_eq!(runner.timeout_seconds, 300.0);
        assert_eq!(runner.grant, Some(ExecutionGrantKind::ReadOnly));
        assert!(runner.auth_probe);
    }

    #[test]
    fn legacy_harness_alias_parses_identically_to_runner() {
        let modern = parse(
            "agents:\n  codex:\n    backend: runner\n    adapter: codex_cli\n    runner:\n      grant: read_only\n",
        )
        .expect("modern");
        let legacy = parse(
            "agents:\n  codex:\n    backend: harness\n    adapter: codex_cli\n    harness:\n      grant: read_only\n",
        )
        .expect("legacy");
        assert_eq!(legacy, modern);

        let err = parse(
            "agents:\n  codex:\n    backend: runner\n    adapter: codex_cli\n    runner: {}\n    harness: {}\n",
        )
        .expect_err("duplicate runner/harness block");
        assert_eq!(
            err.0,
            "ratchet.yaml: invalid agent config — agents.codex: Value error, cannot specify both 'runner:' and 'harness:' blocks"
        );

        let err =
            parse("agents:\n  gpt:\n    backend: api\n    adapter: openai\n    harness: {}\n")
                .expect_err("api with legacy harness block");
        assert_eq!(
            err.0,
            "ratchet.yaml: invalid agent config — agents.gpt: Value error, 'harness:' block requires 'backend: runner'"
        );
    }

    #[test]
    fn errors_follow_pydantic_order_and_wording() {
        let err = parse(
            "agents:\n  gpt:\n    backend: cloud\n    extra: 1\n    runner:\n      timeout_seconds: 0\nsurprise: true\n",
        )
        .expect_err("invalid");
        assert_eq!(
            err.0,
            "ratchet.yaml: invalid agent config — \
             agents.gpt.backend: Input should be 'api' or 'runner'; \
             agents.gpt.adapter: Field required; \
             agents.gpt.runner.timeout_seconds: Input should be greater than 0; \
             agents.gpt.extra: Extra inputs are not permitted; \
             surprise: Extra inputs are not permitted"
        );
    }

    #[test]
    fn model_validator_messages() {
        let err = parse("agents:\n  gpt:\n    backend: api\n    adapter: openai\n    runner: {}\n")
            .expect_err("invalid");
        assert_eq!(
            err.0,
            "ratchet.yaml: invalid agent config — agents.gpt: Value error, 'runner:' block requires 'backend: runner'"
        );
        let err = parse("agents:\n  gpt: {backend: api, adapter: openai}\nreviewer: nobody\n")
            .expect_err("invalid");
        assert_eq!(
            err.0,
            "ratchet.yaml: invalid agent config — : Value error, reviewer 'nobody' is not a configured agent — add it under 'agents:' first"
        );
    }

    /// Expected texts captured from the reference's pydantic validation.
    #[test]
    fn nested_errors_match_reference() {
        let cases = [
            (
                "agents:\n  c:\n    backend: runner\n    adapter: x\n    runner:\n      auth_probe: maybe\n      timeout_seconds: abc\n      extra_args: [1, a]\n      grant: all\n",
                "ratchet.yaml: invalid agent config — agents.c.runner.extra_args.0: Input should be a valid string; agents.c.runner.timeout_seconds: Input should be a valid number, unable to parse string as a number; agents.c.runner.grant: Input should be 'read_only', 'workspace_write' or 'workspace_write_network'; agents.c.runner.auth_probe: Input should be a valid boolean, unable to interpret input",
            ),
            (
                "agents:\n  c: {backend: api, adapter: a}\nbudget: {max_fix_loops: 1.5}\ncommunication:\n  edges:\n    - {from: planner, to: planner, types: [note]}\n",
                "ratchet.yaml: invalid agent config — communication.edges.0: Value error, communication edge 'planner' -> 'planner' is a self-send; budget.max_fix_loops: Input should be a valid integer",
            ),
            (
                "agents:\n  c: {backend: api, adapter: a}\ncommunication:\n  budgets: {max_agent_turns: 0}\n  edges: [{from: planner, to: critic, types: [], blocking: 1}]\n",
                "ratchet.yaml: invalid agent config — communication.budgets.max_agent_turns: Input should be greater than or equal to 1; communication.edges.0.blocking: Input should be a valid boolean",
            ),
            (
                "agents:\n  c: {backend: runner, adapter: a, runner: {timeout_seconds: true, auth_probe: 2, persist_session_ref: 1.0}}\n",
                "ratchet.yaml: invalid agent config — agents.c.runner.auth_probe: Input should be a valid boolean, unable to interpret input",
            ),
        ];
        for (text, message) in cases {
            assert_eq!(parse(text).expect_err(text).0, message);
        }
    }

    #[test]
    fn shape_errors() {
        assert_eq!(
            parse("").expect_err("empty").0,
            "ratchet.yaml: expected a YAML mapping at the top level"
        );
        assert_eq!(
            parse("agents: []\n").expect_err("list").0,
            "ratchet.yaml: missing 'agents:' mapping (see SPEC §13, App. B.2)"
        );
    }
}
