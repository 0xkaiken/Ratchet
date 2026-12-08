//! String-valued vocabularies shared with the reference implementation.
//! Declaration order is significant: it is the order the reference lists
//! allowed values in error messages.

/// Declares a string enum with `ALL`, `as_str` and `parse`.
macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $value:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $value),+
                }
            }

            pub fn parse(value: &str) -> Option<$name> {
                match value {
                    $($value => Some($name::$variant),)+
                    _ => None,
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

pub(crate) use string_enum;

/// Execution family of an agent (SPEC App. B.2).
/// Accepts `"harness"` as a backward-compatibility alias when parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BackendType {
    Api,
    Runner,
}

impl BackendType {
    pub const ALL: &'static [BackendType] = &[BackendType::Api, BackendType::Runner];

    pub fn as_str(self) -> &'static str {
        match self {
            BackendType::Api => "api",
            BackendType::Runner => "runner",
        }
    }

    pub fn parse(value: &str) -> Option<BackendType> {
        match value {
            "api" => Some(BackendType::Api),
            "runner" | "harness" => Some(BackendType::Runner),
            _ => None,
        }
    }
}

impl std::fmt::Display for BackendType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

string_enum! {
    /// Role vocabulary (SPEC §8).
    AgentRole {
        Planner = "planner",
        Architect = "architect",
        Implementer = "implementer",
        Reviewer = "reviewer",
        AdversarialReviewer = "adversarial_reviewer",
        Critic = "critic",
        Researcher = "researcher",
        DomainExpert = "domain_expert",
        RepositoryExpert = "repository_expert",
        Moderator = "moderator",
        Participant = "participant",
    }
}

string_enum! {
    /// Dangerous-capability grant tiers for a runner run (SPEC App. C.5).
    ExecutionGrantKind {
        ReadOnly = "read_only",
        WorkspaceWrite = "workspace_write",
        WorkspaceWriteNetwork = "workspace_write_network",
    }
}

string_enum! {
    /// Declared runner capabilities (SPEC App. C.3).
    RunnerCapability {
        StructuredOutput = "structured_output",
        ReadOnlyAccess = "read_only_access",
        WorkspaceWrite = "workspace_write",
        ShellExecution = "shell_execution",
        GitOperations = "git_operations",
        ToolEventStream = "tool_event_stream",
        ApprovalEventStream = "approval_event_stream",
        SessionResume = "session_resume",
        ModelSelection = "model_selection",
        ResolvedModelReporting = "resolved_model_reporting",
        TokenUsageReporting = "token_usage_reporting",
        DiffReporting = "diff_reporting",
        NetworkAccess = "network_access",
    }
}

string_enum! {
    /// Conversation-bus message types (SPEC §9, App. D.5).
    MessageType {
        Opinion = "opinion",
        Challenge = "challenge",
        Rebuttal = "rebuttal",
        FinalPosition = "final_position",
        Synthesis = "synthesis",
        ReviewFinding = "review_finding",
        ClarificationRequest = "clarification_request",
        ClarificationResponse = "clarification_response",
        Proposal = "proposal",
        Note = "note",
        System = "system",
    }
}

impl MessageType {
    /// Types that may carry `blocking: true` (reference `BLOCKING_CAPABLE_TYPES`).
    pub fn is_blocking_capable(self) -> bool {
        matches!(
            self,
            MessageType::ClarificationRequest
                | MessageType::Challenge
                | MessageType::Proposal
                | MessageType::ReviewFinding
        )
    }
}

string_enum! {
    /// Task lifecycle states (SPEC §6).
    TaskState {
        Created = "created",
        ContextReady = "context_ready",
        PlanReady = "plan_ready",
        Implementing = "implementing",
        Implemented = "implemented",
        Verifying = "verifying",
        Reviewing = "reviewing",
        ApprovalRequired = "approval_required",
        Done = "done",
    }
}

string_enum! {
    /// Evidence kinds that gate transitions (SPEC §6, App. A.1).
    EvidenceKind {
        ContextCollected = "context_collected",
        PlanProduced = "plan_produced",
        ImplementationProduced = "implementation_produced",
        TestsPassed = "tests_passed",
        ReviewPassed = "review_passed",
        ApprovalGranted = "approval_granted",
        NoPendingApprovals = "no_pending_approvals",
    }
}

string_enum! {
    /// Tool-level actions (SPEC §17/§18).
    Action {
        ReadFiles = "read_files",
        EditFiles = "edit_files",
        RunTests = "run_tests",
        InstallDependencies = "install_dependencies",
        RunMigrations = "run_migrations",
        GitCommit = "git_commit",
        GitPush = "git_push",
        CreatePr = "create_pr",
        MergePr = "merge_pr",
        DestructiveShell = "destructive_shell",
    }
}

string_enum! {
    ApprovalStatus { Pending = "pending", Approved = "approved", Rejected = "rejected" }
}

/// Workspace-local, case-insensitive Room name key: NFKC, then full Unicode
/// case folding (Python `unicodedata.normalize("NFKC", name).casefold()`).
pub fn room_name_key(name: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let normalized: String = name.nfkc().collect();
    caseless::default_case_fold_str(&normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_name_key_folds_like_python_casefold() {
        assert_eq!(room_name_key("Straße"), "strasse");
        assert_eq!(room_name_key("ＡＢＣ"), "abc");
        assert_eq!(room_name_key("İş"), "i\u{307}ş");
    }

    #[test]
    fn enums_round_trip() {
        for role in AgentRole::ALL {
            assert_eq!(AgentRole::parse(role.as_str()), Some(*role));
        }
        assert_eq!(BackendType::parse("api"), Some(BackendType::Api));
        assert_eq!(BackendType::parse("runner"), Some(BackendType::Runner));
        assert_eq!(BackendType::parse("harness"), Some(BackendType::Runner));
        assert_eq!(BackendType::Runner.as_str(), "runner");
        assert_eq!(BackendType::parse("API"), None);
    }
}
