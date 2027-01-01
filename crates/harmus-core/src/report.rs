//! Final task reporting: an accurate, structured account of what one agent
//! turn actually did. Built from recorded state, never from the model's
//! claims.

use crate::plan::Plan;
use crate::session::FileChange;
use crate::types::Usage;
use crate::verify::VerificationReport;
use serde::{Deserialize, Serialize};

/// One command the agent executed during a turn.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandRecord {
    pub command: String,
    pub source: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    pub duration_ms: u64,
    pub timed_out: bool,
}

/// One file the agent changed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileReport {
    pub path: String,
    pub action: String,
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
}

impl From<&FileChange> for FileReport {
    fn from(change: &FileChange) -> Self {
        FileReport {
            path: change.path.clone(),
            action: change.action.clone(),
            tool: change.tool.clone(),
            task_id: change.task_id.clone(),
        }
    }
}

/// The completion report for one request.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinalReport {
    pub goal: String,
    pub turns: u32,
    pub tool_calls: u32,
    /// Tool calls that failed during the turn, including ones the agent
    /// recovered from.
    #[serde(default)]
    pub failed_tool_calls: u32,
    /// True when the task finished but some tool calls failed along the way.
    #[serde(default)]
    pub partial: bool,
    pub files: Vec<FileReport>,
    pub commands: Vec<CommandRecord>,
    pub verification: Option<VerificationReport>,
    pub plan: Option<Plan>,
    /// Concrete unresolved problems. Empty only when none were observed.
    pub remaining: Vec<String>,
    pub git: Option<String>,
    pub usage: Usage,
    /// True when verification passed (or did not apply) and the plan has no
    /// failed steps.
    pub success: bool,
    /// Evidence-based completion audit, recomputed whenever the report
    /// changes.
    #[serde(default)]
    pub audit: CompletionAudit,
}

/// One piece of evidence behind a completion verdict.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    pub kind: String,
    pub ok: bool,
    pub detail: String,
}

/// What the run actually observed, independent of what the model claimed.
///
/// Verdicts:
/// - `reported`: nothing needed changing and nothing was claimed as verified;
/// - `verified`: the changes passed recorded checks;
/// - `unverified`: changes were made but no passing check backs them;
/// - `incomplete`: a plan step, a check, or a required piece of evidence is
///   missing.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CompletionAudit {
    pub verdict: String,
    pub evidence: Vec<Evidence>,
    pub missing: Vec<String>,
}

impl CompletionAudit {
    pub fn is_verified(&self) -> bool {
        self.verdict == "verified"
    }

    fn build(
        files: &[FileReport],
        commands: &[CommandRecord],
        verification: Option<&VerificationReport>,
        plan: Option<&Plan>,
        success: bool,
        remaining: &[String],
    ) -> CompletionAudit {
        let mut evidence = Vec::new();
        evidence.push(Evidence {
            kind: "changes".into(),
            ok: !files.is_empty(),
            detail: if files.is_empty() {
                "no files were modified".into()
            } else {
                format!("{} modified", crate::util::plural(files.len(), "file"))
            },
        });
        let failed_commands = commands.iter().filter(|c| !c.ok).count();
        evidence.push(Evidence {
            kind: "commands".into(),
            ok: failed_commands == 0,
            detail: if commands.is_empty() {
                "no commands were run".into()
            } else {
                format!("{} run, {failed_commands} failed", commands.len())
            },
        });
        let verification_passed = verification
            .map(|report| report.ok && !report.skipped)
            .unwrap_or(false);
        evidence.push(Evidence {
            kind: "verification".into(),
            ok: verification_passed,
            detail: match verification {
                Some(report) if report.skipped => {
                    format!("skipped: {}", report.summary_line())
                }
                Some(report) => report.summary_line(),
                None => "not run".into(),
            },
        });
        evidence.push(Evidence {
            kind: "plan".into(),
            ok: plan.map(|plan| plan.is_complete()).unwrap_or(true),
            detail: match plan {
                Some(plan) => plan.summary_line(),
                None => "no plan".into(),
            },
        });

        let verdict = if !success {
            "incomplete"
        } else if verification_passed {
            "verified"
        } else if files.is_empty() {
            "reported"
        } else {
            "unverified"
        };
        let missing: Vec<String> = remaining.to_vec();
        CompletionAudit {
            verdict: verdict.to_string(),
            evidence,
            missing,
        }
    }

    /// One-line summary for terminals and the TUI.
    pub fn summary_line(&self) -> String {
        let detail = self
            .evidence
            .iter()
            .map(|item| item.detail.clone())
            .collect::<Vec<_>>()
            .join("; ");
        format!("{} — {detail}", self.verdict)
    }
}

impl FinalReport {
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        goal: &str,
        turns: u32,
        tool_calls: u32,
        failed_tool_calls: u32,
        changes: &[FileChange],
        commands: Vec<CommandRecord>,
        verification: Option<VerificationReport>,
        plan: Option<Plan>,
        git: Option<String>,
        usage: Usage,
    ) -> FinalReport {
        let files: Vec<FileReport> = changes.iter().map(FileReport::from).collect();
        let mut remaining = Vec::new();

        if let Some(report) = &verification {
            if !report.skipped && !report.ok {
                for command in report.commands.iter().filter(|c| !c.ok) {
                    remaining.push(format!(
                        "verification failed: `{}`{}",
                        command.command,
                        command
                            .exit
                            .map(|e| format!(" (exit {e})"))
                            .unwrap_or_default()
                    ));
                }
            }
        }
        if let Some(plan) = &plan {
            for step in plan.steps.iter() {
                if step.status == crate::plan::StepStatus::Failed {
                    remaining.push(format!("plan step failed: {}", step.title));
                }
            }
            for index in plan.blocked_steps() {
                if let Some(step) = plan.steps.get(index) {
                    remaining.push(format!("plan step blocked: {}", step.title));
                }
            }
            let unfinished = plan
                .steps
                .iter()
                .filter(|step| step.status != crate::plan::StepStatus::Completed)
                .count();
            if unfinished > 0 {
                remaining.push(format!("plan has {unfinished} unfinished step(s)"));
            }
        }
        if let Some(report) = &verification {
            if report.skipped && !files.is_empty() {
                remaining.push(
                    "no verification command applies to this project; the changes are unverified"
                        .to_string(),
                );
            }
        }
        let failed_commands = commands.iter().filter(|c| !c.ok).count();
        if failed_commands > 0 {
            remaining.push(format!(
                "{} failed; review their output before relying on the result",
                crate::util::plural(failed_commands, "command")
            ));
        }

        let verification_ok = verification
            .as_ref()
            .map(|report| report.ok)
            .unwrap_or(true);
        let plan_ok = plan.as_ref().map(|p| p.is_complete()).unwrap_or(true);
        let success = verification_ok && plan_ok;
        let partial = success && failed_tool_calls > 0;

        let audit = CompletionAudit::build(
            &files,
            &commands,
            verification.as_ref(),
            plan.as_ref(),
            success,
            &remaining,
        );
        FinalReport {
            goal: goal.to_string(),
            turns,
            tool_calls,
            failed_tool_calls,
            partial,
            files,
            commands,
            verification,
            plan,
            remaining,
            git,
            usage,
            success,
            audit,
        }
    }

    /// Recompute the audit after the report was amended (for example by a
    /// mode requirement or a self-review finding).
    pub fn refresh_audit(&mut self) {
        self.audit = CompletionAudit::build(
            &self.files,
            &self.commands,
            self.verification.as_ref(),
            self.plan.as_ref(),
            self.success,
            &self.remaining,
        );
    }

    /// Human-readable report. This is intentionally factual: it lists what
    /// was recorded and explicitly says when nothing was changed.
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("Task: {}\n", self.goal.trim()));
        out.push_str(&format!(
            "Execution: {}, {}, {} in / {} out tokens\n",
            crate::util::plural(self.turns as usize, "turn"),
            crate::util::plural(self.tool_calls as usize, "tool call"),
            self.usage.input_tokens,
            self.usage.output_tokens
        ));
        if self.failed_tool_calls > 0 {
            out.push_str(&format!(
                "Tool failures: {}{}\n",
                crate::util::plural(self.failed_tool_calls as usize, "call"),
                if self.partial {
                    " (recovered; the task still completed)"
                } else {
                    ""
                }
            ));
        }

        if self.files.is_empty() {
            out.push_str("Files: none modified\n");
        } else {
            out.push_str(&format!("Files: {} changed\n", self.files.len()));
            for file in self.files.iter().take(40) {
                out.push_str(&format!(
                    "  {} {} (via {}){}\n",
                    file.action,
                    file.path,
                    file.tool,
                    file.task_id
                        .as_ref()
                        .map(|t| format!(" [task {t}]"))
                        .unwrap_or_default()
                ));
            }
            if self.files.len() > 40 {
                out.push_str(&format!("  … {} more\n", self.files.len() - 40));
            }
        }

        if self.commands.is_empty() {
            out.push_str("Commands: none\n");
        } else {
            out.push_str(&format!("Commands: {}\n", self.commands.len()));
            for command in self.commands.iter().take(25) {
                let mark = if command.ok { "ok" } else { "FAIL" };
                out.push_str(&format!(
                    "  [{mark}] {} (via {}, {})\n",
                    command.command,
                    command.source,
                    crate::util::format_duration_ms(command.duration_ms)
                ));
            }
            if self.commands.len() > 25 {
                out.push_str(&format!("  … {} more\n", self.commands.len() - 25));
            }
        }

        match &self.verification {
            Some(report) => {
                out.push_str(&format!("Verification: {}\n", report.summary_line()));
                for command in report.commands.iter().filter(|c| !c.ok) {
                    out.push_str(&format!("  failed: {}\n", command.command));
                }
            }
            None => out.push_str("Verification: not run\n"),
        }

        if let Some(plan) = &self.plan {
            out.push_str(&format!("Plan: {}\n", plan.summary_line()));
            for (index, step) in plan.steps.iter().enumerate() {
                out.push_str(&format!(
                    "  {} {}. {}\n",
                    step.status.checkbox(),
                    index + 1,
                    step.title
                ));
            }
        }

        if self.remaining.is_empty() {
            out.push_str("Remaining issues: none recorded\n");
        } else {
            out.push_str("Remaining issues:\n");
            for issue in &self.remaining {
                out.push_str(&format!("  - {issue}\n"));
            }
        }

        if let Some(git) = &self.git {
            out.push_str("Git:\n");
            for line in git.lines().take(15) {
                out.push_str(&format!("  {line}\n"));
            }
        }

        out.push_str(&format!(
            "Completion: {} ({})\n",
            self.audit.verdict,
            self.audit
                .evidence
                .iter()
                .map(|item| format!("{} {}", if item.ok { "✓" } else { "·" }, item.kind))
                .collect::<Vec<_>>()
                .join(" ")
        ));
        for item in &self.audit.evidence {
            out.push_str(&format!("  {}: {}\n", item.kind, item.detail));
        }

        if !self.success {
            out.push_str("Result: incomplete — see remaining issues above.\n");
        } else if self.partial {
            out.push_str("Result: completed with recovered tool failures.\n");
        } else if self.files.is_empty() {
            out.push_str("Result: completed; no files changed.\n");
        } else if self
            .verification
            .as_ref()
            .map(|report| !report.skipped && report.ok)
            .unwrap_or(false)
        {
            out.push_str("Result: completed with recorded verification.\n");
        } else {
            out.push_str("Result: completed; the changes are unverified.\n");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{Plan, PlanStep, StepStatus};
    use crate::verify::{CommandOutcome, VerificationReport};

    fn change(path: &str, action: &str) -> FileChange {
        FileChange {
            path: path.into(),
            action: action.into(),
            tool: "edit".into(),
            before_hash: None,
            after_hash: None,
            before_bytes: None,
            after_bytes: None,
            at: "2026-01-01T00:00:00Z".into(),
            task_id: Some("t1".into()),
        }
    }

    #[test]
    fn the_audit_reports_verified_work_only_with_passing_checks() {
        let verification = VerificationReport {
            ok: true,
            skipped: false,
            commands: vec![CommandOutcome {
                cancelled: false,
                truncated: false,
                command: "cargo test".into(),
                ok: true,
                exit: Some(0),
                output: "ok".into(),
                duration_ms: 10,
                timed_out: false,
            }],
            at: "2026-01-01T00:00:00Z".into(),
        };
        let report = FinalReport::build(
            "fix it",
            2,
            3,
            0,
            &[change("src/lib.rs", "modified")],
            vec![],
            Some(verification),
            None,
            None,
            Usage::default(),
        );
        assert_eq!(report.audit.verdict, "verified");
        assert!(report.audit.is_verified());
        assert!(report.render().contains("Completion: verified"));
    }

    #[test]
    fn the_audit_calls_unchecked_changes_unverified() {
        let report = FinalReport::build(
            "fix it",
            2,
            3,
            0,
            &[change("src/lib.rs", "modified")],
            vec![],
            None,
            None,
            None,
            Usage::default(),
        );
        assert_eq!(report.audit.verdict, "unverified");
        assert!(report
            .audit
            .evidence
            .iter()
            .any(|item| item.kind == "verification" && !item.ok));
    }

    #[test]
    fn the_audit_reports_a_read_only_answer_as_reported() {
        let report = FinalReport::build(
            "where is auth implemented?",
            1,
            2,
            0,
            &[],
            vec![],
            None,
            None,
            None,
            Usage::default(),
        );
        assert_eq!(report.audit.verdict, "reported");
        assert!(report.audit.missing.is_empty());
    }

    #[test]
    fn the_audit_becomes_incomplete_when_the_report_is_amended() {
        let mut report = FinalReport::build(
            "fix it",
            2,
            3,
            0,
            &[change("src/lib.rs", "modified")],
            vec![],
            None,
            None,
            None,
            Usage::default(),
        );
        assert_eq!(report.audit.verdict, "unverified");
        report.success = false;
        report
            .remaining
            .push("mode `debug` requires passing checks".into());
        report.refresh_audit();
        assert_eq!(report.audit.verdict, "incomplete");
        assert_eq!(report.audit.missing.len(), 1);
    }

    #[test]
    fn reports_factual_completion_and_remaining_issues() {
        let verification = VerificationReport {
            ok: false,
            skipped: false,
            commands: vec![CommandOutcome {
                cancelled: false,
                truncated: false,
                command: "cargo test".into(),
                ok: false,
                exit: Some(1),
                output: "failed".into(),
                duration_ms: 10,
                timed_out: false,
            }],
            at: "2026-01-01T00:00:00Z".into(),
        };
        let plan = Plan::new(
            "goal",
            vec![PlanStep {
                title: "write tests".into(),
                status: StepStatus::Failed,
                note: String::new(),
                ..Default::default()
            }],
        );
        let report = FinalReport::build(
            "do work",
            2,
            3,
            0,
            &[change("src/a.rs", "modified")],
            vec![CommandRecord {
                command: "cargo test".into(),
                source: "verify".into(),
                ok: false,
                exit: Some(1),
                duration_ms: 10,
                timed_out: false,
            }],
            Some(verification),
            Some(plan),
            None,
            Usage {
                input_tokens: 10,
                output_tokens: 5,
            },
        );
        assert!(!report.success);
        let text = report.render();
        assert!(text.contains("modified src/a.rs"));
        assert!(text.contains("verification failed"));
        assert!(text.contains("plan step failed: write tests"));
        assert!(text.contains("Result: incomplete"));
        assert!(!text.contains("Result: completed"));
    }

    #[test]
    fn incomplete_plans_are_not_success() {
        let plan = Plan::new(
            "goal",
            vec![PlanStep {
                title: "finish work".into(),
                status: StepStatus::Pending,
                note: String::new(),
                ..Default::default()
            }],
        );
        let report = FinalReport::build(
            "do work",
            1,
            0,
            0,
            &[],
            vec![],
            None,
            Some(plan),
            None,
            Usage::default(),
        );
        assert!(!report.success);
        assert!(report.render().contains("plan has 1 unfinished step(s)"));
    }

    #[test]
    fn says_when_nothing_changed() {
        let report = FinalReport::build(
            "explain",
            1,
            0,
            0,
            &[],
            vec![],
            None,
            None,
            None,
            Usage::default(),
        );
        assert!(report.success);
        assert!(report.render().contains("Files: none modified"));
        assert!(report.render().contains("Verification: not run"));
    }

    #[test]
    fn unverified_changes_are_called_out() {
        let report = FinalReport::build(
            "change",
            1,
            1,
            0,
            &[change("a.rs", "created")],
            vec![],
            Some(VerificationReport::not_run()),
            None,
            None,
            Usage::default(),
        );
        assert!(report.remaining.iter().any(|r| r.contains("unverified")));
    }
}
