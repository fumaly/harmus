//! Incremental repository index.
//!
//! The index caches per-file facts (language, symbols, resolved local
//! imports) keyed by size and modification time, so a warm run only re-reads
//! files that changed. It answers the questions the agent actually asks —
//! what depends on this file, which tests cover it, where symbols are
//! defined, which modules exist — without loading the repository into the
//! model context.
//!
//! The index is stored at `.harmus/index/repo-index.json` and is derived
//! state: deleting it is always safe.

use crate::repo::Impact;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Index format version. Bumped when the cached shape changes.
pub const INDEX_VERSION: u32 = 2;

/// One indexed file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IndexedFile {
    pub path: String,
    pub language: String,
    pub size: u64,
    /// Seconds since the Unix epoch.
    pub mtime: u64,
    /// Content hash, computed when the file was parsed.
    #[serde(default)]
    pub hash: String,
    #[serde(default)]
    pub symbols: Vec<String>,
    /// Resolved local imports (workspace-relative paths).
    #[serde(default)]
    pub imports: Vec<String>,
    #[serde(default)]
    pub is_test: bool,
}

/// A dependency edge between workspace files.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub struct IndexEdge {
    pub from: String,
    pub to: String,
}

/// The cached repository index.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RepoIndex {
    pub version: u32,
    pub root: String,
    pub files: BTreeMap<String, IndexedFile>,
    pub edges: Vec<IndexEdge>,
    pub built_at: String,
    /// Build time in epoch seconds, used to avoid trusting a modification
    /// time that falls in the same second as the index build.
    #[serde(default)]
    pub built_at_epoch: u64,
    /// True when the walk hit its file limit and the index is incomplete.
    #[serde(default)]
    pub partial: bool,
}

impl RepoIndex {
    /// Files that import `path` directly.
    pub fn importers(&self, path: &str) -> Vec<String> {
        self.edges
            .iter()
            .filter(|edge| edge.to == path)
            .map(|edge| edge.from.clone())
            .collect()
    }

    /// Files `path` imports directly.
    pub fn imports_of(&self, path: &str) -> Vec<String> {
        self.edges
            .iter()
            .filter(|edge| edge.from == path)
            .map(|edge| edge.to.clone())
            .collect()
    }

    pub fn symbols(&self, name: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for file in self.files.values() {
            if file.symbols.iter().any(|symbol| symbol == name) {
                out.push((file.path.clone(), name.to_string()));
            }
        }
        out
    }

    /// Test files that reach `path` through the import graph.
    pub fn tests_for(&self, path: &str, depth: usize) -> Vec<String> {
        let mut tests: BTreeSet<String> = BTreeSet::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut queue: VecDeque<(String, usize)> = VecDeque::new();
        queue.push_back((path.to_string(), 0));
        while let Some((node, level)) = queue.pop_front() {
            if !seen.insert(node.clone()) || level > depth {
                continue;
            }
            for importer in self.importers(&node) {
                let is_test = self
                    .files
                    .get(&importer)
                    .map(|file| file.is_test)
                    .unwrap_or(false);
                if is_test {
                    tests.insert(importer.clone());
                }
                queue.push_back((importer, level + 1));
            }
        }
        tests.into_iter().collect()
    }

    /// Entry-point-looking files.
    pub fn entry_points(&self) -> Vec<String> {
        self.files
            .values()
            .filter(|file| is_entry_point(&file.path))
            .map(|file| file.path.clone())
            .take(50)
            .collect()
    }

    /// Top-level module summary: files and symbols per directory.
    pub fn modules(&self) -> BTreeMap<String, ModuleSummary> {
        let mut modules: BTreeMap<String, ModuleSummary> = BTreeMap::new();
        for file in self.files.values() {
            let module = file.path.split('/').next().unwrap_or("(root)").to_string();
            let entry = modules.entry(module).or_default();
            entry.files += 1;
            entry.symbols += file.symbols.len();
        }
        modules
    }
}

/// Files and symbol count for one module directory.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ModuleSummary {
    pub files: usize,
    pub symbols: usize,
}

/// How the index was built.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexStats {
    pub files_total: usize,
    pub parsed: usize,
    pub reused: usize,
    /// Reused entries whose content hash was checked because the timestamp
    /// was ambiguous.
    pub verified: usize,
    pub removed: usize,
    /// Files skipped because they are unsupported, ignored, or too large.
    pub skipped: usize,
    /// Files that could not be read or decoded.
    pub failed: usize,
    pub duration_ms: u64,
    /// True when no previous index was available.
    pub cold: bool,
    /// True when the file walk hit its budget, so the index is partial.
    pub partial: bool,
}

impl IndexStats {
    /// True when the build reproduced the previous index exactly, so writing
    /// it again would only burn I/O.
    pub fn unchanged(&self) -> bool {
        !self.cold
            && self.parsed == 0
            && self.removed == 0
            && self.failed == 0
            && self.files_total > 0
    }

    pub fn summary_line(&self) -> String {
        let mut line = format!(
            "index: {} file(s), {} parsed, {} reused, {} removed ({} ms{})",
            self.files_total,
            self.parsed,
            self.reused,
            self.removed,
            self.duration_ms,
            if self.cold { ", cold" } else { ", incremental" }
        );
        if self.skipped > 0 {
            line.push_str(&format!(", {} skipped", self.skipped));
        }
        if self.failed > 0 {
            line.push_str(&format!(", {} unreadable", self.failed));
        }
        if self.partial {
            line.push_str(" — partial (file limit reached)");
        }
        line
    }
}

/// Where the index is stored.
pub fn index_path(root: &Path) -> PathBuf {
    root.join(crate::AGENT_DIR)
        .join("index")
        .join("repo-index.json")
}

/// Marker left behind while a build is running. A marker that survives a
/// crash tells the next run the last build was interrupted.
fn marker_path(root: &Path) -> PathBuf {
    root.join(crate::AGENT_DIR).join("index").join(".building")
}

/// Load the saved index, reporting why it is unusable when it is.
pub fn load_report(root: &Path) -> (Option<RepoIndex>, Vec<String>) {
    let path = index_path(root);
    let mut issues = Vec::new();
    let Ok(text) = std::fs::read_to_string(&path) else {
        if path.exists() {
            issues.push(format!("cannot read {}", path.display()));
        }
        return (None, issues);
    };
    let index: RepoIndex = match serde_json::from_str(&text) {
        Ok(index) => index,
        Err(error) => {
            issues.push(format!("index is corrupt: {error}"));
            return (None, issues);
        }
    };
    if index.version != INDEX_VERSION {
        issues.push(format!(
            "index format {} does not match {}; a rebuild is needed",
            index.version, INDEX_VERSION
        ));
        return (None, issues);
    }
    if index.root != root.to_string_lossy() {
        issues.push(format!(
            "index belongs to {}; a rebuild is needed",
            index.root
        ));
        return (None, issues);
    }
    (Some(index), issues)
}

/// Load a saved index, if it matches this root and format version.
pub fn load(root: &Path) -> Option<RepoIndex> {
    load_report(root).0
}

/// Move an unusable index aside so the next build starts clean without
/// destroying evidence about what was wrong.
fn quarantine(root: &Path) -> Option<PathBuf> {
    let path = index_path(root);
    if !path.exists() {
        return None;
    }
    let stamp = crate::util::timestamp_iso().replace([':', '.'], "-");
    let backup = path.with_file_name(format!("repo-index.corrupt-{stamp}.json"));
    std::fs::rename(&path, &backup).ok().map(|_| backup)
}

/// Persist an index.
pub fn save(root: &Path, index: &RepoIndex) -> Result<(), String> {
    let path = index_path(root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string(index).map_err(|e| format!("index: {e}"))?;
    crate::util::write_atomic(&path, text.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Build the index, reusing unchanged files from `previous`.
pub fn build(
    root: &Path,
    previous: Option<&RepoIndex>,
    max_files: usize,
) -> (RepoIndex, IndexStats) {
    let started = Instant::now();
    let mut stats = IndexStats {
        cold: previous.is_none(),
        ..IndexStats::default()
    };
    let max_files = max_files.max(100);
    let mut files: BTreeMap<String, IndexedFile> = BTreeMap::new();
    let built_at_epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let walked: Vec<PathBuf> = crate::ignore::walk_files(root);
    let source_total = walked.iter().filter(|p| crate::repo::is_source(p)).count();
    if source_total > max_files {
        stats.partial = true;
    }
    let all_files: Vec<PathBuf> = walked
        .iter()
        .filter(|p| crate::repo::is_source(p))
        .take(max_files)
        .cloned()
        .collect();
    stats.skipped = source_total.saturating_sub(all_files.len());

    for rel in &all_files {
        let abs = root.join(rel);
        let Ok(meta) = abs.metadata() else {
            stats.failed += 1;
            continue;
        };
        if !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
            stats.skipped += 1;
            continue;
        }
        let path = rel.to_string_lossy().replace('\\', "/");
        let size = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let language = crate::repo::language_name(rel).to_string();
        let mut loaded: Option<String> = None;
        if let Some(cached) = previous.and_then(|index| index.files.get(&path)) {
            if cached.size == size && cached.mtime == mtime && cached.language == language {
                // A modification time equal to the build second is ambiguous:
                // the edit may have landed after the previous build read the
                // file. Reuse then needs the content hash to agree.
                if mtime + 1 < built_at_epoch {
                    stats.reused += 1;
                    files.insert(path, cached.clone());
                    continue;
                }
                if let Ok(text) = std::fs::read_to_string(&abs) {
                    if crate::util::content_hash(&text) == cached.hash {
                        stats.reused += 1;
                        stats.verified += 1;
                        files.insert(path, cached.clone());
                        continue;
                    }
                    loaded = Some(text);
                }
            }
        }
        let text = match loaded {
            Some(text) => text,
            None => match std::fs::read_to_string(&abs) {
                Ok(text) => text,
                Err(_) => {
                    stats.failed += 1;
                    continue;
                }
            },
        };
        if text.contains('\0') {
            stats.skipped += 1;
            continue;
        }
        stats.parsed += 1;
        let mut imports: Vec<String> = crate::repo::imports_for(rel, &text)
            .into_iter()
            .flat_map(|target| crate::repo::resolve_imports(root, rel, &target, &all_files))
            .map(|resolved| resolved.to_string_lossy().replace('\\', "/"))
            .filter(|target| target != &path)
            .collect();
        imports.sort();
        imports.dedup();
        files.insert(
            path.clone(),
            IndexedFile {
                path,
                language,
                size,
                mtime,
                hash: crate::util::content_hash(&text),
                symbols: crate::symbols::definitions_in(rel, &text),
                imports,
                is_test: crate::repo::is_test_file(rel),
            },
        );
    }

    if let Some(previous) = previous {
        stats.removed = previous
            .files
            .keys()
            .filter(|path| !files.contains_key(*path))
            .count();
    }

    let mut edges: BTreeSet<IndexEdge> = BTreeSet::new();
    for file in files.values() {
        for target in &file.imports {
            if files.contains_key(target) {
                edges.insert(IndexEdge {
                    from: file.path.clone(),
                    to: target.clone(),
                });
            }
        }
    }
    stats.files_total = files.len();
    stats.duration_ms = started.elapsed().as_millis() as u64;
    let index = RepoIndex {
        version: INDEX_VERSION,
        root: root.to_string_lossy().to_string(),
        files,
        edges: edges.into_iter().collect(),
        built_at: crate::util::timestamp_iso(),
        built_at_epoch,
        partial: stats.partial,
    };
    (index, stats)
}

/// Load the saved index when it is usable, otherwise build and save one.
/// `force` rebuilds every file.
///
/// A corrupt or incompatible index is moved aside rather than silently
/// dropped. A `.building` marker left behind by a killed process is cleared
/// once the rebuild completes.
pub fn refresh(root: &Path, force: bool, max_files: usize) -> (RepoIndex, IndexStats) {
    let previous = (!force).then(|| load(root)).flatten();
    if !force && previous.is_none() {
        let _ = quarantine(root);
    }
    let marker = marker_path(root);
    if let Some(parent) = marker.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&marker, format!("pid={}\n", std::process::id()));
    let (index, stats) = build(root, previous.as_ref(), max_files);
    // A refresh that reused every entry and parsed nothing cannot change the
    // file on disk; skipping the write keeps warm refreshes cheap.
    if !stats.unchanged() {
        let _ = save(root, &index);
    }
    let _ = std::fs::remove_file(&marker);
    (index, stats)
}

/// Diagnostic view of the index on disk and how it relates to the working
/// tree. This is the recovery path when indexing looks wrong: it never
/// rewrites anything.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexDiagnostics {
    pub present: bool,
    pub version: Option<u32>,
    pub expected_version: u32,
    pub built_at: String,
    pub files: usize,
    pub partial: bool,
    /// Indexed files whose size or modification time no longer match disk.
    pub stale: Vec<String>,
    /// Indexed files that are gone from disk.
    pub missing: Vec<String>,
    /// The interrupted-build marker was found.
    pub interrupted: bool,
    /// A quarantined corrupt index exists next to the current one.
    pub corrupt_backup: Option<String>,
    pub issues: Vec<String>,
}

impl IndexDiagnostics {
    pub fn healthy(&self) -> bool {
        self.present && self.issues.is_empty() && self.stale.is_empty() && !self.interrupted
    }

    pub fn render(&self) -> String {
        let mut out = String::from("Index diagnostics\n");
        out.push_str(&format!(
            "  state: {}\n",
            if self.present {
                "present"
            } else {
                "missing (a rebuild will create it)"
            }
        ));
        if let Some(version) = self.version {
            out.push_str(&format!(
                "  version: {version} (expected {})\n",
                self.expected_version
            ));
        }
        if !self.built_at.is_empty() {
            out.push_str(&format!("  built: {}\n", self.built_at));
        }
        out.push_str(&format!("  files: {}\n", self.files));
        if self.partial {
            out.push_str("  partial: yes (file limit reached)\n");
        }
        if self.interrupted {
            out.push_str("  interrupted build marker found; run `harmus index --refresh`\n");
        }
        if let Some(backup) = &self.corrupt_backup {
            out.push_str(&format!("  corrupt backup kept at {backup}\n"));
        }
        if !self.stale.is_empty() {
            out.push_str(&format!(
                "  stale (changed on disk): {} (showing up to 20)\n",
                self.stale.len()
            ));
            for path in self.stale.iter().take(20) {
                out.push_str(&format!("    {path}\n"));
            }
        }
        if !self.missing.is_empty() {
            out.push_str(&format!(
                "  missing: {} (showing up to 20)\n",
                self.missing.len()
            ));
            for path in self.missing.iter().take(20) {
                out.push_str(&format!("    {path}\n"));
            }
        }
        for issue in &self.issues {
            out.push_str(&format!("  issue: {issue}\n"));
        }
        out
    }
}

/// Inspect the index without modifying it.
pub fn diagnose(root: &Path) -> IndexDiagnostics {
    let mut diagnostics = IndexDiagnostics {
        expected_version: INDEX_VERSION,
        ..IndexDiagnostics::default()
    };
    let marker = marker_path(root);
    diagnostics.interrupted = marker.exists();
    if let Ok(entries) = std::fs::read_dir(root.join(crate::AGENT_DIR).join("index")) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("repo-index.corrupt-") {
                diagnostics.corrupt_backup = Some(entry.path().to_string_lossy().to_string());
            }
        }
    }
    let (index, issues) = load_report(root);
    diagnostics.issues = issues;
    let Some(index) = index else {
        return diagnostics;
    };
    diagnostics.present = true;
    diagnostics.version = Some(index.version);
    diagnostics.built_at = index.built_at.clone();
    diagnostics.files = index.files.len();
    diagnostics.partial = index.partial;
    for (path, file) in &index.files {
        let abs = root.join(path);
        match abs.metadata() {
            Ok(meta) => {
                let size = meta.len();
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                if size != file.size || mtime > file.mtime {
                    diagnostics.stale.push(path.clone());
                }
            }
            Err(_) => diagnostics.missing.push(path.clone()),
        }
    }
    diagnostics
}

/// Human-readable inspection of a built index: languages, entry points,
/// modules, orphans, unresolved imports, and the largest files.
pub fn inspect(index: &RepoIndex) -> String {
    let mut out = format!(
        "Repository index: {} file(s), {} edge(s), built {}{}\n",
        index.files.len(),
        index.edges.len(),
        index.built_at,
        if index.partial { " (partial)" } else { "" }
    );
    let mut languages: BTreeMap<&str, (usize, u64)> = BTreeMap::new();
    let mut largest: Vec<(&str, u64)> = Vec::new();
    for file in index.files.values() {
        let entry = languages.entry(file.language.as_str()).or_insert((0, 0));
        entry.0 += 1;
        entry.1 += file.size;
        largest.push((file.path.as_str(), file.size));
    }
    let mut languages: Vec<(&str, (usize, u64))> = languages.into_iter().collect();
    languages.sort_by_key(|a| std::cmp::Reverse(a.1 .1));
    out.push_str("\nLanguages:\n");
    for (name, (files, bytes)) in languages {
        out.push_str(&format!(
            "  {name}: {files} file(s), {}\n",
            crate::util::format_size(bytes)
        ));
    }
    let entry_points = index.entry_points();
    out.push_str(&format!("\nEntry points ({}):\n", entry_points.len()));
    for path in entry_points.iter().take(30) {
        out.push_str(&format!("  {path}\n"));
    }
    let modules = index.modules();
    out.push_str(&format!("\nModules ({}):\n", modules.len()));
    for (module, summary) in modules.iter().take(30) {
        out.push_str(&format!(
            "  {module}: {} file(s), {} symbol(s)\n",
            summary.files, summary.symbols
        ));
    }
    let imported: BTreeSet<&str> = index.edges.iter().map(|edge| edge.to.as_str()).collect();
    let mut orphans: Vec<&str> = index
        .files
        .values()
        .filter(|file| {
            !file.is_test
                && !imported.contains(file.path.as_str())
                && !entry_points.contains(&file.path)
        })
        .map(|file| file.path.as_str())
        .collect();
    orphans.sort_unstable();
    out.push_str(&format!(
        "\nOrphan files (not imported, not an entry point): {}\n",
        orphans.len()
    ));
    for path in orphans.iter().take(20) {
        out.push_str(&format!("  {path}\n"));
    }
    let unresolved: Vec<(&str, &str)> = index
        .files
        .values()
        .flat_map(|file| {
            file.imports.iter().filter_map(move |import| {
                (!index.files.contains_key(import)).then_some((file.path.as_str(), import.as_str()))
            })
        })
        .collect();
    out.push_str(&format!(
        "\nUnresolved local imports: {} (external packages are not counted)\n",
        unresolved.len()
    ));
    for (from, to) in unresolved.iter().take(15) {
        out.push_str(&format!("  {from} -> {to}\n"));
    }
    largest.sort_by_key(|a| std::cmp::Reverse(a.1));
    out.push_str("\nLargest files:\n");
    for (path, size) in largest.iter().take(10) {
        out.push_str(&format!("  {} {path}\n", crate::util::format_size(*size)));
    }
    out
}

/// Reverse-dependency impact for changed files, using the index.
pub fn impact(index: &RepoIndex, changed: &[String], depth: usize) -> Impact {
    let depth = depth.clamp(1, 8);
    let mut dependents: BTreeSet<String> = BTreeSet::new();
    let mut tests: BTreeSet<String> = BTreeSet::new();
    for path in changed {
        let normalized = path.replace('\\', "/");
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut queue: VecDeque<(String, usize)> = VecDeque::new();
        queue.push_back((normalized.clone(), 0));
        while let Some((node, level)) = queue.pop_front() {
            if !seen.insert(node.clone()) || level > depth {
                continue;
            }
            for importer in index.importers(&node) {
                if importer == normalized {
                    continue;
                }
                if index
                    .files
                    .get(&importer)
                    .map(|file| file.is_test)
                    .unwrap_or(false)
                {
                    tests.insert(importer.clone());
                } else {
                    dependents.insert(importer.clone());
                }
                queue.push_back((importer, level + 1));
            }
        }
    }
    Impact {
        changed: changed.to_vec(),
        dependents: dependents.into_iter().collect(),
        tests: tests.into_iter().collect(),
        depth,
    }
}

/// Where a symbol is defined and referenced. Definitions come from the index;
/// references need a bounded text scan.
pub fn symbol_report(index: &RepoIndex, root: &Path, symbol: &str, max: usize) -> String {
    let symbol = symbol.trim();
    if symbol.is_empty() {
        return "symbol: provide a name".into();
    }
    let definitions = index.symbols(symbol);
    let references = crate::symbols::search(root, symbol, true, max);
    let mut out = format!("Symbol `{symbol}`\n");
    if definitions.is_empty() {
        out.push_str("  definitions (indexed): none\n");
    } else {
        out.push_str("  definitions (indexed):\n");
        for (path, _) in definitions.iter().take(max) {
            out.push_str(&format!("    {path}\n"));
        }
    }
    if references.is_empty() {
        out.push_str("  references: none found\n");
    } else {
        out.push_str(&format!(
            "  references ({} shown):\n",
            references.len().min(max)
        ));
        for hit in references.iter().take(max) {
            out.push_str(&format!(
                "    {}:{} [{}] {}\n",
                hit.path,
                hit.line,
                hit.kind,
                crate::util::truncate_str(hit.text.trim(), 120)
            ));
        }
    }
    out
}

fn is_entry_point(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    matches!(
        file,
        "main.rs"
            | "lib.rs"
            | "main.go"
            | "main.py"
            | "__main__.py"
            | "app.py"
            | "index.ts"
            | "index.js"
            | "main.ts"
            | "main.js"
            | "bin.ts"
            | "cli.ts"
            | "mod.rs"
    ) || path.starts_with("bin/")
        || path.starts_with("src/bin/")
        || path.contains("/bin/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("harmus-index-{}", crate::util::short_id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/lib.rs"), "mod util;\npub fn run() {}\n").unwrap();
        std::fs::write(dir.join("src/util.rs"), "pub fn helper() {}\n").unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        dir
    }

    #[test]
    fn indexes_files_symbols_and_edges() {
        let root = root();
        let (index, stats) = build(&root, None, 1000);
        assert!(stats.cold);
        assert!(stats.parsed >= 3, "{stats:?}");
        assert!(index.files.contains_key("src/lib.rs"));
        assert!(index.files["src/lib.rs"]
            .symbols
            .contains(&"run".to_string()));
        assert!(index
            .edges
            .iter()
            .any(|edge| edge.from == "src/lib.rs" && edge.to == "src/util.rs"));
        assert!(index.entry_points().contains(&"src/main.rs".to_string()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn warm_runs_reuse_unchanged_files() {
        let root = root();
        let (first, _) = build(&root, None, 1000);
        let (second, stats) = build(&root, Some(&first), 1000);
        assert_eq!(stats.parsed, 0, "{stats:?}");
        assert!(stats.reused >= 3, "{stats:?}");
        assert!(!stats.cold);
        assert_eq!(first.files, second.files);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn changed_files_are_reparsed() {
        let root = root();
        let (first, _) = build(&root, None, 1000);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(
            root.join("src/util.rs"),
            "pub fn helper() {}\npub fn added() {}\n",
        )
        .unwrap();
        let (second, stats) = build(&root, Some(&first), 1000);
        assert!(stats.parsed >= 1, "{stats:?}");
        assert!(second.files["src/util.rs"]
            .symbols
            .contains(&"added".to_string()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn impact_finds_dependents_and_tests() {
        let root = root();
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(
            root.join("tests/util_test.rs"),
            "use crate::util;\nfn t() { util::helper(); }\n",
        )
        .unwrap();
        let (index, _) = build(&root, None, 1000);
        let impact = impact(&index, &["src/util.rs".into()], 3);
        assert!(impact.dependents.contains(&"src/lib.rs".to_string()));
        assert!(
            impact.tests.iter().any(|path| path.contains("util_test")),
            "{impact:?}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn refresh_saves_and_reloads() {
        let root = root();
        let (first, _) = refresh(&root, true, 1000);
        let loaded = load(&root).unwrap();
        assert_eq!(first.files.len(), loaded.files.len());
        let (_, stats) = refresh(&root, false, 1000);
        assert_eq!(stats.parsed, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn symbol_report_uses_the_index_and_a_scan() {
        let root = root();
        let (index, _) = build(&root, None, 1000);
        let report = symbol_report(&index, &root, "helper", 20);
        assert!(report.contains("src/util.rs"), "{report}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn modules_group_by_top_level_directory() {
        let root = root();
        let (index, _) = build(&root, None, 1000);
        let modules = index.modules();
        assert_eq!(modules.get("src").map(|m| m.files), Some(3));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn corrupt_index_is_quarantined_and_rebuilt() {
        let root = self::root();
        std::fs::create_dir_all(root.join(crate::AGENT_DIR).join("index")).unwrap();
        std::fs::write(index_path(&root), "{ not json").unwrap();
        let (_, issues) = load_report(&root);
        assert!(
            issues.iter().any(|issue| issue.contains("corrupt")),
            "{issues:?}"
        );
        let (index, stats) = refresh(&root, false, 1000);
        assert!(index.files.contains_key("src/lib.rs"));
        assert!(stats.parsed >= 3);
        assert!(load(&root).is_some());
        let backups: Vec<_> = std::fs::read_dir(root.join(crate::AGENT_DIR).join("index"))
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("repo-index.corrupt-")
            })
            .collect();
        assert_eq!(backups.len(), 1, "the corrupt index should be kept aside");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn diagnose_reports_stale_and_missing_files() {
        let root = self::root();
        let (_, _) = refresh(&root, true, 1000);
        assert!(diagnose(&root).healthy());
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(
            root.join("src/util.rs"),
            "pub fn helper() {}\npub fn more() {}\n",
        )
        .unwrap();
        std::fs::remove_file(root.join("src/main.rs")).unwrap();
        let report = diagnose(&root);
        assert!(
            report.stale.contains(&"src/util.rs".to_string()),
            "{report:?}"
        );
        assert!(
            report.missing.contains(&"src/main.rs".to_string()),
            "{report:?}"
        );
        assert!(!report.healthy());
        let rendered = report.render();
        assert!(rendered.contains("stale"), "{rendered}");
        assert!(rendered.contains("missing"), "{rendered}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn interrupted_build_marker_is_reported_and_cleared() {
        let root = self::root();
        let marker = root.join(crate::AGENT_DIR).join("index").join(".building");
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, "pid=1\n").unwrap();
        assert!(diagnose(&root).interrupted);
        let _ = refresh(&root, true, 1000);
        assert!(!marker.exists(), "a completed build clears the marker");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn inspect_summarises_languages_and_links() {
        let root = self::root();
        let (index, _) = build(&root, None, 1000);
        let report = inspect(&index);
        assert!(report.contains("Languages"), "{report}");
        assert!(report.contains("rust"), "{report}");
        assert!(report.contains("Entry points"), "{report}");
        assert!(report.contains("Largest files"), "{report}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn file_limit_marks_the_index_partial() {
        let root = self::root();
        for index in 0..150 {
            std::fs::write(
                root.join(format!("src/extra_{index}.rs")),
                "pub fn f() {}\n",
            )
            .unwrap();
        }
        let (index, stats) = build(&root, None, 100);
        assert!(stats.partial, "{stats:?}");
        assert!(index.partial);
        assert!(stats.skipped > 0);
        assert!(stats.summary_line().contains("partial"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
