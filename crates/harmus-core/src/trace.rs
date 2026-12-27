//! Structured execution traces.
//!
//! Each session writes one JSONL file to `.harmus/traces/<session>.jsonl`.
//! Records are derived from `AgentEvent`s and carry timing, tool names, token
//! usage, and verification outcomes. Payloads are truncated and every string
//! is passed through secret redaction, so traces never become a credential
//! leak or an unbounded disk consumer.

use crate::agent::AgentEvent;
use crate::config::ObservabilitySettings;
use crate::security::redact_secrets;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Maximum characters kept from any single payload field.
const MAX_FIELD: usize = 600;

/// A writer shared by the agent hooks for one session.
#[derive(Clone)]
pub struct Tracer {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    max_bytes: u64,
    session: String,
}

impl Tracer {
    /// Open a trace for `session`. Returns `None` when tracing is disabled or
    /// the directory cannot be created, and never fails the agent turn.
    pub fn start(root: &Path, session: &str, settings: &ObservabilitySettings) -> Option<Tracer> {
        if !settings.enabled {
            return None;
        }
        let dir = root.join(crate::AGENT_DIR).join("traces");
        if std::fs::create_dir_all(&dir).is_err() {
            return None;
        }
        let path = dir.join(format!("{session}.jsonl"));
        if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > settings.max_bytes {
            // Rotate rather than grow without bound. The previous trace stays
            // on disk with a clear suffix.
            let _ = std::fs::rename(&path, dir.join(format!("{session}.1.jsonl")));
        }
        Some(Tracer {
            inner: Arc::new(Inner {
                path,
                max_bytes: settings.max_bytes,
                session: session.to_string(),
            }),
        })
    }

    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    pub fn session(&self) -> &str {
        &self.inner.session
    }

    /// Append one event. Failures are ignored: tracing must never break a turn.
    pub fn record(&self, event: &AgentEvent) {
        let Some((kind, mut payload)) = describe(event) else {
            return;
        };
        payload["type"] = json!(kind);
        payload["at"] = json!(crate::util::timestamp_iso());
        payload["session"] = json!(self.inner.session);
        if let Ok(line) = serde_json::to_string(&payload) {
            if let Ok(metadata) = std::fs::metadata(&self.inner.path) {
                if metadata.len() > self.inner.max_bytes {
                    return;
                }
            }
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.inner.path)
            {
                let _ = writeln!(file, "{line}");
            }
        }
    }
}

fn describe(event: &AgentEvent) -> Option<(&'static str, serde_json::Value)> {
    let payload = match event {
        AgentEvent::TurnStart { turn } => ("turn.start", json!({ "turn": turn })),
        AgentEvent::TurnEnd { turn } => ("turn.end", json!({ "turn": turn })),
        AgentEvent::Usage { usage } => (
            "usage",
            json!({
                "inputTokens": usage.input_tokens,
                "outputTokens": usage.output_tokens,
            }),
        ),
        AgentEvent::ToolStart { name, input } => (
            "tool.start",
            json!({ "tool": redacted(name), "input": redacted(&input.to_string()) }),
        ),
        AgentEvent::ToolEnd {
            name,
            output,
            error,
            duration_ms,
        } => (
            "tool.end",
            json!({
                "tool": redacted(name),
                "ok": !error,
                "durationMs": duration_ms,
                "output": redacted(output),
            }),
        ),
        AgentEvent::Verification {
            ok,
            skipped,
            summary,
        } => (
            "verification",
            json!({ "ok": ok, "skipped": skipped, "summary": redacted(summary) }),
        ),
        AgentEvent::Subagent {
            role,
            status,
            summary,
        } => (
            "subagent",
            json!({
                "role": redacted(role),
                "status": redacted(status),
                "summary": redacted(summary),
            }),
        ),
        AgentEvent::Task {
            id,
            title,
            agent,
            status,
            summary,
        } => (
            "task",
            json!({
                "id": redacted(id),
                "title": redacted(title),
                "agent": redacted(agent),
                "status": redacted(status),
                "summary": redacted(summary),
            }),
        ),
        AgentEvent::Workflow {
            name,
            status,
            summary,
        } => (
            "workflow",
            json!({
                "name": redacted(name),
                "status": redacted(status),
                "summary": redacted(summary),
            }),
        ),
        AgentEvent::TaskProgress {
            id,
            agent,
            turns,
            tool_calls,
            tokens,
            elapsed_ms,
        } => (
            "task.progress",
            json!({
                "id": redacted(id),
                "agent": redacted(agent),
                "turns": turns,
                "toolCalls": tool_calls,
                "tokens": tokens,
                "elapsedMs": elapsed_ms,
            }),
        ),
        AgentEvent::Artifact {
            task_id,
            kind,
            title,
        } => (
            "artifact",
            json!({
                "taskId": redacted(task_id),
                "kind": redacted(kind),
                "title": redacted(title),
            }),
        ),
        AgentEvent::Integration {
            task_id,
            status,
            summary,
        } => (
            "integration",
            json!({
                "taskId": redacted(task_id),
                "status": redacted(status),
                "summary": redacted(summary),
            }),
        ),
        AgentEvent::Notice { text } => ("notice", json!({ "text": redacted(text) })),
        AgentEvent::Compaction {
            removed,
            kept,
            before_tokens,
            after_tokens,
        } => (
            "compaction",
            json!({
                "removed": removed,
                "kept": kept,
                "beforeTokens": before_tokens,
                "afterTokens": after_tokens,
            }),
        ),
        AgentEvent::Plan { plan } => ("plan", json!({ "plan": redacted(&plan.to_string()) })),
        _ => return None,
    };
    Some(payload)
}

fn redacted(text: &str) -> String {
    let redacted = redact_secrets(text);
    match redacted.char_indices().nth(MAX_FIELD) {
        Some((index, _)) => {
            let mut out = redacted[..index].to_string();
            out.push_str("… (truncated)");
            out
        }
        None => redacted,
    }
}

/// One record as read back from disk.
pub type TraceRecord = serde_json::Value;

/// Read the trace for a session, newest file first.
pub fn read(root: &Path, session: &str) -> Vec<TraceRecord> {
    let path = root
        .join(crate::AGENT_DIR)
        .join("traces")
        .join(format!("{session}.jsonl"));
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// Summary counts for a trace.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceSummary {
    pub events: usize,
    pub turns: usize,
    pub tool_calls: usize,
    pub tool_failures: usize,
    pub tool_ms: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub verifications: usize,
    pub verification_failures: usize,
    pub first_at: String,
    pub last_at: String,
}

pub fn summarize(records: &[TraceRecord]) -> TraceSummary {
    let mut summary = TraceSummary::default();
    for record in records {
        summary.events += 1;
        let kind = record.get("type").and_then(|v| v.as_str()).unwrap_or("");
        summary.first_at = record
            .get("at")
            .and_then(|v| v.as_str())
            .unwrap_or(&summary.first_at)
            .to_string();
        summary.last_at = record
            .get("at")
            .and_then(|v| v.as_str())
            .unwrap_or(&summary.last_at)
            .to_string();
        match kind {
            "turn.start" => summary.turns += 1,
            "tool.start" => summary.tool_calls += 1,
            "tool.end" => {
                summary.tool_ms += record
                    .get("durationMs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                if record.get("ok").and_then(|v| v.as_bool()) == Some(false) {
                    summary.tool_failures += 1;
                }
            }
            "usage" => {
                summary.input_tokens += record
                    .get("inputTokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                summary.output_tokens += record
                    .get("outputTokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
            }
            "verification" => {
                summary.verifications += 1;
                if record.get("ok").and_then(|v| v.as_bool()) == Some(false) {
                    summary.verification_failures += 1;
                }
            }
            _ => {}
        }
    }
    summary
}

/// Render a trace as a compact timeline.
pub fn render(records: &[TraceRecord]) -> String {
    if records.is_empty() {
        return "No trace recorded for this session.".into();
    }
    let summary = summarize(records);
    let mut out = format!(
        "trace: {} event(s) · {} turn(s) · {} tool call(s) ({} failed, {} ms) · {} in / {} out\n",
        summary.events,
        summary.turns,
        summary.tool_calls,
        summary.tool_failures,
        summary.tool_ms,
        summary.input_tokens,
        summary.output_tokens
    );
    out.push_str(&format!(
        "  window: {} → {}\n",
        summary.first_at, summary.last_at
    ));
    out.push_str(&format!(
        "  verification: {} run(s), {} failed\n",
        summary.verifications, summary.verification_failures
    ));
    for record in records.iter().rev().take(40).rev() {
        let at = record.get("at").and_then(|v| v.as_str()).unwrap_or("");
        let kind = record.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let detail = match kind {
            "tool.start" => record
                .get("tool")
                .and_then(|v| v.as_str())
                .map(|tool| format!(" {tool}"))
                .unwrap_or_default(),
            "tool.end" => format!(
                " {} {} ms{}",
                record.get("tool").and_then(|v| v.as_str()).unwrap_or(""),
                record
                    .get("durationMs")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0),
                if record.get("ok").and_then(|v| v.as_bool()) == Some(false) {
                    " (failed)"
                } else {
                    ""
                }
            ),
            "task" | "subagent" | "workflow" => format!(
                " {} · {}",
                record
                    .get("agent")
                    .or_else(|| record.get("role"))
                    .or_else(|| record.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
                record.get("status").and_then(|v| v.as_str()).unwrap_or("")
            ),
            "verification" => format!(
                " {}",
                record.get("summary").and_then(|v| v.as_str()).unwrap_or("")
            ),
            _ => String::new(),
        };
        out.push_str(&format!("  {at}  {kind}{detail}\n"));
    }
    if records.len() > 40 {
        out.push_str(&format!("  … {} earlier event(s)\n", records.len() - 40));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("harmus-trace-{}", crate::util::short_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn records_and_summarizes_events_without_secrets() {
        let dir = root();
        let settings = ObservabilitySettings {
            enabled: true,
            max_bytes: 1_000_000,
        };
        let tracer = Tracer::start(&dir, "s1", &settings).unwrap();
        tracer.record(&AgentEvent::TurnStart { turn: 1 });
        tracer.record(&AgentEvent::ToolStart {
            name: "bash".into(),
            input: json!({ "command": "echo sk-abc123456789012345678901234567890" }),
        });
        tracer.record(&AgentEvent::ToolEnd {
            name: "bash".into(),
            output: "ok".into(),
            error: false,
            duration_ms: 12,
        });
        tracer.record(&AgentEvent::Usage {
            usage: crate::types::Usage {
                input_tokens: 10,
                output_tokens: 4,
            },
        });
        tracer.record(&AgentEvent::Verification {
            ok: false,
            skipped: false,
            summary: "build failed".into(),
        });
        let records = read(&dir, "s1");
        assert_eq!(records.len(), 5);
        let text = std::fs::read_to_string(tracer.path()).unwrap();
        assert!(
            !text.contains("sk-abc123456789012345678901234567890"),
            "trace must redact secrets: {text}"
        );
        let summary = summarize(&records);
        assert_eq!(summary.turns, 1);
        assert_eq!(summary.tool_calls, 1);
        assert_eq!(summary.tool_ms, 12);
        assert_eq!(summary.input_tokens, 10);
        assert_eq!(summary.verification_failures, 1);
        assert!(render(&records).contains("verification"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn disabled_tracing_writes_nothing() {
        let dir = root();
        let settings = ObservabilitySettings::default();
        let settings = ObservabilitySettings {
            enabled: false,
            ..settings
        };
        assert!(Tracer::start(&dir, "s1", &settings).is_none());
        assert!(!dir.join(".harmus/traces/s1.jsonl").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_full_trace_rotates_instead_of_growing() {
        let dir = root();
        let settings = ObservabilitySettings {
            enabled: true,
            max_bytes: 4 * 1024,
        };
        let tracer = Tracer::start(&dir, "s1", &settings).unwrap();
        for turn in 0..400 {
            tracer.record(&AgentEvent::TurnStart { turn });
        }
        let first_len = std::fs::metadata(tracer.path()).unwrap().len();
        assert!(first_len > 0);
        let rotated = Tracer::start(&dir, "s1", &settings).unwrap();
        assert!(dir.join(".harmus/traces/s1.1.jsonl").exists());
        assert_eq!(rotated.path(), tracer.path());
        assert!(!rotated.path().exists());
        rotated.record(&AgentEvent::TurnStart { turn: 0 });
        let rotated_len = std::fs::metadata(rotated.path()).unwrap().len();
        assert!(rotated_len < first_len, "{rotated_len} < {first_len}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn oversized_payloads_are_truncated() {
        let dir = root();
        let tracer = Tracer::start(&dir, "s1", &ObservabilitySettings::default()).unwrap();
        tracer.record(&AgentEvent::ToolStart {
            name: "write".into(),
            input: json!({ "content": "x".repeat(5_000) }),
        });
        let records = read(&dir, "s1");
        let input = records[0].get("input").and_then(|v| v.as_str()).unwrap();
        assert!(input.chars().count() < 1_000, "{}", input.len());
        assert!(input.ends_with("(truncated)"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
