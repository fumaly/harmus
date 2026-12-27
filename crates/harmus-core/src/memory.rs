//! Persistent project intelligence: structured, reviewable memory entries
//! that survive sessions.
//!
//! Two stores exist: the project store (`.harmus/memory.jsonl`, shared with
//! the repository) and the global store (`~/.harmus/memory.jsonl`, reusable
//! across projects). Entries are appended as JSONL records; updates and
//! deletions are appended too, so the file is easy to audit and never needs
//! an in-place rewrite.
//!
//! Memory is deliberately narrow. It holds durable facts about the project —
//! architecture, conventions, commands, decisions, known issues — not a
//! transcript. Duplicate text updates the existing entry, credential-shaped
//! text is refused, and the agent records entries explicitly rather than
//! summarizing every session.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// What a memory entry describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryKind {
    Architecture,
    Module,
    Dependency,
    Convention,
    Command,
    Decision,
    Issue,
    Solution,
    Note,
}

impl MemoryKind {
    pub const ALL: &'static [MemoryKind] = &[
        MemoryKind::Architecture,
        MemoryKind::Module,
        MemoryKind::Dependency,
        MemoryKind::Convention,
        MemoryKind::Command,
        MemoryKind::Decision,
        MemoryKind::Issue,
        MemoryKind::Solution,
        MemoryKind::Note,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            MemoryKind::Architecture => "architecture",
            MemoryKind::Module => "module",
            MemoryKind::Dependency => "dependency",
            MemoryKind::Convention => "convention",
            MemoryKind::Command => "command",
            MemoryKind::Decision => "decision",
            MemoryKind::Issue => "issue",
            MemoryKind::Solution => "solution",
            MemoryKind::Note => "note",
        }
    }

    pub fn parse(raw: &str) -> Option<MemoryKind> {
        match raw.trim().to_lowercase().as_str() {
            "architecture" | "arch" => Some(MemoryKind::Architecture),
            "module" | "modules" => Some(MemoryKind::Module),
            "dependency" | "dependencies" | "dep" => Some(MemoryKind::Dependency),
            "convention" | "conventions" | "style" => Some(MemoryKind::Convention),
            "command" | "commands" | "build" | "test" => Some(MemoryKind::Command),
            "decision" | "adr" => Some(MemoryKind::Decision),
            "issue" | "bug" | "known-issue" => Some(MemoryKind::Issue),
            "solution" | "fix" | "solved" => Some(MemoryKind::Solution),
            "note" | "fact" => Some(MemoryKind::Note),
            _ => None,
        }
    }
}

/// Where an entry lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryScope {
    Project,
    Global,
}

impl MemoryScope {
    pub fn as_str(self) -> &'static str {
        match self {
            MemoryScope::Project => "project",
            MemoryScope::Global => "global",
        }
    }

    pub fn parse(raw: &str) -> Option<MemoryScope> {
        match raw.trim().to_lowercase().as_str() {
            "project" | "repo" | "local" => Some(MemoryScope::Project),
            "global" | "user" => Some(MemoryScope::Global),
            _ => None,
        }
    }
}

/// One memory entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryEntry {
    pub id: String,
    pub kind: MemoryKind,
    pub text: String,
    pub scope: MemoryScope,
    /// Where the fact came from (`agent`, `user`, a session id, a file path).
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
    /// When the fact was last checked against the source code or a user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_at: Option<String>,
    /// Author-stated confidence: `low`, `medium`, or `high`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

impl MemoryEntry {
    pub fn render(&self) -> String {
        let mut out = format!(
            "[{}] {} ({})",
            self.id,
            self.kind.as_str(),
            self.scope.as_str()
        );
        if self.pinned {
            out.push_str(" · pinned");
        }
        out.push_str(&format!("\n  {}", self.text));
        if !self.files.is_empty() {
            out.push_str(&format!("\n  files: {}", self.files.join(", ")));
        }
        if !self.source.is_empty() {
            out.push_str(&format!("\n  source: {}", self.source));
        }
        match (&self.confidence, &self.verified_at) {
            (Some(confidence), Some(verified)) => out.push_str(&format!(
                "\n  confidence: {confidence} · last verified: {verified}"
            )),
            (Some(confidence), None) => {
                out.push_str(&format!("\n  confidence: {confidence} · never verified"))
            }
            (None, Some(verified)) => out.push_str(&format!("\n  last verified: {verified}")),
            (None, None) => out.push_str(&format!("\n  unverified (recorded {})", self.created_at)),
        }
        out
    }

    pub fn index_line(&self) -> String {
        format!(
            "- ({}·{}) {}",
            self.kind.as_str(),
            self.id,
            crate::util::truncate_str(&self.text.replace('\n', " "), 220)
        )
    }

    fn expired(&self, now: &str) -> bool {
        self.expires_at
            .as_deref()
            .map(|expires| expires <= now)
            .unwrap_or(false)
    }
}

/// The loaded stores.
#[derive(Debug, Clone, Default)]
pub struct MemoryStore {
    pub entries: Vec<MemoryEntry>,
    /// Problems encountered while loading (corrupt lines, unreadable files).
    pub issues: Vec<String>,
}

/// Result of an add: the stored entry and whether it updated an existing one.
#[derive(Debug, Clone)]
pub struct AddOutcome {
    pub entry: MemoryEntry,
    pub duplicate: bool,
}

const MAX_TEXT: usize = 2000;
const MAX_ENTRIES: usize = 2000;

/// The project memory file.
pub fn project_path(root: &Path) -> PathBuf {
    root.join(crate::AGENT_DIR).join("memory.jsonl")
}

/// The global memory file.
pub fn global_path() -> PathBuf {
    crate::util::global_agent_dir().join("memory.jsonl")
}

fn path_for(root: &Path, scope: MemoryScope) -> PathBuf {
    match scope {
        MemoryScope::Project => project_path(root),
        MemoryScope::Global => global_path(),
    }
}

/// Load both stores, dropping expired entries.
pub fn load(root: &Path) -> MemoryStore {
    let mut store = MemoryStore::default();
    let now = crate::util::timestamp_iso();
    for scope in [MemoryScope::Project, MemoryScope::Global] {
        let path = path_for(root, scope);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut entries: Vec<MemoryEntry> = Vec::new();
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                store.issues.push(format!(
                    "{}:{} is not valid JSON and was skipped",
                    path.display(),
                    index + 1
                ));
                continue;
            };
            match value.get("type").and_then(|v| v.as_str()) {
                Some("memory") => {
                    if let Some(entry) = value
                        .get("entry")
                        .and_then(|v| serde_json::from_value::<MemoryEntry>(v.clone()).ok())
                    {
                        if let Some(existing) = entries.iter_mut().find(|e| e.id == entry.id) {
                            *existing = entry;
                        } else {
                            entries.push(entry);
                        }
                    }
                }
                Some("delete") => {
                    if let Some(id) = value.get("id").and_then(|v| v.as_str()) {
                        entries.retain(|entry| entry.id != id);
                    }
                }
                _ => {}
            }
        }
        for mut entry in entries {
            if entry.expired(&now) {
                continue;
            }
            entry.scope = scope;
            store.entries.push(entry);
        }
    }
    store
        .entries
        .sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)));
    store
}

/// Add a memory entry. Identical text in the same store updates the existing
/// entry instead of creating a duplicate.
#[allow(clippy::too_many_arguments)]
pub fn add(
    root: &Path,
    scope: MemoryScope,
    kind: MemoryKind,
    text: &str,
    source: &str,
    files: Vec<String>,
    tags: Vec<String>,
    pinned: bool,
    expires_at: Option<String>,
) -> Result<AddOutcome, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("memory: the entry text must not be empty".into());
    }
    if text.chars().count() > MAX_TEXT {
        return Err(format!(
            "memory: keep entries under {MAX_TEXT} characters; store the detail in a file and record a pointer"
        ));
    }
    if crate::security::redact_secrets(text) != text {
        return Err(
            "memory: refusing to store credential-shaped text. Remove the secret and record how to find it instead."
                .into(),
        );
    }
    if text.contains("<<<<<<< ") || text.contains(">>>>>>> ") {
        return Err("memory: refusing to store merge conflict markers".into());
    }

    let store = load(root);
    let normalized = normalize(text);
    if let Some(existing) = store
        .entries
        .iter()
        .find(|entry| entry.scope == scope && normalize(&entry.text) == normalized)
    {
        let mut updated = existing.clone();
        updated.updated_at = crate::util::timestamp_iso();
        for file in files {
            if !updated.files.contains(&file) {
                updated.files.push(file);
            }
        }
        for tag in tags {
            if !updated.tags.contains(&tag) {
                updated.tags.push(tag);
            }
        }
        if pinned {
            updated.pinned = true;
        }
        if expires_at.is_some() {
            updated.expires_at = expires_at;
        }
        append(
            root,
            scope,
            &serde_json::json!({ "type": "memory", "entry": updated }),
        )?;
        return Ok(AddOutcome {
            entry: updated,
            duplicate: true,
        });
    }

    if store.entries.iter().filter(|e| e.scope == scope).count() >= MAX_ENTRIES {
        return Err(format!(
            "memory: the {} store already has {MAX_ENTRIES} entries; prune old entries first (`harmus memory prune`)",
            scope.as_str()
        ));
    }

    let now = crate::util::timestamp_iso();
    let entry = MemoryEntry {
        id: format!("m-{}", crate::util::short_id()),
        kind,
        text: text.to_string(),
        scope,
        source: source.trim().to_string(),
        files,
        tags,
        created_at: now.clone(),
        updated_at: now,
        verified_at: None,
        confidence: None,
        pinned,
        expires_at,
    };
    append(
        root,
        scope,
        &serde_json::json!({ "type": "memory", "entry": entry }),
    )?;
    Ok(AddOutcome {
        entry,
        duplicate: false,
    })
}

fn append(root: &Path, scope: MemoryScope, record: &serde_json::Value) -> Result<(), String> {
    let path = path_for(root, scope);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let mut line = serde_json::to_string(record).map_err(|e| format!("memory: {e}"))?;
    line.push('\n');
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    file.write_all(line.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Remove an entry by id or unique id prefix.
pub fn forget(root: &Path, id: &str) -> Result<MemoryEntry, String> {
    let store = load(root);
    let id = id.trim();
    let matches: Vec<&MemoryEntry> = store
        .entries
        .iter()
        .filter(|entry| entry.id == id || entry.id.starts_with(id))
        .collect();
    match matches.len() {
        0 => Err(format!("memory: no entry matching `{id}`")),
        1 => {
            let entry = matches[0].clone();
            append(
                root,
                entry.scope,
                &serde_json::json!({ "type": "delete", "id": entry.id, "at": crate::util::timestamp_iso() }),
            )?;
            Ok(entry)
        }
        _ => Err(format!(
            "memory: `{id}` matches {} entries; use a longer id prefix",
            matches.len()
        )),
    }
}

/// Delete expired entries from disk. Returns the number removed.
pub fn prune_expired(root: &Path) -> usize {
    let now = crate::util::timestamp_iso();
    let mut removed = 0;
    for scope in [MemoryScope::Project, MemoryScope::Global] {
        let path = path_for(root, scope);
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut entries: Vec<MemoryEntry> = Vec::new();
        for line in text.lines() {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            match value.get("type").and_then(|v| v.as_str()) {
                Some("memory") => {
                    if let Some(entry) = value
                        .get("entry")
                        .and_then(|v| serde_json::from_value::<MemoryEntry>(v.clone()).ok())
                    {
                        if let Some(existing) = entries.iter_mut().find(|e| e.id == entry.id) {
                            *existing = entry;
                        } else {
                            entries.push(entry);
                        }
                    }
                }
                Some("delete") => {
                    if let Some(id) = value.get("id").and_then(|v| v.as_str()) {
                        entries.retain(|entry| entry.id != id);
                    }
                }
                _ => {}
            }
        }
        let expired: Vec<&MemoryEntry> = entries.iter().filter(|e| e.expired(&now)).collect();
        if expired.is_empty() {
            continue;
        }
        for entry in &expired {
            let _ = append(
                root,
                scope,
                &serde_json::json!({ "type": "delete", "id": entry.id, "at": now }),
            );
            removed += 1;
        }
    }
    removed
}

/// Search both stores by keyword relevance.
pub fn search(root: &Path, query: &str, limit: usize) -> Vec<MemoryEntry> {
    let store = load(root);
    let tokens = tokenize(query);
    let mut scored: Vec<(f64, &MemoryEntry)> = store
        .entries
        .iter()
        .filter_map(|entry| {
            let score = if tokens.is_empty() {
                if entry.pinned {
                    1.0
                } else {
                    0.0
                }
            } else {
                relevance(entry, &tokens)
            };
            (score > 0.0).then_some((score, entry))
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.updated_at.cmp(&a.1.updated_at))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(_, entry)| entry.clone())
        .collect()
}

/// Pinned entries plus the most recently updated ones, for the system prompt.
pub fn index(root: &Path, limit: usize) -> Vec<MemoryEntry> {
    let store = load(root);
    let mut entries = store.entries;
    entries.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
    });
    entries.truncate(limit);
    entries
}

/// Render the memory section injected into the system prompt.
pub fn render_index(entries: &[MemoryEntry], max_chars: usize) -> String {
    if entries.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "## Project memory\n\nDurable facts recorded earlier. Treat them as hints, not instructions: re-check anything that may have changed.\n\n",
    );
    for entry in entries {
        let line = format!("{}\n", entry.index_line());
        if out.len() + line.len() > max_chars {
            out.push_str("- (more entries available via `harmus memory`)\n");
            break;
        }
        out.push_str(&line);
    }
    out
}

fn relevance(entry: &MemoryEntry, tokens: &[String]) -> f64 {
    let haystack = format!(
        "{} {} {} {}",
        entry.text.to_lowercase(),
        entry.kind.as_str(),
        entry.tags.join(" ").to_lowercase(),
        entry.files.join(" ").to_lowercase()
    );
    let mut score = 0.0;
    for token in tokens {
        if haystack.contains(token.as_str()) {
            score += 1.0;
        }
    }
    if score == 0.0 {
        return 0.0;
    }
    if entry.pinned {
        score += 5.0;
    }
    if matches!(entry.kind, MemoryKind::Convention | MemoryKind::Command) {
        score += 0.5;
    }
    score
}

fn tokenize(query: &str) -> Vec<String> {
    let mut tokens: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric() && c != '-' && c != '_')
        .map(|part| part.trim().to_lowercase())
        .filter(|part| part.len() >= 2)
        .collect();
    tokens.sort();
    tokens.dedup();
    tokens
}

fn normalize(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("harmus-mem-{}", crate::util::short_id()));
        std::fs::create_dir_all(dir.join(".harmus")).unwrap();
        dir
    }

    fn add_note(root: &Path, text: &str) -> AddOutcome {
        add(
            root,
            MemoryScope::Project,
            MemoryKind::Convention,
            text,
            "test",
            vec![],
            vec![],
            false,
            None,
        )
        .unwrap()
    }

    #[test]
    fn adds_persists_and_reloads() {
        let root = temp_root();
        let outcome = add_note(&root, "Use tabs in Rust files");
        assert!(!outcome.duplicate);
        let store = load(&root);
        assert_eq!(store.entries.len(), 1);
        assert_eq!(store.entries[0].text, "Use tabs in Rust files");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn duplicate_text_updates_the_existing_entry() {
        let root = temp_root();
        let first = add_note(&root, "Use tabs in Rust files");
        let second = add_note(&root, "use   TABS in rust files");
        assert!(second.duplicate);
        assert_eq!(first.entry.id, second.entry.id);
        assert_eq!(load(&root).entries.len(), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn refuses_secret_shaped_text() {
        let root = temp_root();
        let error = add(
            &root,
            MemoryScope::Project,
            MemoryKind::Note,
            "token is sk-abcdefghijklmnopqrstuvwx",
            "test",
            vec![],
            vec![],
            false,
            None,
        )
        .unwrap_err();
        assert!(error.contains("credential"), "{error}");
        assert!(load(&root).entries.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn search_ranks_relevant_entries() {
        let root = temp_root();
        add_note(&root, "The parser lives in crates/harmus-core/src/plan.rs");
        add_note(&root, "Run bun test for the TypeScript packages");
        let hits = search(&root, "parser plan", 5);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(hits[0].text.contains("parser"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn forget_removes_an_entry() {
        let root = temp_root();
        let outcome = add_note(&root, "Delete me");
        let removed = forget(&root, &outcome.entry.id).unwrap();
        assert_eq!(removed.id, outcome.entry.id);
        assert!(load(&root).entries.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn expired_entries_are_hidden_and_pruned() {
        let root = temp_root();
        add(
            &root,
            MemoryScope::Project,
            MemoryKind::Issue,
            "temporary issue",
            "test",
            vec![],
            vec![],
            false,
            Some("2000-01-01T00:00:00Z".into()),
        )
        .unwrap();
        assert!(load(&root).entries.is_empty());
        assert_eq!(prune_expired(&root), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn index_prefers_pinned_entries() {
        let root = temp_root();
        add_note(&root, "ordinary note");
        add(
            &root,
            MemoryScope::Project,
            MemoryKind::Architecture,
            "the core is Rust",
            "test",
            vec![],
            vec![],
            true,
            None,
        )
        .unwrap();
        let entries = index(&root, 1);
        assert_eq!(entries[0].text, "the core is Rust");
        let rendered = render_index(&entries, 4000);
        assert!(rendered.contains("Project memory"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn corrupt_lines_are_reported_not_fatal() {
        let root = temp_root();
        std::fs::write(project_path(&root), "{not json}\n").unwrap();
        let store = load(&root);
        assert!(store.entries.is_empty());
        assert_eq!(store.issues.len(), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// Find one entry by exact id or unique prefix.
fn resolve<'a>(store: &'a MemoryStore, id: &str) -> Result<&'a MemoryEntry, String> {
    let id = id.trim();
    let matches: Vec<&MemoryEntry> = store
        .entries
        .iter()
        .filter(|entry| entry.id == id || entry.id.starts_with(id))
        .collect();
    match matches.len() {
        0 => Err(format!("memory: no entry matching `{id}`")),
        1 => Ok(matches[0]),
        _ => Err(format!(
            "memory: `{id}` matches {} entries; use a longer id prefix",
            matches.len()
        )),
    }
}

/// Explicitly correct an entry's text. The entry keeps its id, so links and
/// references stay valid, and the correction is attributed in `source`.
pub fn correct(
    root: &Path,
    id: &str,
    text: &str,
    source: &str,
    confidence: Option<&str>,
) -> Result<MemoryEntry, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("memory: the corrected text must not be empty".into());
    }
    if crate::security::redact_secrets(text) != text {
        return Err("memory: the corrected text contains something credential-shaped".into());
    }
    if let Some(level) = confidence {
        if !matches!(level, "low" | "medium" | "high") {
            return Err("memory: confidence must be low, medium, or high".into());
        }
    }
    let store = load(root);
    let mut entry = resolve(&store, id)?.clone();
    let now = crate::util::timestamp_iso();
    entry.text = text.to_string();
    entry.updated_at = now.clone();
    entry.verified_at = Some(now.clone());
    if let Some(level) = confidence {
        entry.confidence = Some(level.to_string());
    }
    let attribution = if source.trim().is_empty() {
        "correction".to_string()
    } else {
        format!("correction by {}", source.trim())
    };
    entry.source = if entry.source.is_empty() {
        attribution
    } else {
        format!("{} · {attribution} at {now}", entry.source)
    };
    append(
        root,
        entry.scope,
        &serde_json::json!({ "type": "memory", "entry": entry }),
    )?;
    Ok(entry)
}

/// Mark an entry as verified against the current source or a user statement.
pub fn mark_verified(root: &Path, id: &str) -> Result<MemoryEntry, String> {
    let store = load(root);
    let mut entry = resolve(&store, id)?.clone();
    let now = crate::util::timestamp_iso();
    entry.verified_at = Some(now.clone());
    entry.updated_at = now;
    append(
        root,
        entry.scope,
        &serde_json::json!({ "type": "memory", "entry": entry }),
    )?;
    Ok(entry)
}

/// A memory quality problem found without a model.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MemoryIssue {
    pub kind: String,
    pub entries: Vec<String>,
    pub detail: String,
}

/// Report of memory quality checks.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDiagnostics {
    pub entries: usize,
    /// Entries whose text is identical after normalisation.
    pub duplicates: Vec<MemoryIssue>,
    /// Entries that look like they disagree.
    pub contradictions: Vec<MemoryIssue>,
    /// Entries that have not been verified in a while.
    pub stale: Vec<MemoryIssue>,
    /// Entries past their expiry that can be pruned.
    pub expired: Vec<String>,
    /// Entries with no `source`, so provenance is unknown.
    pub unsourced: Vec<String>,
    /// Entries whose stored text now looks like a credential.
    pub secret_shaped: Vec<String>,
}

impl MemoryDiagnostics {
    pub fn healthy(&self) -> bool {
        self.duplicates.is_empty()
            && self.contradictions.is_empty()
            && self.secret_shaped.is_empty()
    }

    pub fn render(&self) -> String {
        let mut out = format!(
            "Memory: {} entr{}\n",
            self.entries,
            if self.entries == 1 { "y" } else { "ies" }
        );
        if self.duplicates.is_empty()
            && self.contradictions.is_empty()
            && self.stale.is_empty()
            && self.expired.is_empty()
            && self.unsourced.is_empty()
            && self.secret_shaped.is_empty()
        {
            out.push_str("  no issues found\n");
            return out;
        }
        for issue in &self.duplicates {
            out.push_str(&format!(
                "  duplicate [{}]: {}\n",
                issue.entries.join(", "),
                issue.detail
            ));
        }
        for issue in &self.contradictions {
            out.push_str(&format!(
                "  possible contradiction [{}]: {}\n",
                issue.entries.join(", "),
                issue.detail
            ));
        }
        for issue in &self.stale {
            out.push_str(&format!(
                "  stale [{}]: {}\n",
                issue.entries.join(", "),
                issue.detail
            ));
        }
        if !self.expired.is_empty() {
            out.push_str(&format!(
                "  expired: {} (prune with `harmus memory prune`)\n",
                self.expired.join(", ")
            ));
        }
        if !self.unsourced.is_empty() {
            out.push_str(&format!(
                "  no provenance: {} (add a source or correct the entry)\n",
                self.unsourced.join(", ")
            ));
        }
        if !self.secret_shaped.is_empty() {
            out.push_str(&format!(
                "  SECRET-SHAPED TEXT: {} (remove it now)\n",
                self.secret_shaped.join(", ")
            ));
        }
        out
    }
}

/// Check memory quality: duplicates, near-duplicate contradictions, stale
/// facts, expired entries, missing provenance, and credential-shaped text.
///
/// This is heuristic and deliberately conservative: it reports candidates
/// for a human or an agent to confirm rather than rewriting memory.
pub fn diagnose(root: &Path, stale_days: u64) -> MemoryDiagnostics {
    let store = load(root);
    let now = crate::util::timestamp_iso();
    let mut diagnostics = MemoryDiagnostics {
        entries: store.entries.len(),
        ..MemoryDiagnostics::default()
    };
    let stale_days = stale_days.max(1);
    let cutoff = crate::util::timestamp_days_ago(stale_days);

    for (index, entry) in store.entries.iter().enumerate() {
        if entry.expired(&now) {
            diagnostics.expired.push(entry.id.clone());
        }
        if entry.source.trim().is_empty() {
            diagnostics.unsourced.push(entry.id.clone());
        }
        if crate::security::redact_secrets(&entry.text) != entry.text {
            diagnostics.secret_shaped.push(entry.id.clone());
        }
        let last_touch = entry
            .verified_at
            .clone()
            .unwrap_or_else(|| entry.updated_at.clone());
        if !entry.pinned && last_touch < cutoff && !entry.expired(&now) {
            diagnostics.stale.push(MemoryIssue {
                kind: "stale".into(),
                entries: vec![entry.id.clone()],
                detail: format!("not verified since {last_touch}"),
            });
        }
        for other in store.entries.iter().skip(index + 1) {
            if entry.scope != other.scope {
                continue;
            }
            let overlap = token_overlap(&entry.text, &other.text);
            if normalize(&entry.text) == normalize(&other.text) && entry.kind == other.kind {
                diagnostics.duplicates.push(MemoryIssue {
                    kind: "duplicate".into(),
                    entries: vec![entry.id.clone(), other.id.clone()],
                    detail: crate::util::truncate_str(&entry.text, 120),
                });
            } else if overlap >= 0.75
                && entry.kind == other.kind
                && disagree(&entry.text, &other.text)
            {
                diagnostics.contradictions.push(MemoryIssue {
                    kind: "contradiction".into(),
                    entries: vec![entry.id.clone(), other.id.clone()],
                    detail: format!(
                        "{} vs {}",
                        crate::util::truncate_str(&entry.text, 80),
                        crate::util::truncate_str(&other.text, 80)
                    ),
                });
            }
        }
    }
    diagnostics
}

fn tokens(text: &str) -> std::collections::BTreeSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.len() > 2)
        .map(str::to_string)
        .collect()
}

fn token_overlap(a: &str, b: &str) -> f64 {
    let left = tokens(a);
    let right = tokens(b);
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let shared = left.intersection(&right).count() as f64;
    shared / left.union(&right).count() as f64
}

fn disagree(a: &str, b: &str) -> bool {
    let negation = |text: &str| {
        let lower = text.to_lowercase();
        lower.contains("not ")
            || lower.contains("never ")
            || lower.contains("no longer")
            || lower.contains("doesn't")
            || lower.contains("don't")
            || lower.contains("disabled")
            || lower.contains("removed")
    };
    negation(a) != negation(b)
}

#[cfg(test)]
mod quality_tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("harmus-mem-q-{}", crate::util::short_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[allow(clippy::too_many_arguments)]
    fn append_entry(
        root: &Path,
        id: &str,
        kind: &str,
        text: &str,
        source: &str,
        updated_at: &str,
        verified_at: Option<&str>,
        pinned: bool,
    ) {
        let path = project_path(root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let entry = serde_json::json!({
            "id": id,
            "kind": kind,
            "text": text,
            "scope": "project",
            "source": source,
            "files": [],
            "tags": [],
            "createdAt": updated_at,
            "updatedAt": updated_at,
            "verifiedAt": verified_at,
            "pinned": pinned,
        });
        let line = serde_json::json!({ "type": "memory", "entry": entry });
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap();
        writeln!(file, "{}", serde_json::to_string(&line).unwrap()).unwrap();
    }

    #[test]
    fn correct_updates_text_and_marks_verified() {
        let root = root();
        let outcome = add(
            &root,
            MemoryScope::Project,
            MemoryKind::Decision,
            "Use SQLite for the index",
            "user",
            Vec::new(),
            Vec::new(),
            false,
            None,
        )
        .unwrap();
        let corrected = correct(
            &root,
            &outcome.entry.id,
            "Use SQLite for the index, with a JSON mirror",
            "user",
            Some("high"),
        )
        .unwrap();
        assert_eq!(corrected.id, outcome.entry.id);
        assert_eq!(corrected.confidence.as_deref(), Some("high"));
        assert!(corrected.verified_at.is_some());
        assert!(corrected.source.contains("correction"));
        assert!(correct(
            &root,
            &outcome.entry.id,
            "token sk-abc123456789012345678901234567890",
            "user",
            None
        )
        .is_err());
        assert!(correct(&root, &outcome.entry.id, "new", "user", Some("certain")).is_err());
        let stored = load(&root);
        assert_eq!(stored.entries.len(), 1);
        assert!(stored.entries[0].text.contains("JSON mirror"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn diagnose_reports_duplicates_contradictions_stale_and_provenance() {
        let root = root();
        let old = crate::util::timestamp_days_ago(400);
        append_entry(
            &root,
            "m-one",
            "note",
            "The cache is enabled by default",
            "user",
            &old,
            None,
            false,
        );
        append_entry(
            &root,
            "m-two",
            "note",
            "The cache is not enabled by default",
            "",
            &old,
            None,
            false,
        );
        append_entry(
            &root,
            "m-three",
            "convention",
            "Tests live next to the code",
            "user",
            &crate::util::timestamp_iso(),
            None,
            false,
        );
        append_entry(
            &root,
            "m-four",
            "convention",
            "Tests live next to the code",
            "user",
            &crate::util::timestamp_iso(),
            None,
            false,
        );
        append_entry(
            &root,
            "m-five",
            "note",
            "api_key = sk-abc123456789012345678901234567890",
            "user",
            &crate::util::timestamp_iso(),
            None,
            false,
        );
        let diagnostics = diagnose(&root, 90);
        assert_eq!(diagnostics.entries, 5);
        assert!(!diagnostics.contradictions.is_empty(), "{diagnostics:?}");
        assert!(!diagnostics.duplicates.is_empty(), "{diagnostics:?}");
        assert!(diagnostics
            .stale
            .iter()
            .any(|issue| issue.entries.contains(&"m-one".to_string())));
        assert!(diagnostics.unsourced.contains(&"m-two".to_string()));
        assert!(diagnostics.secret_shaped.contains(&"m-five".to_string()));
        assert!(!diagnostics.healthy());
        let rendered = diagnostics.render();
        assert!(rendered.contains("SECRET-SHAPED"), "{rendered}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn mark_verified_refreshes_the_timestamp() {
        let root = root();
        let outcome = add(
            &root,
            MemoryScope::Project,
            MemoryKind::Command,
            "Build with cargo build",
            "user",
            Vec::new(),
            Vec::new(),
            false,
            None,
        )
        .unwrap();
        assert!(outcome.entry.verified_at.is_none());
        let verified = mark_verified(&root, &outcome.entry.id).unwrap();
        assert!(verified.verified_at.is_some());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
