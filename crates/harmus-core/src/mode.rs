//! Development modes: named working styles with enforced behaviour.
//!
//! A mode is not a prompt. Each mode resolves to a [`ModePolicy`] that the
//! agent loop and the tools enforce:
//!
//! - which built-in tools are offered and executable;
//! - whether files may be written at all, and whether writes are limited to
//!   test files;
//! - whether shell commands that change state are refused;
//! - whether a plan is required before the task can be reported complete;
//! - whether verification evidence is required before a success claim;
//! - how many files must be read before the first write (research and debug
//!   modes must look before they change anything).
//!
//! Configuration may relax a mode, but never silently: every override is
//! recorded on the policy and reported by `harmus modes`.

use crate::config::Config;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// The named working modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Architect,
    Coding,
    Debug,
    Review,
    Research,
    Refactor,
    Test,
}

impl Mode {
    pub const ALL: &'static [Mode] = &[
        Mode::Architect,
        Mode::Coding,
        Mode::Debug,
        Mode::Review,
        Mode::Research,
        Mode::Refactor,
        Mode::Test,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Architect => "architect",
            Mode::Coding => "coding",
            Mode::Debug => "debug",
            Mode::Review => "review",
            Mode::Research => "research",
            Mode::Refactor => "refactor",
            Mode::Test => "test",
        }
    }

    pub fn parse(raw: &str) -> Option<Mode> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "architect" | "architecture" | "plan" => Some(Mode::Architect),
            "coding" | "code" | "implement" | "implementation" | "" => Some(Mode::Coding),
            "debug" | "fix" | "diagnose" => Some(Mode::Debug),
            "review" => Some(Mode::Review),
            "research" | "explore" | "investigate" => Some(Mode::Research),
            "refactor" => Some(Mode::Refactor),
            "test" | "tests" | "testing" => Some(Mode::Test),
            _ => None,
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Mode::Architect => {
                "Investigate the codebase and produce an implementation plan. Read-only; a plan is required."
            }
            Mode::Coding => "Implement the request. Full tool set; verification runs after changes.",
            Mode::Debug => {
                "Reproduce a failure, find the root cause, then fix it. A command must run before the first edit, and a fix needs passing checks."
            }
            Mode::Review => {
                "Review existing code and report actionable problems. Read-only; files are never changed."
            }
            Mode::Research => {
                "Answer questions about the repository or a technology. Read-only; source references must come from real files."
            }
            Mode::Refactor => {
                "Change structure without changing behaviour. Writes are allowed but checks must pass before the task is complete."
            }
            Mode::Test => {
                "Write, run, and diagnose tests. Writes are limited to test files, and checks must pass."
            }
        }
    }

    /// Tools this mode offers. `update_plan` is included wherever a plan can
    /// help; write tools are only in modes that may change files.
    pub fn allowed_tools(self) -> &'static [&'static str] {
        const READ_ONLY: &[&str] = &[
            "read",
            "glob",
            "grep",
            "ls",
            "git",
            "find_symbol",
            "project",
            "diagnostics",
            "memory",
            "skill",
        ];
        const READ_WRITE: &[&str] = &[
            "read",
            "write",
            "edit",
            "apply_patch",
            "bash",
            "glob",
            "grep",
            "ls",
            "git",
            "diagnostics",
            "find_symbol",
            "project",
            "test",
            "verify",
            "update_plan",
            "skill",
            "memory",
            "delegate",
        ];
        match self {
            Mode::Architect => &[
                "read",
                "glob",
                "grep",
                "ls",
                "git",
                "find_symbol",
                "project",
                "diagnostics",
                "memory",
                "skill",
                "update_plan",
            ],
            Mode::Coding => READ_WRITE,
            Mode::Debug => READ_WRITE,
            Mode::Review => READ_ONLY,
            Mode::Research => READ_ONLY,
            Mode::Refactor => READ_WRITE,
            Mode::Test => READ_WRITE,
        }
    }

    pub fn write_scope(self) -> WriteScope {
        match self {
            Mode::Architect | Mode::Review | Mode::Research => WriteScope::None,
            Mode::Test => WriteScope::TestsOnly,
            Mode::Coding | Mode::Debug | Mode::Refactor => WriteScope::All,
        }
    }

    /// Modes that may only change files must prove the change is safe.
    pub fn requires_verification(self) -> bool {
        matches!(self, Mode::Debug | Mode::Refactor | Mode::Test)
    }

    pub fn requires_plan(self) -> bool {
        matches!(self, Mode::Architect)
    }

    /// Files that must be read before the first write.
    pub fn read_before_write(self) -> usize {
        match self {
            Mode::Research => 2,
            Mode::Debug => 1,
            _ => 0,
        }
    }

    /// Debug mode must observe the failure before changing code.
    pub fn requires_command_before_write(self) -> bool {
        matches!(self, Mode::Debug)
    }

    /// Read-only modes refuse shell commands that change state.
    pub fn shell_read_only(self) -> bool {
        matches!(self, Mode::Architect | Mode::Review | Mode::Research)
    }

    /// Plugin and MCP tools have unknown side effects, so read-only modes do
    /// not offer them. A user who needs them in a read-only mode can allow
    /// them explicitly in the mode override.
    pub fn allows_external_tools(self) -> bool {
        self.write_scope() != WriteScope::None
    }

    pub fn instructions(self) -> &'static str {
        match self {
            Mode::Architect => {
                "You are in architect mode. Investigate before you propose anything. Read the relevant code, then record a plan with the `update_plan` tool: concrete steps, the files each step touches, and the risks. You cannot change files in this mode. Do not claim the work is implemented; the deliverable is a plan grounded in real code."
            }
            Mode::Coding => {
                "You are in coding mode. Make the change the user asked for with the smallest correct edit, then verify it. Read a file before you edit it. Do not stop at a description of the change."
            }
            Mode::Debug => {
                "You are in debug mode. Reproduce the failure with a command before you change code, state the root cause you believe you found, fix that cause (not the symptom), and run the check that failed. If you cannot reproduce the failure, say so and report what you tried instead of guessing."
            }
            Mode::Review => {
                "You are in review mode. Read the code and report concrete, actionable problems with file and line references. You cannot change files. Do not report style preferences as defects. If you find nothing wrong, say that plainly."
            }
            Mode::Research => {
                "You are in research mode. Answer from the repository and from real command output. Cite files and line numbers that you actually read; never invent a reference. You cannot change files. Say what you could not determine."
            }
            Mode::Refactor => {
                "You are in refactor mode. Preserve behaviour exactly while improving structure. Do not add features. Run the checks before and after the change and report both results."
            }
            Mode::Test => {
                "You are in test mode. Write tests that would fail without the behaviour under test, run them, and explain any failure you find. You may only write test files; source changes belong to a coding session."
            }
        }
    }
}

/// How much of the workspace a mode may write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WriteScope {
    /// No writes at all.
    None,
    /// Only files the repository recognises as tests.
    TestsOnly,
    /// Anywhere inside the workspace.
    All,
}

impl WriteScope {
    pub fn as_str(self) -> &'static str {
        match self {
            WriteScope::None => "none",
            WriteScope::TestsOnly => "tests-only",
            WriteScope::All => "all",
        }
    }

    /// True when the scope allows writing at least some files.
    pub fn allows_any(self) -> bool {
        !matches!(self, WriteScope::None)
    }

    pub fn parse(raw: &str) -> Option<WriteScope> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "read-only" | "readonly" => Some(WriteScope::None),
            "tests" | "tests-only" | "test-only" => Some(WriteScope::TestsOnly),
            "all" | "any" | "write" => Some(WriteScope::All),
            _ => None,
        }
    }
}

/// User overrides for one mode, read from `modes.<name>` in the settings file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModeOverrides {
    /// Replace the mode's write scope (`none`, `tests-only`, `all`).
    pub write_scope: Option<WriteScope>,
    /// Require passing verification before a success claim.
    pub require_verification: Option<bool>,
    /// Require a plan before a success claim.
    pub require_plan: Option<bool>,
    /// Files that must be read before the first write.
    pub read_before_write: Option<usize>,
    /// Extra tools this mode may use.
    pub tools: Vec<String>,
    /// Tools this mode must not use.
    pub deny_tools: Vec<String>,
    /// Offer plugin and MCP tools in a read-only mode.
    pub allow_external_tools: Option<bool>,
    /// Additional instructions appended to the mode's guidance.
    pub instructions: Option<String>,
}

/// The effective policy for one run.
#[derive(Debug, Clone)]
pub struct ModePolicy {
    pub mode: Mode,
    tools: BTreeSet<String>,
    denied: BTreeSet<String>,
    pub writes: WriteScope,
    pub require_verification: bool,
    pub require_plan: bool,
    pub read_before_write: usize,
    pub require_command_before_write: bool,
    pub shell_read_only: bool,
    pub allow_external_tools: bool,
    pub instructions: String,
    /// Names of the overrides that took effect, for reporting.
    pub overrides: Vec<String>,
}

impl ModePolicy {
    /// Resolve the mode from configuration, applying any overrides.
    pub fn from_config(config: &Config) -> Result<ModePolicy, String> {
        let mode = match config.mode.as_deref() {
            None => Mode::Coding,
            Some(raw) => Mode::parse(raw).ok_or_else(|| {
                format!(
                    "unknown mode `{raw}`; valid modes are: {}",
                    Mode::ALL
                        .iter()
                        .map(|m| m.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?,
        };
        Ok(ModePolicy::resolve(mode, config))
    }

    /// Resolve one mode with the configured overrides.
    pub fn resolve(mode: Mode, config: &Config) -> ModePolicy {
        let mut tools: BTreeSet<String> = mode
            .allowed_tools()
            .iter()
            .map(|name| name.to_string())
            .collect();
        let mut policy = ModePolicy {
            mode,
            tools: tools.clone(),
            denied: BTreeSet::new(),
            writes: mode.write_scope(),
            require_verification: mode.requires_verification(),
            require_plan: mode.requires_plan(),
            read_before_write: mode.read_before_write(),
            require_command_before_write: mode.requires_command_before_write(),
            shell_read_only: mode.shell_read_only(),
            allow_external_tools: mode.allows_external_tools(),
            instructions: mode.instructions().to_string(),
            overrides: Vec::new(),
        };
        let Some(overrides) = config.modes.get(mode.as_str()) else {
            return policy;
        };
        if let Some(scope) = overrides.write_scope {
            policy.writes = scope;
            policy.overrides.push("writeScope".into());
        }
        if let Some(required) = overrides.require_verification {
            policy.require_verification = required;
            policy.overrides.push("requireVerification".into());
        }
        if let Some(required) = overrides.require_plan {
            policy.require_plan = required;
            policy.overrides.push("requirePlan".into());
        }
        if let Some(read) = overrides.read_before_write {
            policy.read_before_write = read;
            policy.overrides.push("readBeforeWrite".into());
        }
        if !overrides.tools.is_empty() {
            for name in &overrides.tools {
                tools.insert(name.clone());
            }
            policy.overrides.push("tools".into());
        }
        for name in &overrides.deny_tools {
            tools.remove(name);
            policy.denied.insert(name.clone());
        }
        if !overrides.deny_tools.is_empty() {
            policy.overrides.push("denyTools".into());
        }
        if let Some(allow) = overrides.allow_external_tools {
            policy.allow_external_tools = allow;
            policy.overrides.push("allowExternalTools".into());
        }
        if let Some(extra) = &overrides.instructions {
            policy.instructions.push_str("\n\n");
            policy.instructions.push_str(extra);
            policy.overrides.push("instructions".into());
        }
        policy.tools = tools;
        policy
    }

    pub fn allows_tool(&self, name: &str) -> bool {
        self.tools.contains(name) && !self.denied.contains(name)
    }

    /// Plugin and MCP tools are offered in write modes unless the mode denies
    /// them; read-only modes need an explicit opt-in.
    pub fn allows_external(&self, name: &str) -> bool {
        self.allow_external_tools && !self.denied.contains(name)
    }

    pub fn tool_names(&self) -> Vec<String> {
        self.tools.iter().cloned().collect()
    }

    /// Whether the mode may create or change this workspace-relative path.
    pub fn check_write(&self, rel_path: &str) -> Result<(), String> {
        match self.writes {
            WriteScope::All => Ok(()),
            WriteScope::None => Err(format!(
                "mode `{}` does not change files ({rel_path} was not written). Switch mode with `--mode coding` or `/mode coding` to make edits.",
                self.mode.as_str()
            )),
            WriteScope::TestsOnly => {
                if crate::repo::is_test_file(std::path::Path::new(rel_path)) {
                    Ok(())
                } else {
                    Err(format!(
                        "mode `{}` only writes test files; `{rel_path}` is not one. Switch to `--mode coding` to change source files.",
                        self.mode.as_str()
                    ))
                }
            }
        }
    }

    /// Read-only modes refuse shell commands that change state. Everything
    /// else still goes through the normal approval policy.
    pub fn check_shell(&self, command: &str) -> Result<(), String> {
        if !self.shell_read_only {
            return Ok(());
        }
        if let Some(reason) = crate::security::destructive_reason(command) {
            return Err(format!(
                "mode `{}` is read-only and refuses this command ({reason})",
                self.mode.as_str()
            ));
        }
        if let Some(reason) = crate::security::side_effect_reason(command) {
            return Err(format!(
                "mode `{}` is read-only and refuses this command ({reason})",
                self.mode.as_str()
            ));
        }
        Ok(())
    }

    /// The guidance appended to the system prompt.
    pub fn directive(&self) -> String {
        let mut text = format!(
            "## Development mode: {}\n\n{}\n",
            self.mode.as_str(),
            self.instructions
        );
        text.push_str(&format!(
            "\nMode policy: tools [{}]; writes {}; verification {}; plan {}.\n",
            self.tool_names().join(", "),
            self.writes.as_str(),
            if self.require_verification {
                "required before completion"
            } else {
                "automatic"
            },
            if self.require_plan {
                "required before completion"
            } else {
                "optional"
            }
        ));
        if !self.overrides.is_empty() {
            text.push_str(&format!(
                "Configured overrides: {}.\n",
                self.overrides.join(", ")
            ));
        }
        text
    }

    pub fn to_json(&self) -> Value {
        json!({
            "mode": self.mode.as_str(),
            "description": self.mode.description(),
            "tools": self.tool_names(),
            "writes": self.writes.as_str(),
            "requireVerification": self.require_verification,
            "requirePlan": self.require_plan,
            "readBeforeWrite": self.read_before_write,
            "requireCommandBeforeWrite": self.require_command_before_write,
            "shellReadOnly": self.shell_read_only,
            "allowExternalTools": self.allow_external_tools,
            "overrides": self.overrides,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(mode: Mode) -> ModePolicy {
        ModePolicy::resolve(mode, &Config::default())
    }

    #[test]
    fn every_mode_parses_and_round_trips() {
        for mode in Mode::ALL {
            assert_eq!(Mode::parse(mode.as_str()), Some(*mode));
            assert!(!mode.description().is_empty());
            assert!(!mode.instructions().is_empty());
        }
        assert_eq!(Mode::parse("  REVIEW "), Some(Mode::Review));
        assert_eq!(Mode::parse("nonsense"), None);
    }

    #[test]
    fn read_only_modes_refuse_writes_and_write_tools() {
        for mode in [Mode::Architect, Mode::Review, Mode::Research] {
            let policy = policy(mode);
            assert_eq!(policy.writes, WriteScope::None);
            assert!(!policy.allows_tool("write"));
            assert!(!policy.allows_tool("edit"));
            assert!(!policy.allows_tool("apply_patch"));
            assert!(!policy.allows_tool("bash") || policy.shell_read_only);
            assert!(policy.check_write("src/main.rs").is_err());
            assert!(!policy.allow_external_tools);
        }
    }

    #[test]
    fn coding_mode_offers_every_write_tool() {
        let policy = policy(Mode::Coding);
        for tool in [
            "read",
            "write",
            "edit",
            "apply_patch",
            "bash",
            "test",
            "verify",
        ] {
            assert!(policy.allows_tool(tool), "{tool} should be offered");
        }
        assert!(policy.check_write("src/main.rs").is_ok());
        assert!(!policy.require_verification);
        assert!(!policy.require_plan);
    }

    #[test]
    fn test_mode_only_writes_test_files() {
        let policy = policy(Mode::Test);
        assert_eq!(policy.writes, WriteScope::TestsOnly);
        assert!(policy.check_write("src/lib_test.rs").is_ok());
        assert!(policy.check_write("tests/integration.rs").is_ok());
        assert!(policy.check_write("src/lib.rs").is_err());
        assert!(policy.require_verification);
    }

    #[test]
    fn architect_requires_a_plan_and_debug_requires_reproduction() {
        assert!(policy(Mode::Architect).require_plan);
        assert!(!policy(Mode::Coding).require_plan);
        let debug = policy(Mode::Debug);
        assert!(debug.require_command_before_write);
        assert_eq!(debug.read_before_write, 1);
        assert!(debug.require_verification);
    }

    #[test]
    fn read_only_modes_refuse_mutating_shell_commands() {
        let review = policy(Mode::Review);
        assert!(review.check_shell("git diff HEAD~1").is_ok());
        assert!(review.check_shell("rm -rf build").is_err());
        assert!(review.check_shell("git commit -m x").is_err());
        assert!(policy(Mode::Coding).check_shell("rm -rf build").is_ok());
    }

    #[test]
    fn overrides_are_applied_and_reported() {
        let mut config = Config {
            mode: Some("review".into()),
            ..Default::default()
        };
        config.modes.insert(
            "review".into(),
            ModeOverrides {
                write_scope: Some(WriteScope::TestsOnly),
                require_verification: Some(true),
                tools: vec!["write".into()],
                deny_tools: vec!["bash".into()],
                instructions: Some("Report findings in a table.".into()),
                ..ModeOverrides::default()
            },
        );
        let policy = ModePolicy::from_config(&config).unwrap();
        assert_eq!(policy.writes, WriteScope::TestsOnly);
        assert!(policy.require_verification);
        assert!(policy.allows_tool("write"));
        assert!(!policy.allows_tool("bash"));
        assert!(policy.instructions.contains("Report findings"));
        for expected in ["writeScope", "requireVerification", "tools", "denyTools"] {
            assert!(policy.overrides.iter().any(|o| o == expected), "{expected}");
        }
    }

    #[test]
    fn an_unknown_mode_is_an_error_not_a_fallback() {
        let config = Config {
            mode: Some("vibes".into()),
            ..Default::default()
        };
        let error = ModePolicy::from_config(&config).unwrap_err();
        assert!(error.contains("vibes"));
        assert!(error.contains("coding"));
    }

    #[test]
    fn the_directive_states_the_enforced_policy() {
        let text = policy(Mode::Test).directive();
        assert!(text.contains("Development mode: test"));
        assert!(text.contains("writes tests-only"));
        assert!(text.contains("verification required"));
    }
}
