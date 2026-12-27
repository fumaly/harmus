//! Delivery preparation: turn a verified working tree into a reviewable
//! commit proposal, and commit it only with explicit approval.
//!
//! Safety properties, in order of importance:
//!
//! - Files the user had already changed before the session are never staged.
//! - Files the user had already staged are never committed: the proposal is
//!   blocked instead of mixing their work into the agent's commit.
//! - Nothing is pushed, tagged, or published.
//! - A commit requires verification that covers the changes and a clean
//!   review, unless the caller explicitly overrides with a reason.

use crate::evidence::VerificationEvidence;
use crate::git;
use crate::session::Session;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// One change in the delivery proposal.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryFile {
    pub path: String,
    /// Porcelain status code (`M`, `A`, `D`, `??`, ...).
    pub status: String,
    /// The file was already modified when the session started.
    pub pre_dirty: bool,
}

/// Why the proposal is not ready to commit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryBlocker {
    pub kind: String,
    pub detail: String,
}

/// A commit proposal, or the result of committing one.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryReport {
    pub branch: String,
    pub files: Vec<DeliveryFile>,
    /// Files that will be staged. Pre-dirty and unrelated files are excluded.
    pub staged: Vec<String>,
    pub blockers: Vec<DeliveryBlocker>,
    pub verification: Option<VerificationEvidence>,
    pub review_findings: usize,
    pub commit_message: String,
    pub diff_stat: String,
    /// Set after a successful commit.
    pub commit: Option<CommitInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitInfo {
    pub sha: String,
    pub short_sha: String,
    pub files: Vec<String>,
    pub message: String,
}

impl DeliveryReport {
    pub fn ready(&self) -> bool {
        self.commit.is_some() || (self.blockers.is_empty() && !self.staged.is_empty())
    }

    pub fn summary_line(&self) -> String {
        if let Some(commit) = &self.commit {
            return format!(
                "delivery: committed {} ({} file(s)) on {}",
                commit.short_sha,
                commit.files.len(),
                self.branch
            );
        }
        if !self.blockers.is_empty() {
            return format!("delivery: NOT READY — {} blocker(s)", self.blockers.len());
        }
        if self.staged.is_empty() {
            return "delivery: nothing to deliver".into();
        }
        format!(
            "delivery: ready to commit {} file(s) on {}",
            self.staged.len(),
            self.branch
        )
    }

    pub fn render(&self) -> String {
        let mut out = format!("{}\n", self.summary_line());
        out.push_str(&format!("  branch: {}\n", self.branch));
        if !self.files.is_empty() {
            out.push_str(&format!("  changes ({}):\n", self.files.len()));
            for file in self.files.iter().take(50) {
                out.push_str(&format!(
                    "    {:<4} {}{}\n",
                    file.status,
                    file.path,
                    if file.pre_dirty {
                        "  (changed before this session; not staged)"
                    } else {
                        ""
                    }
                ));
            }
        }
        if !self.diff_stat.trim().is_empty() {
            out.push_str("  diff:\n");
            for line in self.diff_stat.lines().take(30) {
                out.push_str(&format!("    {line}\n"));
            }
        }
        match &self.verification {
            Some(evidence) if evidence.ok && !evidence.unverified() => {
                out.push_str("  verification: passed\n");
            }
            Some(evidence) => {
                out.push_str(&format!("  verification: {}\n", evidence.summary_line()));
            }
            None => out.push_str("  verification: none recorded\n"),
        }
        if self.review_findings > 0 {
            out.push_str(&format!(
                "  review: {} high-severity finding(s)\n",
                self.review_findings
            ));
        }
        for blocker in &self.blockers {
            out.push_str(&format!(
                "  blocker [{}]: {}\n",
                blocker.kind, blocker.detail
            ));
        }
        if let Some(commit) = &self.commit {
            out.push_str(&format!(
                "  committed: {} — {}\n",
                commit.short_sha, commit.message
            ));
        } else if self.staged.is_empty() {
            out.push_str("  nothing would be committed\n");
        } else {
            out.push_str(&format!(
                "  proposed commit message:\n    {}\n",
                self.commit_message.replace('\n', "\n    ")
            ));
            out.push_str("  commit with: harmus deliver --commit --yes\n");
        }
        out
    }
}

/// Build a commit proposal for the session's changes.
///
/// `paths` limits the proposal to explicit paths; otherwise the session's
/// recorded changes are used.
pub fn prepare(
    root: &Path,
    session: &Session,
    paths: &[String],
    review_findings: usize,
) -> DeliveryReport {
    let wanted: Vec<String> = if paths.is_empty() {
        session
            .changes()
            .into_iter()
            .map(|change| {
                Path::new(&change.path)
                    .strip_prefix(root)
                    .map(|path| path.to_string_lossy().to_string())
                    .unwrap_or(change.path)
            })
            .collect()
    } else {
        paths.to_vec()
    };
    let pre_dirty: Vec<String> = wanted
        .iter()
        .filter(|path| session.is_pre_dirty(Path::new(path)))
        .cloned()
        .collect();
    let goal = session
        .messages()
        .iter()
        .find(|message| message.role == crate::types::Role::User)
        .map(|message| {
            message
                .content
                .iter()
                .map(|block| block.display())
                .collect::<Vec<_>>()
                .join(" ")
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .take(72)
                .collect::<String>()
        })
        .unwrap_or_default();
    prepare_with(
        root,
        &wanted,
        &pre_dirty,
        session.latest_evidence(),
        review_findings,
        &goal,
    )
}

/// Build a proposal from explicit inputs, for callers without a live session
/// (the `deliver` CLI, for example).
pub fn prepare_with(
    root: &Path,
    wanted: &[String],
    pre_dirty: &[String],
    evidence: Option<VerificationEvidence>,
    review_findings: usize,
    goal: &str,
) -> DeliveryReport {
    let mut report = DeliveryReport {
        branch: git::git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
            .unwrap_or_else(|_| "(unknown)".into())
            .trim()
            .to_string(),
        files: Vec::new(),
        staged: Vec::new(),
        blockers: Vec::new(),
        verification: None,
        review_findings,
        commit_message: String::new(),
        diff_stat: String::new(),
        commit: None,
    };

    let status = match git::status(root) {
        Ok(status) => status,
        Err(error) => {
            report.blockers.push(DeliveryBlocker {
                kind: "git".into(),
                detail: format!("cannot read the working tree: {error}"),
            });
            return report;
        }
    };

    for entry in &status {
        let selected = wanted.iter().any(|path| path == &entry.path);
        if !selected {
            continue;
        }
        let is_pre_dirty = pre_dirty.iter().any(|path| path == &entry.path);
        report.files.push(DeliveryFile {
            path: entry.path.clone(),
            status: entry.code.clone(),
            pre_dirty: is_pre_dirty,
        });
        if is_pre_dirty {
            report.blockers.push(DeliveryBlocker {
                kind: "pre-existing".into(),
                detail: format!(
                    "{} was already changed before this session and will not be staged",
                    entry.path
                ),
            });
        } else {
            report.staged.push(entry.path.clone());
        }
    }

    // Files the user staged themselves must not be folded into this commit.
    if let Ok(staged) = git::git(root, &["diff", "--cached", "--name-only"]) {
        let staged: Vec<&str> = staged
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        if !staged.is_empty() {
            report.blockers.push(DeliveryBlocker {
                kind: "staged".into(),
                detail: format!(
                    "the index already has staged changes ({}); commit or unstage them first so the proposal stays precise",
                    staged.join(", ")
                ),
            });
        }
    }

    report.verification = evidence;
    match &report.verification {
        Some(evidence) if evidence.unverified() => report.blockers.push(DeliveryBlocker {
            kind: "unverified".into(),
            detail: "the last verification ran no checks".into(),
        }),
        Some(evidence) if !evidence.ok => report.blockers.push(DeliveryBlocker {
            kind: "verification".into(),
            detail: "the last verification failed".into(),
        }),
        Some(evidence) if !evidence_covers(evidence, &report.staged) => {
            report.blockers.push(DeliveryBlocker {
                kind: "stale-verification".into(),
                detail: "verification ran before some of these changes were made".into(),
            })
        }
        Some(_) => {}
        None => report.blockers.push(DeliveryBlocker {
            kind: "unverified".into(),
            detail: "no verification evidence has been recorded".into(),
        }),
    }
    if review_findings > 0 {
        report.blockers.push(DeliveryBlocker {
            kind: "review".into(),
            detail: format!("{review_findings} high-severity review finding(s) remain"),
        });
    }
    if report.staged.is_empty() {
        report.blockers.push(DeliveryBlocker {
            kind: "empty".into(),
            detail: "no files are eligible to stage".into(),
        });
    }

    let mut diff_args: Vec<&str> = vec!["diff", "--stat", "--"];
    diff_args.extend(report.staged.iter().map(|path| path.as_str()));
    report.diff_stat = git::git(root, &diff_args).unwrap_or_default();
    report.commit_message = default_message(&report.files, goal);
    report
}

fn evidence_covers(evidence: &VerificationEvidence, files: &[String]) -> bool {
    if files.is_empty() {
        return false;
    }
    if evidence.files.is_empty() {
        // Evidence without an explicit file list cannot be shown to cover the
        // change; treat it as stale rather than assuming the best.
        return false;
    }
    files
        .iter()
        .all(|file| evidence.files.iter().any(|known| known == file))
}

/// A deterministic commit message based on the change set.
pub fn default_message(files: &[DeliveryFile], goal: &str) -> String {
    let added = files
        .iter()
        .filter(|file| file.status.contains('A') || file.status == "??")
        .count();
    let deleted = files
        .iter()
        .filter(|file| file.status.contains('D'))
        .count();
    let modified = files.len().saturating_sub(added + deleted);
    let mut summary = Vec::new();
    if added > 0 {
        summary.push(format!("add {added} file(s)"));
    }
    if modified > 0 {
        summary.push(format!("update {modified} file(s)"));
    }
    if deleted > 0 {
        summary.push(format!("remove {deleted} file(s)"));
    }
    let subject = if summary.is_empty() {
        "update project files".to_string()
    } else {
        summary.join(", ")
    };
    let subject = if goal.is_empty() {
        subject
    } else {
        format!("{subject}: {goal}")
    };
    let subject = crate::util::truncate_str(&subject, 72);
    let mut message = subject;
    message.push_str("\n\nFiles:\n");
    for file in files.iter().take(40) {
        message.push_str(&format!("- {}\n", file.path));
    }
    if files.len() > 40 {
        message.push_str(&format!("- … and {} more\n", files.len() - 40));
    }
    message
}

/// Stage and commit exactly the proposed files.
///
/// Refuses when the index already has staged changes, when the proposal has
/// blockers, or when nothing is proposed. The caller is responsible for
/// asking the user; this function only executes an approved action.
pub fn commit(
    root: &Path,
    report: &mut DeliveryReport,
    message: &str,
    explicit_override: bool,
) -> Result<CommitInfo, String> {
    if report.staged.is_empty() {
        return Err("delivery: nothing to commit".into());
    }
    if !explicit_override {
        if let Some(blocker) = report.blockers.iter().find(|b| b.kind != "empty") {
            return Err(format!(
                "delivery: refusing to commit while a blocker remains [{}]: {}",
                blocker.kind, blocker.detail
            ));
        }
    }
    let already_staged = git::git(root, &["diff", "--cached", "--name-only"])?;
    if !already_staged.trim().is_empty() {
        return Err(
            "delivery: the index already has staged changes; unstage them before committing".into(),
        );
    }
    let mut args: Vec<&str> = vec!["add", "--"];
    args.extend(report.staged.iter().map(|path| path.as_str()));
    git::git(root, &args)?;
    let staged_now = git::git(root, &["diff", "--cached", "--name-only"])?;
    let staged_now: Vec<String> = staged_now
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    let unexpected: Vec<&String> = staged_now
        .iter()
        .filter(|path| !report.staged.contains(path))
        .collect();
    if !unexpected.is_empty() {
        // Unstage only what this function staged; never touch user state.
        let mut reset: Vec<&str> = vec!["reset", "--quiet", "--"];
        reset.extend(report.staged.iter().map(|path| path.as_str()));
        let _ = git::git(root, &reset);
        return Err(format!(
            "delivery: refusing to commit because unrelated files were in the index: {}",
            unexpected
                .iter()
                .map(|path| path.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    git::git(root, &["commit", "-m", message])?;
    let sha = git::git(root, &["rev-parse", "HEAD"])?.trim().to_string();
    let short_sha = sha.chars().take(8).collect::<String>();
    let info = CommitInfo {
        sha,
        short_sha,
        files: staged_now,
        message: message.to_string(),
    };
    report.commit = Some(info.clone());
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn repo() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("harmus-deliver-{}", crate::util::short_id()));
        std::fs::create_dir_all(&dir).unwrap();
        git::git(&dir, &["init", "-q"]).unwrap();
        git::git(&dir, &["config", "user.email", "test@example.com"]).unwrap();
        git::git(&dir, &["config", "user.name", "Test"]).unwrap();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        git::git(&dir, &["add", "a.txt"]).unwrap();
        git::git(&dir, &["commit", "-qm", "initial"]).unwrap();
        dir
    }

    fn session(root: &Path) -> Session {
        Session::new(
            root.to_path_buf(),
            root.to_path_buf(),
            "mock/echo".into(),
            Vec::new(),
            String::new(),
        )
    }

    fn evidence_for(session: &Session, files: &[&str], ok: bool) -> VerificationEvidence {
        let report = crate::verify::VerificationReport {
            ok,
            skipped: false,
            commands: vec![crate::verify::CommandOutcome {
                command: "cargo check".into(),
                ok,
                exit: Some(if ok { 0 } else { 1 }),
                output: String::new(),
                duration_ms: 1,
                timed_out: false,
                cancelled: false,
                truncated: false,
            }],
            at: "2026-01-01T00:00:00Z".into(),
        };
        let files: Vec<String> = files.iter().map(|file| file.to_string()).collect();
        VerificationEvidence::from_report(&session.id, &report, None, &files, 1)
    }

    #[test]
    fn prepares_a_proposal_and_blocks_without_verification() {
        let dir = repo();
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        let session = session(&dir);
        session.record_change(Path::new("a.txt"), "edit", "write", None, Some("two\n"));
        let report = prepare(&dir, &session, &[], 0);
        assert_eq!(report.staged, vec!["a.txt".to_string()]);
        assert!(report.blockers.iter().any(|b| b.kind == "unverified"));
        assert!(!report.ready());
        assert!(report.render().contains("NOT READY"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn commits_only_proposed_files_with_approval() {
        let dir = repo();
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        std::fs::write(dir.join("b.txt"), "new\n").unwrap();
        let session = session(&dir);
        session.record_change(Path::new("a.txt"), "edit", "write", None, Some("two\n"));
        let evidence = evidence_for(&session, &["a.txt"], true);
        let _ = session.record_evidence(&evidence);
        let mut report = prepare(&dir, &session, &[], 0);
        assert!(report.ready(), "{:?}", report.blockers);
        let info = commit(&dir, &mut report, "update a", false).unwrap();
        assert_eq!(info.files, vec!["a.txt".to_string()]);
        let status = git::status(&dir).unwrap();
        assert!(
            status.iter().any(|entry| entry.path == "b.txt"),
            "b.txt must remain untracked: {status:?}"
        );
        assert!(!status.iter().any(|entry| entry.path == "a.txt"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_to_commit_failed_verification_without_override() {
        let dir = repo();
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        let session = session(&dir);
        session.record_change(Path::new("a.txt"), "edit", "write", None, Some("two\n"));
        let _ = session.record_evidence(&evidence_for(&session, &["a.txt"], false));
        let mut report = prepare(&dir, &session, &[], 0);
        assert!(!report.ready());
        let error = commit(&dir, &mut report, "update a", false).unwrap_err();
        assert!(error.contains("blocker"), "{error}");
        assert!(repo_head(&dir).is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn never_stages_pre_existing_changes() {
        let dir = repo();
        std::fs::write(dir.join("a.txt"), "user edit\n").unwrap();
        let session = session(&dir);
        session.set_pre_dirty(vec![PathBuf::from("a.txt")]);
        session.record_change(Path::new("a.txt"), "edit", "write", None, Some("two\n"));
        let _ = session.record_evidence(&evidence_for(&session, &["a.txt"], true));
        let report = prepare(&dir, &session, &[], 0);
        assert!(report.staged.is_empty());
        assert!(report
            .blockers
            .iter()
            .any(|blocker| blocker.kind == "pre-existing"));
        assert!(report
            .files
            .iter()
            .any(|file| file.path == "a.txt" && file.pre_dirty));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_when_the_index_already_has_staged_work() {
        let dir = repo();
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        std::fs::write(dir.join("c.txt"), "staged\n").unwrap();
        git::git(&dir, &["add", "c.txt"]).unwrap();
        let session = session(&dir);
        session.record_change(Path::new("a.txt"), "edit", "write", None, Some("two\n"));
        let _ = session.record_evidence(&evidence_for(&session, &["a.txt"], true));
        let mut report = prepare(&dir, &session, &[], 0);
        assert!(report
            .blockers
            .iter()
            .any(|blocker| blocker.kind == "staged"));
        assert!(commit(&dir, &mut report, "update a", true).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn verification_for_other_files_does_not_count_as_coverage() {
        let dir = repo();
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        std::fs::write(dir.join("d.txt"), "new\n").unwrap();
        let session = session(&dir);
        session.record_change(Path::new("a.txt"), "edit", "write", None, Some("two\n"));
        session.record_change(Path::new("d.txt"), "write", "write", None, Some("new\n"));
        let _ = session.record_evidence(&evidence_for(&session, &["a.txt"], true));
        let report = prepare(&dir, &session, &[], 0);
        assert_eq!(report.staged.len(), 2);
        assert!(
            report
                .blockers
                .iter()
                .any(|b| b.kind == "stale-verification"),
            "{:?}",
            report.blockers
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn message_is_deterministic_and_bounded() {
        let files = vec![
            DeliveryFile {
                path: "src/new.rs".into(),
                status: "??".into(),
                pre_dirty: false,
            },
            DeliveryFile {
                path: "src/old.rs".into(),
                status: "M".into(),
                pre_dirty: false,
            },
        ];
        let message = default_message(&files, "add auth");
        assert!(
            message.starts_with("add 1 file(s), update 1 file(s): add auth"),
            "{message}"
        );
        assert!(message.contains("- src/new.rs"));
    }

    fn repo_head(dir: &Path) -> Option<String> {
        git::git(dir, &["rev-parse", "HEAD"]).ok()
    }
}
