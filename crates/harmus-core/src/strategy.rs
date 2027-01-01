//! Adaptive execution strategy.
//!
//! Harmus does not run every request the same way. A one-line question is
//! answered directly; a change to authentication gets verified before and
//! after; an unfamiliar codebase is researched before anything is written; a
//! large multi-part request is planned; and a request that can be split into
//! independent work can be handed to the orchestrator.
//!
//! Selection is deterministic and explainable: [`choose`] returns the strategy
//! together with the signals that produced it, and the agent loop reports that
//! reason instead of silently behaving differently. A strategy is not a
//! promise: when the first approach fails, [`escalate`] moves the run to a
//! stronger strategy, at most a configured number of times.

use crate::config::Config;
use crate::mode::Mode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// How one request is executed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Strategy {
    /// Go straight to the work. No planning overhead.
    Direct,
    /// Produce a plan first and keep it current.
    Planned,
    /// Split the work across specialized agents through the orchestrator.
    Orchestrated,
    /// Read the relevant code before changing anything.
    ResearchFirst,
    /// Establish a baseline and prove the change with checks.
    VerifyFirst,
}

impl Strategy {
    pub const ALL: &'static [Strategy] = &[
        Strategy::Direct,
        Strategy::Planned,
        Strategy::Orchestrated,
        Strategy::ResearchFirst,
        Strategy::VerifyFirst,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Strategy::Direct => "direct",
            Strategy::Planned => "planned",
            Strategy::Orchestrated => "orchestrated",
            Strategy::ResearchFirst => "research-first",
            Strategy::VerifyFirst => "verify-first",
        }
    }

    pub fn parse(raw: &str) -> Option<Strategy> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "direct" | "none" => Some(Strategy::Direct),
            "planned" | "plan" => Some(Strategy::Planned),
            "orchestrated" | "orchestrate" | "multi-agent" => Some(Strategy::Orchestrated),
            "research-first" | "research" | "explore" => Some(Strategy::ResearchFirst),
            "verify-first" | "verify" => Some(Strategy::VerifyFirst),
            _ => None,
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Strategy::Direct => "work directly; no planning phase",
            Strategy::Planned => "plan the work, then execute the plan",
            Strategy::Orchestrated => "plan, then run the task graph with specialized agents",
            Strategy::ResearchFirst => "read the relevant code before changing anything",
            Strategy::VerifyFirst => "establish a baseline, then prove the change with checks",
        }
    }

    /// Guidance appended to the system prompt for this strategy.
    pub fn directive(self, research_reads: usize) -> String {
        match self {
            Strategy::Direct => String::new(),
            Strategy::Planned => "## Execution strategy: planned\n\nRecord a plan with `update_plan` before substantial edits: concrete steps in dependency order, each naming the files it touches. Keep the plan current. A plan with unfinished steps blocks a success claim.\n".to_string(),
            Strategy::Orchestrated => "## Execution strategy: orchestrated\n\nThe work runs as a task graph with specialized agents. Produce a plan whose steps are independent where possible; the orchestrator schedules and integrates them.\n".to_string(),
            Strategy::ResearchFirst => format!("## Execution strategy: research-first\n\nInvestigate before you change anything: read at least {research_reads} relevant file(s), locate the code path you will touch, and state what you found. Writes are blocked until that happens. Do not guess at structure you have not read.\n"),
            Strategy::VerifyFirst => "## Execution strategy: verify-first\n\nEstablish the current state before editing (run the check that should pass, or reproduce the failure), then make the change and run the checks again. Report both results. A success claim without passing checks is not accepted in this run.\n".to_string(),
        }
    }
}

/// Strategy policy from configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StrategySettings {
    /// Choose a strategy from the request and the repository.
    pub auto: bool,
    /// Force one strategy; `auto` is ignored when this is set.
    pub force: Option<Strategy>,
    /// Allow automatic selection to use the orchestrator.
    pub allow_orchestration: bool,
    /// Files that research-first mode must read before the first write.
    pub research_reads: usize,
    /// How many times a run may escalate to a stronger strategy.
    pub max_escalations: u32,
}

impl Default for StrategySettings {
    fn default() -> Self {
        StrategySettings {
            auto: true,
            force: None,
            allow_orchestration: false,
            research_reads: 2,
            max_escalations: 2,
        }
    }
}

/// Observable signals behind a decision, reported so the choice is auditable.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Signals {
    /// Words in the request.
    pub words: usize,
    /// Distinct work items detected in the request.
    pub steps: usize,
    /// The request touches risky code (auth, schema, money, release).
    pub risky: bool,
    /// The request asks a question rather than for a change.
    pub question: bool,
    /// The request mentions several files, modules, or areas.
    pub broad: bool,
    /// The repository is large enough that orientation matters.
    pub large_repo: bool,
    /// Files in the indexed repository, when an index exists.
    pub repo_files: usize,
}

/// A strategy decision with its reason.
#[derive(Debug, Clone)]
pub struct Decision {
    pub strategy: Strategy,
    pub reason: String,
    pub signals: Signals,
}

impl Decision {
    pub fn to_json(&self) -> Value {
        json!({
            "strategy": self.strategy.as_str(),
            "description": self.strategy.description(),
            "reason": self.reason,
            "signals": self.signals,
        })
    }
}

/// Why a run changed strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// Two or more tool calls failed: the current approach is not working.
    RepeatedToolFailure,
    /// Verification failed after a change.
    VerificationFailed,
    /// The plan still has unfinished steps when the model stopped.
    PlanIncomplete,
}

impl Trigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Trigger::RepeatedToolFailure => "repeated-tool-failure",
            Trigger::VerificationFailed => "verification-failed",
            Trigger::PlanIncomplete => "plan-incomplete",
        }
    }
}

const RISK_WORDS: &[&str] = &[
    "auth",
    "authentication",
    "authorization",
    "login",
    "password",
    "secret",
    "token",
    "crypto",
    "encrypt",
    "migration",
    "migrate",
    "schema",
    "database",
    "payment",
    "billing",
    "permission",
    "security",
    "release",
    "deploy",
    "rollback",
    "delete",
    "drop table",
    "concurrency",
    "race condition",
];

const RESEARCH_PREFIXES: &[&str] = &[
    "how does",
    "how do",
    "why does",
    "why do",
    "where is",
    "where are",
    "what is",
    "what are",
    "which module",
    "which modules",
    "explain",
    "investigate",
    "understand",
    "find out",
    "who calls",
    "what happens",
    "tell me about",
    "describe",
];

/// Files in the indexed repository, or 0 when there is no index.
fn indexed_files(root: &std::path::Path) -> usize {
    crate::index::load(root)
        .map(|index| index.files.len())
        .unwrap_or(0)
}

/// Read the request and the repository, then pick a strategy.
pub fn choose(goal: &str, mode: Mode, config: &Config, root: &std::path::Path) -> Decision {
    let text = goal.to_lowercase();
    let words = goal.split_whitespace().count();
    let steps = count_steps(&text);
    let risky = RISK_WORDS.iter().any(|word| text.contains(word));
    let question = goal.trim_end().ends_with('?')
        || RESEARCH_PREFIXES
            .iter()
            .any(|prefix| text.starts_with(prefix));
    let broad = steps >= 2
        || text.contains("across")
        || text.contains("entire")
        || text.contains("every")
        || text.contains("all files")
        || text.contains("whole repo");
    let repo_files = if config.index.enabled {
        indexed_files(root)
    } else {
        0
    };
    let large_repo = repo_files > 2000;
    let signals = Signals {
        words,
        steps,
        risky,
        question,
        broad,
        large_repo,
        repo_files,
    };

    let forced = config
        .strategy
        .force
        .or_else(|| (!config.strategy.auto).then_some(Strategy::Direct));
    if let Some(strategy) = forced {
        return Decision {
            strategy,
            reason: if config.strategy.force.is_some() {
                "configured strategy".to_string()
            } else {
                "adaptive selection is disabled".to_string()
            },
            signals,
        };
    }

    // A mode that cannot change files has no work to plan or verify.
    let (strategy, reason) = match mode {
        Mode::Review | Mode::Research => (
            Strategy::ResearchFirst,
            format!("mode `{}` reads before it reports", mode.as_str()),
        ),
        Mode::Architect => (
            Strategy::Planned,
            "architect mode produces a plan".to_string(),
        ),
        Mode::Debug => (
            Strategy::VerifyFirst,
            "debug mode reproduces and verifies".to_string(),
        ),
        Mode::Refactor => (
            Strategy::VerifyFirst,
            "a refactor must keep checks green".to_string(),
        ),
        Mode::Test => (
            Strategy::VerifyFirst,
            "test mode runs what it writes".to_string(),
        ),
        Mode::Coding => {
            if question && words > 3 {
                (
                    Strategy::ResearchFirst,
                    "the request asks for an explanation".to_string(),
                )
            } else if risky {
                (
                    Strategy::VerifyFirst,
                    "the request touches risky code (auth, data, money, release)".to_string(),
                )
            } else if large_repo && words > 6 && !text.contains("fix typo") {
                (
                    Strategy::ResearchFirst,
                    format!("the repository has {repo_files} indexed files"),
                )
            } else if config.strategy.allow_orchestration
                && config.subagents.enabled
                && broad
                && steps >= 2
            {
                (
                    Strategy::Orchestrated,
                    "several independent work items in one request".to_string(),
                )
            } else if steps >= 2 || (broad && words > 12) || words > 120 {
                (
                    Strategy::Planned,
                    format!("the request has {steps} distinct work items"),
                )
            } else {
                (Strategy::Direct, "a single, well-scoped change".to_string())
            }
        }
    };
    Decision {
        strategy,
        reason,
        signals,
    }
}

/// Count the work items the request describes: numbered or bulleted items,
/// "and then", "also", and sentence-level conjunctions.
fn count_steps(text: &str) -> usize {
    let mut steps = 0;
    for line in text.lines() {
        let trimmed = line.trim_start();
        let numbered = trimmed
            .split_once(['.', ')'])
            .map(|(head, _)| !head.is_empty() && head.chars().all(|c| c.is_ascii_digit()))
            .unwrap_or(false);
        if numbered || trimmed.starts_with("- ") || trimmed.starts_with("* ") {
            steps += 1;
        }
    }
    let markers = [
        " and then ",
        " then ",
        " also ",
        ", and ",
        " after that ",
        " finally ",
    ];
    let mut marker_steps = 0;
    for marker in markers {
        marker_steps += text.matches(marker).count();
    }
    // A request written as a list of clauses ("X; Y; Z") is multi-step too.
    let clauses = text.matches(';').count();
    // A request always describes at least one unit of work; each list item,
    // sequencing marker, or clause adds another.
    1 + steps + marker_steps + clauses
}

/// The next strategy after a failure, or `None` when the run is already as
/// strong as it gets.
pub fn escalate(current: Strategy, trigger: Trigger) -> Option<Strategy> {
    let next = match (current, trigger) {
        (_, Trigger::PlanIncomplete) if current != Strategy::Planned => Strategy::Planned,
        (Strategy::Direct, Trigger::RepeatedToolFailure) => Strategy::ResearchFirst,
        (Strategy::Direct, Trigger::VerificationFailed) => Strategy::VerifyFirst,
        (Strategy::Planned, Trigger::RepeatedToolFailure) => Strategy::ResearchFirst,
        (Strategy::ResearchFirst, Trigger::RepeatedToolFailure) => Strategy::VerifyFirst,
        (Strategy::VerifyFirst, Trigger::RepeatedToolFailure) => Strategy::ResearchFirst,
        (Strategy::Orchestrated, Trigger::RepeatedToolFailure) => Strategy::ResearchFirst,
        _ => return None,
    };
    (next != current).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn config() -> Config {
        Config::default()
    }

    fn empty_root() -> PathBuf {
        std::env::temp_dir().join("harmus-strategy-no-repo")
    }

    #[test]
    fn every_strategy_round_trips_and_has_guidance() {
        for strategy in Strategy::ALL {
            assert_eq!(Strategy::parse(strategy.as_str()), Some(*strategy));
            assert!(!strategy.description().is_empty());
        }
        assert_eq!(Strategy::parse("multi-agent"), Some(Strategy::Orchestrated));
        assert!(Strategy::parse("whatever").is_none());
        assert!(Strategy::Direct.directive(2).is_empty());
        assert!(Strategy::ResearchFirst
            .directive(3)
            .contains("3 relevant file"));
    }

    #[test]
    fn a_small_change_runs_directly() {
        let decision = choose(
            "rename the helper in src/util.rs",
            Mode::Coding,
            &config(),
            &empty_root(),
        );
        assert_eq!(decision.strategy, Strategy::Direct);
        assert_eq!(decision.signals.words, 5);
    }

    #[test]
    fn a_multi_step_request_is_planned() {
        let goal = "Add a cache layer to the provider, and then update the docs. Also add a test.";
        let decision = choose(goal, Mode::Coding, &config(), &empty_root());
        assert_eq!(decision.strategy, Strategy::Planned);
        assert!(decision.signals.steps >= 2);
    }

    #[test]
    fn risky_work_is_verified_first() {
        let decision = choose(
            "change the authentication token validation",
            Mode::Coding,
            &config(),
            &empty_root(),
        );
        assert_eq!(decision.strategy, Strategy::VerifyFirst);
        assert!(decision.signals.risky);
    }

    #[test]
    fn a_question_researches_first() {
        let decision = choose(
            "where is authentication implemented in this project?",
            Mode::Coding,
            &config(),
            &empty_root(),
        );
        assert_eq!(decision.strategy, Strategy::ResearchFirst);
        assert!(decision.signals.question);
    }

    #[test]
    fn modes_choose_their_natural_strategy() {
        let root = empty_root();
        assert_eq!(
            choose("anything", Mode::Architect, &config(), &root).strategy,
            Strategy::Planned
        );
        assert_eq!(
            choose("anything", Mode::Review, &config(), &root).strategy,
            Strategy::ResearchFirst
        );
        assert_eq!(
            choose("anything", Mode::Research, &config(), &root).strategy,
            Strategy::ResearchFirst
        );
        assert_eq!(
            choose("anything", Mode::Debug, &config(), &root).strategy,
            Strategy::VerifyFirst
        );
        assert_eq!(
            choose("anything", Mode::Refactor, &config(), &root).strategy,
            Strategy::VerifyFirst
        );
        assert_eq!(
            choose("anything", Mode::Test, &config(), &root).strategy,
            Strategy::VerifyFirst
        );
    }

    #[test]
    fn orchestration_is_opt_in() {
        let goal = "Add a REST endpoint, a client method, and a test for it.";
        let mut cfg = config();
        assert_ne!(
            choose(goal, Mode::Coding, &cfg, &empty_root()).strategy,
            Strategy::Orchestrated
        );

        cfg.strategy.allow_orchestration = true;
        cfg.subagents.enabled = true;
        let decision = choose(goal, Mode::Coding, &cfg, &empty_root());
        assert_eq!(decision.strategy, Strategy::Orchestrated);
        assert!(decision.reason.contains("independent work items"));
    }

    #[test]
    fn an_explicit_strategy_wins_and_is_reported() {
        let mut cfg = config();
        cfg.strategy.force = Some(Strategy::VerifyFirst);
        let decision = choose("rename a variable", Mode::Coding, &cfg, &empty_root());
        assert_eq!(decision.strategy, Strategy::VerifyFirst);
        assert_eq!(decision.reason, "configured strategy");

        cfg.strategy.force = None;
        cfg.strategy.auto = false;
        let decision = choose("rename a variable", Mode::Coding, &cfg, &empty_root());
        assert_eq!(decision.strategy, Strategy::Direct);
        assert!(decision.reason.contains("disabled"));
    }

    #[test]
    fn escalation_moves_to_a_stronger_strategy_and_stops() {
        assert_eq!(
            escalate(Strategy::Direct, Trigger::RepeatedToolFailure),
            Some(Strategy::ResearchFirst)
        );
        assert_eq!(
            escalate(Strategy::Direct, Trigger::VerificationFailed),
            Some(Strategy::VerifyFirst)
        );
        assert_eq!(
            escalate(Strategy::Planned, Trigger::PlanIncomplete),
            None,
            "an unfinished plan does not escalate to the same strategy"
        );
        assert_eq!(
            escalate(Strategy::ResearchFirst, Trigger::PlanIncomplete),
            Some(Strategy::Planned)
        );
        assert_eq!(
            escalate(Strategy::VerifyFirst, Trigger::VerificationFailed),
            None
        );
    }

    #[test]
    fn a_decision_serialises_its_reason() {
        let decision = choose("rename a variable", Mode::Coding, &config(), &empty_root());
        let json = decision.to_json();
        assert_eq!(json["strategy"], "direct");
        assert!(json["reason"].as_str().unwrap().contains("well-scoped"));
        assert!(json["signals"].is_object());
    }
}
