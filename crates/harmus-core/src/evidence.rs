//! Structured verification evidence.
//!
//! A verification report answers "did the checks pass?". Evidence answers the
//! questions that matter after the fact: which commands ran, how long they
//! took, what failed, what was not run and why, which files the checks
//! covered, and what remains unverified. Records are appended to
//! `.harmus/verification/<session>.jsonl` so a later session, the TUI, or an
//! auditor can see exactly what happened without trusting a prose summary.

use crate::security;
use crate::verify::{CheckPlan, CommandOutcome, VerificationReport};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// What kind of check a command performs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckKind {
    Build,
    Test,
    Lint,
    Format,
    Diagnostics,
    Other,
}

impl CheckKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckKind::Build => "build",
            CheckKind::Test => "test",
            CheckKind::Lint => "lint",
            CheckKind::Format => "format",
            CheckKind::Diagnostics => "diagnostics",
            CheckKind::Other => "other",
        }
    }

    /// Classify from the command line. This is a label for humans, not a
    /// correctness decision: the exit code remains authoritative.
    pub fn classify(command: &str) -> CheckKind {
        let lower = command.to_lowercase();
        let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
        if has(&["fmt", "rustfmt", "prettier", "black --check", "gofmt"]) {
            return CheckKind::Format;
        }
        if has(&[
            "clippy",
            "eslint",
            "ruff",
            "flake8",
            "pylint",
            "golangci",
            "checkstyle",
            "lint",
        ]) {
            return CheckKind::Lint;
        }
        if has(&[
            "test", "pytest", "vitest", "jest", "rspec", "mocha", "phpunit",
        ]) {
            return CheckKind::Test;
        }
        if has(&[
            "build",
            "cargo check",
            "cargo build",
            "tsc",
            "go build",
            "compile",
            "make",
            "gradle",
            "mvn",
            "dotnet build",
            "cmake --build",
        ]) {
            return CheckKind::Build;
        }
        if has(&["vet", "typecheck", "type-check", "diagnostics"]) {
            return CheckKind::Diagnostics;
        }
        CheckKind::Other
    }
}

/// One executed check with its outcome and a bounded, redacted excerpt.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckEvidence {
    pub command: String,
    pub kind: CheckKind,
    pub ok: bool,
    pub exit: Option<i32>,
    pub duration_ms: u64,
    pub timed_out: bool,
    pub cancelled: bool,
    pub output_excerpt: String,
    /// Stable fingerprint of the failure, used to detect repeated identical
    /// failures instead of retrying the same repair forever.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_signature: Option<String>,
}

/// A check that was deliberately not run.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkippedCheck {
    pub check: String,
    pub reason: String,
}

/// The evidence record for one verification attempt.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationEvidence {
    pub id: String,
    pub session_id: String,
    pub at: String,
    /// Every executed check passed.
    pub ok: bool,
    /// No check applied to this project or change set.
    pub skipped: bool,
    pub checks: Vec<CheckEvidence>,
    #[serde(default)]
    pub skipped_checks: Vec<SkippedCheck>,
    /// Workspace-relative files the checks were chosen for.
    #[serde(default)]
    pub files: Vec<String>,
    /// Reasons this evidence cannot be treated as proof of correctness.
    #[serde(default)]
    pub risks: Vec<String>,
    /// Why this check plan was selected.
    #[serde(default)]
    pub reason: String,
    /// 1 for the first run, higher for repair attempts.
    #[serde(default = "one")]
    pub attempt: u32,
}

fn one() -> u32 {
    1
}

impl VerificationEvidence {
    /// Build evidence from a report and the plan that produced it.
    pub fn from_report(
        session_id: &str,
        report: &VerificationReport,
        plan: Option<&CheckPlan>,
        files: &[String],
        attempt: u32,
    ) -> VerificationEvidence {
        let checks: Vec<CheckEvidence> = report.commands.iter().map(check_evidence).collect();
        let skipped_checks: Vec<SkippedCheck> = plan
            .map(|plan| {
                plan.skipped
                    .iter()
                    .map(|entry| {
                        let (check, reason) = entry
                            .split_once(" — ")
                            .map(|(check, reason)| (check.to_string(), reason.to_string()))
                            .unwrap_or_else(|| (entry.clone(), "not applicable".to_string()));
                        SkippedCheck { check, reason }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut risks = Vec::new();
        if report.skipped {
            risks.push("no checks applied; changes are unverified".into());
        }
        for check in &checks {
            if check.timed_out {
                risks.push(format!(
                    "`{}` timed out; its result is unknown",
                    check.command
                ));
            } else if check.cancelled {
                risks.push(format!(
                    "`{}` was cancelled; its result is unknown",
                    check.command
                ));
            }
        }
        if !report.ok && !report.skipped {
            let failed = checks.iter().filter(|check| !check.ok).count();
            risks.push(format!("{failed} check(s) failed"));
        }
        for skipped in &skipped_checks {
            risks.push(format!("`{}` not run: {}", skipped.check, skipped.reason));
        }
        VerificationEvidence {
            id: format!("v-{}", crate::util::short_id()),
            session_id: session_id.to_string(),
            at: crate::util::timestamp_iso(),
            ok: report.ok,
            skipped: report.skipped,
            checks,
            skipped_checks,
            files: files.to_vec(),
            risks,
            reason: plan.map(|plan| plan.reason.clone()).unwrap_or_default(),
            attempt,
        }
    }

    /// True when no check ran, so nothing was proven.
    pub fn unverified(&self) -> bool {
        self.skipped || self.checks.is_empty()
    }

    /// One-line status for logs and the TUI.
    pub fn summary_line(&self) -> String {
        if self.unverified() {
            return format!(
                "verification: NOT RUN (attempt {}) — changes unverified",
                self.attempt
            );
        }
        let failed = self.checks.iter().filter(|check| !check.ok).count();
        let passed = self.checks.len() - failed;
        if failed == 0 {
            format!(
                "verification: passed ({passed} check(s), attempt {})",
                self.attempt
            )
        } else {
            format!(
                "verification: FAILED ({failed} of {} check(s), attempt {})",
                self.checks.len(),
                self.attempt
            )
        }
    }

    /// Signatures of the failing checks, in execution order.
    pub fn failure_signatures(&self) -> Vec<String> {
        self.checks
            .iter()
            .filter(|check| !check.ok)
            .filter_map(|check| check.failure_signature.clone())
            .collect()
    }

    /// Files touched by the checks.
    pub fn render(&self) -> String {
        let mut out = format!("{}\n", self.summary_line());
        out.push_str(&format!(
            "  evidence {} · {} · attempt {} · {}\n",
            self.id,
            self.at,
            self.attempt,
            if self.reason.is_empty() {
                "no plan reason"
            } else {
                &self.reason
            }
        ));
        for check in &self.checks {
            let mark = if check.ok { "ok" } else { "FAIL" };
            out.push_str(&format!(
                "  [{mark}] {} ({} · exit {:?} · {})\n",
                check.command,
                check.kind.as_str(),
                check.exit,
                crate::util::format_duration_ms(check.duration_ms)
            ));
            if !check.ok && !check.output_excerpt.is_empty() {
                for line in check.output_excerpt.lines().take(30) {
                    out.push_str(&format!("      {line}\n"));
                }
            }
        }
        for skipped in &self.skipped_checks {
            out.push_str(&format!(
                "  [skip] {} — {}\n",
                skipped.check, skipped.reason
            ));
        }
        if !self.files.is_empty() {
            out.push_str(&format!("  files: {}\n", self.files.join(", ")));
        }
        for risk in &self.risks {
            out.push_str(&format!("  risk: {risk}\n"));
        }
        out
    }
}

fn check_evidence(outcome: &CommandOutcome) -> CheckEvidence {
    CheckEvidence {
        command: outcome.command.clone(),
        kind: CheckKind::classify(&outcome.command),
        ok: outcome.ok,
        exit: outcome.exit,
        duration_ms: outcome.duration_ms,
        timed_out: outcome.timed_out,
        cancelled: outcome.cancelled,
        output_excerpt: excerpt(&outcome.output, 6 * 1024),
        failure_signature: (!outcome.ok).then(|| failure_signature(outcome)),
    }
}

/// Redact secrets, then keep the head and tail of a long output so both the
/// first error and the final summary survive.
pub fn excerpt(output: &str, max: usize) -> String {
    let redacted = security::redact_secrets(output);
    if redacted.len() <= max {
        return redacted;
    }
    let keep = max / 2;
    let head: String = redacted.chars().take(keep).collect();
    let tail: String = redacted
        .chars()
        .rev()
        .take(keep)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    format!("{head}\n… (middle omitted) …\n{tail}")
}

/// Fingerprint a failure so identical failures are recognisable across
/// attempts. Numbers, paths to temporary directories, and durations differ
/// between runs and would otherwise make every failure look new.
pub fn failure_signature(outcome: &CommandOutcome) -> String {
    static NUMBERS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let numbers = NUMBERS.get_or_init(|| regex::Regex::new(r"\d+").expect("valid regex"));
    let interesting: Vec<&str> = outcome
        .output
        .lines()
        .filter(|line| {
            let lower = line.to_lowercase();
            lower.contains("error")
                || lower.contains("failed")
                || lower.contains("panicked")
                || lower.contains("assert")
                || lower.contains("expected")
                || lower.contains("mismatch")
                || lower.trim_start().starts_with("e ")
        })
        .take(40)
        .collect();
    let selection: Vec<&str> = if interesting.is_empty() {
        outcome.output.lines().rev().take(10).collect()
    } else {
        interesting
    };
    let mut normalized = String::new();
    normalized.push_str(&outcome.command);
    for line in selection {
        let line = numbers.replace_all(line.trim(), "#");
        normalized.push('\n');
        normalized.push_str(&line);
    }
    crate::util::content_hash(&normalized)
}

/// Directory holding verification evidence for a workspace.
pub fn evidence_dir(root: &Path) -> PathBuf {
    root.join(crate::AGENT_DIR).join("verification")
}

fn sanitize(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// Path of the append-only evidence log for a session.
pub fn session_path(root: &Path, session_id: &str) -> PathBuf {
    evidence_dir(root).join(format!("{}.jsonl", sanitize(session_id)))
}

/// Append evidence to the session log and update the `latest.json` pointer.
pub fn record(root: &Path, evidence: &VerificationEvidence) -> Result<(), String> {
    let dir = evidence_dir(root);
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let path = session_path(root, &evidence.session_id);
    let mut line = serde_json::to_string(evidence).map_err(|e| format!("evidence: {e}"))?;
    line.push('\n');
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    file.write_all(line.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let latest = serde_json::to_string_pretty(evidence).map_err(|e| format!("evidence: {e}"))?;
    crate::util::write_atomic(&dir.join("latest.json"), latest.as_bytes())
        .map_err(|e| format!("cannot write latest evidence: {e}"))?;
    Ok(())
}

/// Load every evidence record for a session, oldest first.
pub fn load_session(root: &Path, session_id: &str) -> Vec<VerificationEvidence> {
    let Ok(text) = std::fs::read_to_string(session_path(root, session_id)) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str::<VerificationEvidence>(line).ok())
        .collect()
}

/// The most recent evidence record for a session.
pub fn latest(root: &Path, session_id: &str) -> Option<VerificationEvidence> {
    load_session(root, session_id).pop()
}

/// The most recent evidence record in the workspace, when it exists.
pub fn latest_any(root: &Path) -> Option<VerificationEvidence> {
    let text = std::fs::read_to_string(evidence_dir(root).join("latest.json")).ok()?;
    serde_json::from_str(&text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify::CommandOutcome;

    fn outcome(command: &str, ok: bool, output: &str) -> CommandOutcome {
        CommandOutcome {
            command: command.into(),
            ok,
            exit: Some(if ok { 0 } else { 1 }),
            output: output.into(),
            duration_ms: 12,
            timed_out: false,
            cancelled: false,
            truncated: false,
        }
    }

    fn report(commands: Vec<CommandOutcome>) -> VerificationReport {
        VerificationReport {
            ok: commands.iter().all(|c| c.ok),
            skipped: commands.is_empty(),
            commands,
            at: crate::util::timestamp_iso(),
        }
    }

    #[test]
    fn classifies_commands() {
        assert_eq!(CheckKind::classify("cargo test --quiet"), CheckKind::Test);
        assert_eq!(CheckKind::classify("cargo clippy"), CheckKind::Lint);
        assert_eq!(
            CheckKind::classify("cargo check --all-targets"),
            CheckKind::Build
        );
        assert_eq!(CheckKind::classify("cargo fmt --check"), CheckKind::Format);
        assert_eq!(CheckKind::classify("go vet ./..."), CheckKind::Diagnostics);
        assert_eq!(CheckKind::classify("./run.sh"), CheckKind::Other);
    }

    #[test]
    fn records_success_failure_and_skips() {
        let plan = CheckPlan {
            commands: vec!["cargo test".into()],
            skipped: vec!["cargo check — documentation-only change".into()],
            reason: "changed: rust".into(),
        };
        let report = report(vec![outcome("cargo test", false, "test foo ... FAILED")]);
        let evidence =
            VerificationEvidence::from_report("s1", &report, Some(&plan), &["a.rs".into()], 1);
        assert!(!evidence.ok);
        assert!(!evidence.unverified());
        assert_eq!(evidence.checks.len(), 1);
        assert_eq!(evidence.checks[0].kind, CheckKind::Test);
        assert!(evidence.checks[0].failure_signature.is_some());
        assert_eq!(evidence.skipped_checks.len(), 1);
        assert_eq!(evidence.skipped_checks[0].check, "cargo check");
        assert!(evidence.risks.iter().any(|risk| risk.contains("not run")));
        assert!(evidence.render().contains("FAIL"));
    }

    #[test]
    fn empty_report_is_unverified() {
        let evidence =
            VerificationEvidence::from_report("s1", &VerificationReport::not_run(), None, &[], 1);
        assert!(evidence.unverified());
        assert!(evidence.summary_line().contains("NOT RUN"));
        assert!(evidence
            .risks
            .iter()
            .any(|risk| risk.contains("unverified")));
    }

    #[test]
    fn signatures_ignore_numbers_and_durations() {
        let a = outcome(
            "cargo test",
            false,
            "error[E0308]: mismatched types at line 42 after 1.2s",
        );
        let b = outcome(
            "cargo test",
            false,
            "error[E0308]: mismatched types at line 99 after 0.4s",
        );
        let c = outcome(
            "cargo test",
            false,
            "error[E0277]: trait bound not satisfied",
        );
        assert_eq!(failure_signature(&a), failure_signature(&b));
        assert_ne!(failure_signature(&a), failure_signature(&c));
    }

    #[test]
    fn excerpts_are_bounded_and_redacted() {
        let output = format!(
            "token sk-abc123456789012345678901234567890\n{}",
            "x".repeat(10_000)
        );
        let excerpt = excerpt(&output, 200);
        assert!(excerpt.len() <= 260, "{}", excerpt.len());
        assert!(!excerpt.contains("sk-abc123456789012345678901234567890"));
        assert!(excerpt.contains("middle omitted"));
    }

    #[test]
    fn persists_and_loads_evidence() {
        let root = std::env::temp_dir().join(format!("harmus-ev-{}", crate::util::short_id()));
        std::fs::create_dir_all(&root).unwrap();
        let report = report(vec![outcome("true", true, "")]);
        let first = VerificationEvidence::from_report("sess-1", &report, None, &[], 1);
        record(&root, &first).unwrap();
        let second = VerificationEvidence::from_report("sess-1", &report, None, &[], 2);
        record(&root, &second).unwrap();
        let loaded = load_session(&root, "sess-1");
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[1].attempt, 2);
        assert_eq!(latest(&root, "sess-1").unwrap().attempt, 2);
        assert_eq!(latest_any(&root).unwrap().attempt, 2);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
