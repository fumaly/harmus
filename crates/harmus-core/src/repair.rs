//! Bounded repair loop for failed verification.
//!
//! Verification answers whether the change works. Repair is the feedback
//! loop that tries to make it work: collect the failure, explain it, ask the
//! agent to fix it, re-run the checks, and stop the moment the loop stops
//! making progress.
//!
//! The loop reuses `agent::run_turn`, so tool approvals, budgets, workspace
//! guards, and cancellation behave exactly as they do for a normal request.
//! It never edits tests to force a pass and never reports success for a check
//! that did not run.

use crate::agent::{self, AgentEvent, AgentHooks, ExternalTool};
use crate::config::Config;
use crate::evidence::VerificationEvidence;
use crate::session::Session;
use crate::verify::{self, CheckPlan};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Limits for the repair loop. Defaults are deliberately small: two repair
/// attempts are enough for a typo or a missing import, and anything larger
/// usually needs a human decision.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairSettings {
    /// Repair is opt-in: `verify --repair` or `repair.enabled`.
    pub enabled: bool,
    /// Maximum number of fix attempts after the first check run.
    pub max_attempts: u32,
    /// Wall-clock budget for the whole loop.
    pub time_budget_secs: u64,
    /// Stop when the same failure signature appears twice in a row.
    pub stop_on_repeat: bool,
}

impl Default for RepairSettings {
    fn default() -> Self {
        RepairSettings {
            enabled: false,
            max_attempts: 2,
            time_budget_secs: 900,
            stop_on_repeat: true,
        }
    }
}

impl RepairSettings {
    pub fn clamped(mut self) -> RepairSettings {
        self.max_attempts = self.max_attempts.clamp(0, 5);
        self.time_budget_secs = self.time_budget_secs.clamp(30, 86_400);
        self
    }
}

/// What the loop decided after seeing a verification result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepairDecision {
    /// Every check passed.
    Pass,
    /// Run another agent turn with this prompt.
    Repair { attempt: u32, prompt: String },
    /// Stop and report the unresolved failure.
    Escalate { reason: String },
}

/// Loop state: attempts used and failure signatures already seen.
#[derive(Debug, Clone)]
pub struct RepairState {
    pub settings: RepairSettings,
    pub attempts: u32,
    seen: Vec<String>,
}

impl RepairState {
    pub fn new(settings: RepairSettings) -> RepairState {
        RepairState {
            settings: settings.clamped(),
            attempts: 0,
            seen: Vec::new(),
        }
    }

    /// Decide the next action from the latest evidence.
    pub fn observe(&mut self, evidence: &VerificationEvidence) -> RepairDecision {
        if evidence.ok && !evidence.unverified() {
            return RepairDecision::Pass;
        }
        if evidence.unverified() {
            return RepairDecision::Escalate {
                reason: "no checks ran, so there is nothing to repair against; add verify/test commands or change code that triggers a check".into(),
            };
        }
        let signatures = evidence.failure_signatures();
        if self.settings.stop_on_repeat {
            if let Some(previous) = self.seen.last() {
                if signatures.contains(previous) {
                    return RepairDecision::Escalate {
                        reason: format!(
                            "the same failure repeated after a repair attempt ({}); stopping instead of retrying the identical action",
                            crate::util::truncate_str(previous, 16)
                        ),
                    };
                }
            }
        }
        if self.attempts >= self.settings.max_attempts {
            return RepairDecision::Escalate {
                reason: format!(
                    "verification still fails after {} repair attempt(s); the remaining failure needs a decision from you",
                    self.attempts
                ),
            };
        }
        self.attempts += 1;
        if let Some(signature) = signatures.first() {
            self.seen.push(signature.clone());
        }
        RepairDecision::Repair {
            attempt: self.attempts,
            prompt: repair_prompt(evidence),
        }
    }
}

/// The instruction given to the agent for one repair attempt.
pub fn repair_prompt(evidence: &VerificationEvidence) -> String {
    let mut out = String::from(
        "[harmus] Verification failed. Repair the failure below without weakening the checks.\n\n",
    );
    if !evidence.reason.is_empty() {
        out.push_str(&format!("Check plan: {}\n", evidence.reason));
    }
    out.push_str(&evidence.render());
    if !evidence.files.is_empty() {
        out.push_str(&format!("\nChanged files: {}\n", evidence.files.join(", ")));
    }
    out.push_str(
        "\nRules for this repair:\n\
         - Diagnose the root cause; do not guess at random edits.\n\
         - Do not delete, skip, or weaken tests, and do not remove assertions to make the check pass.\n\
         - Do not change the configured check commands.\n\
         - If the failure is environmental or the fix needs a decision you cannot make, say so and stop.\n\
         - After fixing, run the same checks again.\n",
    );
    out
}

/// Diagnosis hints derived from the failed output, without asking a model.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FailureCause {
    pub check: String,
    pub kind: String,
    /// `file:line` locations mentioned by the compiler or test runner.
    pub locations: Vec<String>,
    /// The first meaningful error line.
    pub summary: String,
}

/// Extract concrete causes from an evidence record.
pub fn diagnose(evidence: &VerificationEvidence) -> Vec<FailureCause> {
    let mut out = Vec::new();
    for check in &evidence.checks {
        if check.ok {
            continue;
        }
        let mut locations: Vec<String> = Vec::new();
        for line in check.output_excerpt.lines() {
            if let Some(location) = location_of(line) {
                if !locations.contains(&location) {
                    locations.push(location);
                }
            }
            if locations.len() >= 10 {
                break;
            }
        }
        let summary = check
            .output_excerpt
            .lines()
            .find(|line| {
                let lower = line.to_lowercase();
                lower.contains("error") || lower.contains("failed") || lower.contains("panicked")
            })
            .unwrap_or_else(|| check.output_excerpt.lines().next().unwrap_or(""))
            .trim()
            .chars()
            .take(200)
            .collect::<String>();
        out.push(FailureCause {
            check: check.command.clone(),
            kind: check.kind.as_str().to_string(),
            locations,
            summary,
        });
    }
    out
}

/// `src/main.rs:12:5` or `test_app.py:42` in an output line.
fn location_of(line: &str) -> Option<String> {
    static LOCATION: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = LOCATION.get_or_init(|| {
        regex::Regex::new(
            r"([A-Za-z0-9_./\\-]+\.(?:rs|ts|tsx|js|jsx|py|go|java|kt|cs|rb|php|c|cc|cpp|h|hpp)):(\d+)(?::\d+)?",
        )
        .expect("valid regex")
    });
    let caps = pattern.captures(line)?;
    Some(format!("{}:{}", &caps[1], &caps[2]))
}

/// Detect repairs that weaken tests. Returns the human-readable reasons.
///
/// This is a guard rail, not a proof: a legitimate refactor can rename a
/// test. The loop escalates instead of silently accepting the change, and the
/// user decides.
pub fn weakened_tests(diff: &str) -> Vec<String> {
    let mut removed_tests = 0usize;
    let mut added_tests = 0usize;
    let mut removed_asserts = 0usize;
    let mut added_asserts = 0usize;
    let mut skipped = 0usize;
    for line in diff.lines() {
        let (removed, text) = if let Some(rest) = line.strip_prefix('-') {
            (true, rest)
        } else if let Some(rest) = line.strip_prefix('+') {
            (false, rest)
        } else {
            continue;
        };
        let trimmed = text.trim();
        let is_test = trimmed.starts_with("#[test]")
            || trimmed.starts_with("#[tokio::test]")
            || trimmed.starts_with("def test_")
            || trimmed.starts_with("func Test")
            || trimmed.starts_with("@Test")
            || trimmed.contains("it(")
            || trimmed.contains("test(")
            || trimmed.contains("describe(");
        let is_assert = trimmed.contains("assert")
            || trimmed.contains("expect(")
            || trimmed.contains(".unwrap()")
            || trimmed.starts_with("require.")
            || trimmed.contains("should ");
        let is_skip = trimmed.contains("#[ignore]")
            || trimmed.contains("skip(")
            || trimmed.contains("pytest.mark.skip")
            || trimmed.contains("t.Skip(");
        if removed {
            if is_test {
                removed_tests += 1;
            }
            if is_assert {
                removed_asserts += 1;
            }
            if is_skip {
                skipped += 1;
            }
        } else {
            if is_test {
                added_tests += 1;
            }
            if is_assert {
                added_asserts += 1;
            }
        }
    }
    let mut reasons = Vec::new();
    if removed_tests > added_tests {
        reasons.push(format!(
            "the repair removed {} test declaration(s) ({} added)",
            removed_tests - added_tests,
            added_tests
        ));
    }
    if removed_asserts > added_asserts {
        reasons.push(format!(
            "the repair removed {} assertion(s) ({} added)",
            removed_asserts - added_asserts,
            added_asserts
        ));
    }
    if skipped > 0 {
        reasons.push(format!("the repair added {skipped} skip marker(s)"));
    }
    reasons
}

/// Weakend-test check against the working-tree diff after a repair turn.
fn working_tree_weakening(root: &Path, paths: &[String]) -> Vec<String> {
    let mut args: Vec<&str> = vec!["diff", "--unified=0", "--no-color"];
    let path_refs: Vec<&str> = paths.iter().map(|p| p.as_str()).collect();
    if !path_refs.is_empty() {
        args.push("--");
        args.extend(path_refs);
    }
    match crate::git::git(root, &args) {
        Ok(diff) => weakened_tests(&diff),
        Err(_) => Vec::new(),
    }
}

/// The outcome of a bounded repair run.
#[derive(Debug, Clone)]
pub struct RepairOutcome {
    pub ok: bool,
    /// Every evidence record produced, oldest first.
    pub evidence: Vec<VerificationEvidence>,
    /// Why the loop stopped without a pass.
    pub escalation: Option<String>,
    /// Model turns spent on repairs.
    pub repair_turns: u32,
    /// Tokens reported by the repair turns, when the provider reports usage.
    pub tokens: u64,
}

impl RepairOutcome {
    pub fn latest(&self) -> Option<&VerificationEvidence> {
        self.evidence.last()
    }

    pub fn summary_line(&self) -> String {
        match (&self.escalation, self.ok) {
            (Some(reason), _) => format!(
                "repair: stopped after {} attempt(s) — {reason}",
                self.repair_turns
            ),
            (None, true) => format!(
                "repair: verification passed after {} attempt(s)",
                self.repair_turns
            ),
            (None, false) => "repair: verification did not pass".into(),
        }
    }

    pub fn render(&self) -> String {
        let mut out = format!("{}\n", self.summary_line());
        for evidence in &self.evidence {
            out.push_str(&evidence.render());
            out.push('\n');
        }
        out
    }
}

/// Run checks and, when they fail and repair is allowed, drive bounded fix
/// attempts through the normal agent loop.
#[allow(clippy::too_many_arguments)]
pub fn run(
    session: &Arc<Session>,
    config: &Config,
    provider: &dyn crate::providers::Provider,
    plan: &CheckPlan,
    files: &[String],
    settings: RepairSettings,
    external_tools: &[ExternalTool],
    hooks: &mut AgentHooks,
) -> Result<RepairOutcome, String> {
    if plan.is_empty() {
        return Ok(RepairOutcome {
            ok: false,
            evidence: Vec::new(),
            escalation: Some("no checks apply to these changes".into()),
            repair_turns: 0,
            tokens: 0,
        });
    }
    let settings = settings.clamped();
    let mut state = RepairState::new(settings.clone());
    let cancel = Arc::clone(&session.cancel);
    let timeout = Duration::from_secs(config.verify.timeout_secs.clamp(10, 86_400));
    let started = Instant::now();
    let mut outcome = RepairOutcome {
        ok: false,
        evidence: Vec::new(),
        escalation: None,
        repair_turns: 0,
        tokens: 0,
    };

    loop {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            outcome.escalation = Some("cancelled".into());
            return Ok(outcome);
        }
        let report = verify::run_check_plan(plan, &session.cwd, &cancel, timeout);
        let attempt = outcome.evidence.len() as u32 + 1;
        let evidence =
            VerificationEvidence::from_report(&session.id, &report, Some(plan), files, attempt);
        let _ = crate::evidence::record(&session.root, &evidence);
        session.record_verification(&report);
        (hooks.emit)(AgentEvent::Verification {
            ok: evidence.ok && !evidence.unverified(),
            skipped: evidence.unverified(),
            summary: evidence.summary_line(),
        });
        outcome.evidence.push(evidence.clone());
        if evidence.ok && !evidence.unverified() {
            outcome.ok = true;
            return Ok(outcome);
        }
        match state.observe(&evidence) {
            RepairDecision::Pass => {
                outcome.ok = true;
                return Ok(outcome);
            }
            RepairDecision::Escalate { reason } => {
                outcome.escalation = Some(reason);
                return Ok(outcome);
            }
            RepairDecision::Repair { attempt, prompt } => {
                if settings.time_budget_secs > 0
                    && started.elapsed() >= Duration::from_secs(settings.time_budget_secs)
                {
                    outcome.escalation =
                        Some("the repair time budget was exhausted; the failure remains".into());
                    return Ok(outcome);
                }
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    outcome.escalation = Some("cancelled".into());
                    return Ok(outcome);
                }
                let causes = diagnose(&evidence);
                let mut repair_config = config.clone();
                // A repair attempt can change files, but never disables the
                // approval gate or the workspace guard.
                repair_config.max_turns = repair_config.max_turns.min(24);
                (hooks.emit)(AgentEvent::Notice {
                    text: format!(
                        "repair attempt {attempt}: {}",
                        causes
                            .first()
                            .map(|cause| cause.summary.clone())
                            .unwrap_or_else(|| "re-running checks".into())
                    ),
                });
                let turn = agent::run_turn(
                    session,
                    provider,
                    &repair_config,
                    external_tools,
                    &prompt,
                    hooks,
                );
                match turn {
                    Ok(turn) => {
                        outcome.repair_turns += 1;
                        outcome.tokens += turn.usage.input_tokens + turn.usage.output_tokens;
                    }
                    Err(error) => {
                        outcome.escalation =
                            Some(format!("the repair turn could not complete: {error}"));
                        return Ok(outcome);
                    }
                }
                if settings.stop_on_repeat {
                    let reasons = working_tree_weakening(&session.root, files);
                    if !reasons.is_empty() {
                        outcome.escalation = Some(format!(
                            "refusing to accept a repair that weakened tests: {}",
                            reasons.join("; ")
                        ));
                        return Ok(outcome);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::{CheckEvidence, CheckKind, SkippedCheck};
    use crate::verify::CommandOutcome;

    fn evidence(ok: bool, output: &str, attempt: u32) -> VerificationEvidence {
        let outcome = CommandOutcome {
            command: "cargo test".into(),
            ok,
            exit: Some(if ok { 0 } else { 1 }),
            output: output.into(),
            duration_ms: 5,
            timed_out: false,
            cancelled: false,
            truncated: false,
        };
        let check = CheckEvidence {
            command: outcome.command.clone(),
            kind: CheckKind::Test,
            ok,
            exit: outcome.exit,
            duration_ms: 5,
            timed_out: false,
            cancelled: false,
            output_excerpt: output.into(),
            failure_signature: (!ok).then(|| crate::evidence::failure_signature(&outcome)),
        };
        VerificationEvidence {
            id: format!("v-{attempt}"),
            session_id: "s".into(),
            at: "2026-01-01T00:00:00Z".into(),
            ok,
            skipped: false,
            checks: vec![check],
            skipped_checks: Vec::<SkippedCheck>::new(),
            files: vec!["src/lib.rs".into()],
            risks: Vec::new(),
            reason: "changed: rust".into(),
            attempt,
        }
    }

    fn settings() -> RepairSettings {
        RepairSettings {
            enabled: true,
            max_attempts: 2,
            time_budget_secs: 60,
            stop_on_repeat: true,
        }
    }

    #[test]
    fn passes_when_checks_pass() {
        let mut state = RepairState::new(settings());
        assert_eq!(state.observe(&evidence(true, "", 1)), RepairDecision::Pass);
    }

    #[test]
    fn repairs_then_escalates_on_repeat_failure() {
        let mut state = RepairState::new(settings());
        let first = evidence(false, "error: mismatched types at line 10", 1);
        match state.observe(&first) {
            RepairDecision::Repair { attempt, prompt } => {
                assert_eq!(attempt, 1);
                assert!(prompt.contains("Verification failed"));
                assert!(prompt.contains("Do not delete, skip, or weaken tests"));
            }
            other => panic!("expected repair, got {other:?}"),
        }
        // Same failure text (numbers normalized) must stop the loop.
        let second = evidence(false, "error: mismatched types at line 11", 2);
        match state.observe(&second) {
            RepairDecision::Escalate { reason } => {
                assert!(reason.contains("same failure repeated"), "{reason}");
            }
            other => panic!("expected escalation, got {other:?}"),
        }
    }

    #[test]
    fn a_different_failure_allows_another_attempt_then_stops() {
        let mut state = RepairState::new(settings());
        let first = evidence(false, "error: cannot find value `x`", 1);
        assert!(matches!(
            state.observe(&first),
            RepairDecision::Repair { .. }
        ));
        let second = evidence(false, "error: unused import", 2);
        assert!(matches!(
            state.observe(&second),
            RepairDecision::Repair { .. }
        ));
        let third = evidence(false, "error: something else", 3);
        assert!(matches!(
            state.observe(&third),
            RepairDecision::Escalate { .. }
        ));
    }

    #[test]
    fn unverified_evidence_escalates_instead_of_repairing() {
        let mut state = RepairState::new(settings());
        let mut skipped = evidence(true, "", 1);
        skipped.skipped = true;
        skipped.checks.clear();
        match state.observe(&skipped) {
            RepairDecision::Escalate { reason } => {
                assert!(reason.contains("no checks ran"), "{reason}");
            }
            other => panic!("expected escalation, got {other:?}"),
        }
    }

    #[test]
    fn diagnoses_locations_and_summaries() {
        let ev = evidence(
            false,
            "error[E0308]: mismatched types\n  --> src/auth/mod.rs:42:9\n",
            1,
        );
        let causes = diagnose(&ev);
        assert_eq!(causes.len(), 1);
        assert_eq!(causes[0].locations, vec!["src/auth/mod.rs:42".to_string()]);
        assert!(causes[0].summary.contains("mismatched types"));
    }

    #[test]
    fn detects_removed_tests_and_assertions() {
        let diff = "\
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,3 +10,2 @@
-    #[test]
-    fn works() { assert_eq!(1, 1); }
     fn other() {}
@@ -20,1 +19,1 @@
-    assert_eq!(a, b);
+    // assertion removed
";
        let reasons = weakened_tests(diff);
        assert!(
            reasons.iter().any(|r| r.contains("test declaration")),
            "{reasons:?}"
        );
        assert!(
            reasons.iter().any(|r| r.contains("assertion")),
            "{reasons:?}"
        );
    }

    #[test]
    fn accepts_added_tests() {
        let diff = "\
@@ -1,0 +1,3 @@
+    #[test]
+    fn new_case() { assert_eq!(1, 1); }
";
        assert!(weakened_tests(diff).is_empty());
    }
}
