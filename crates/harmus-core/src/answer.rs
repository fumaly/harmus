//! Grounded repository question answering.
//!
//! Every answer is derived from the index and from text actually present in
//! the workspace. A citation always names a file and a line that exists; when
//! nothing matches, the answer says so instead of guessing.

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::index::RepoIndex;

/// What kind of repository question was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QuestionKind {
    /// "where is X implemented?"
    Where,
    /// "what depends on X?", "who calls X?"
    Dependents,
    /// "which tests cover X?"
    Tests,
    /// "what could break if X changes?"
    Impact,
    /// "what happens when X is called?"
    CallFlow,
    /// Nothing specific enough was recognized.
    Unknown,
}

impl QuestionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            QuestionKind::Where => "where",
            QuestionKind::Dependents => "dependents",
            QuestionKind::Tests => "tests",
            QuestionKind::Impact => "impact",
            QuestionKind::CallFlow => "call-flow",
            QuestionKind::Unknown => "unknown",
        }
    }

    pub fn classify(question: &str) -> QuestionKind {
        let text = question.to_lowercase();
        let has = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));
        if has(&[
            "what could break",
            "what breaks",
            "what will break",
            "impact",
            "blast radius",
        ]) {
            return QuestionKind::Impact;
        }
        if has(&[
            "which tests",
            "what tests",
            "test coverage",
            "covers",
            "cover ",
        ]) {
            return QuestionKind::Tests;
        }
        if has(&[
            "depends on",
            "depend on",
            "dependencies of",
            "who uses",
            "who calls",
            "callers of",
            "imports of",
            "importers",
        ]) {
            return QuestionKind::Dependents;
        }
        if has(&[
            "what happens when",
            "call flow",
            "call chain",
            "control flow",
            "trace ",
        ]) {
            return QuestionKind::CallFlow;
        }
        if has(&[
            "where is",
            "where are",
            "where does",
            "where should",
            "where do",
            "find ",
        ]) {
            return QuestionKind::Where;
        }
        if text.trim().ends_with('?') {
            return QuestionKind::Where;
        }
        QuestionKind::Unknown
    }
}

/// A file and line that supports an answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Citation {
    pub path: String,
    pub line: usize,
    pub snippet: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// Why this file matched: `symbol`, `path`, `reference`, `test`.
    pub reason: String,
}

/// A grounded answer to a repository question.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub question: String,
    pub kind: QuestionKind,
    /// Identifiers the question was resolved to.
    pub subjects: Vec<String>,
    pub citations: Vec<Citation>,
    /// Files related to the answer (dependents, tests) without a citation.
    pub related: Vec<String>,
    pub notes: Vec<String>,
}

impl Answer {
    pub fn is_empty(&self) -> bool {
        self.citations.is_empty() && self.related.is_empty()
    }

    /// One-line summary for the status area.
    pub fn summary_line(&self) -> String {
        if self.is_empty() {
            return format!("{}: no matching source found", self.kind.as_str());
        }
        format!(
            "{}: {} citation(s), {} related file(s)",
            self.kind.as_str(),
            self.citations.len(),
            self.related.len()
        )
    }

    pub fn render(&self) -> String {
        let mut out = format!("Question: {}\n", self.question.trim());
        out.push_str(&format!(
            "Kind: {}{}\n",
            self.kind.as_str(),
            if self.subjects.is_empty() {
                String::new()
            } else {
                format!(" · {}", self.subjects.join(", "))
            }
        ));
        if self.citations.is_empty() {
            out.push_str("Sources: none found\n");
        } else {
            out.push_str(&format!("Sources: {}\n", self.citations.len()));
            for citation in &self.citations {
                out.push_str(&format!(
                    "  {}:{} — {}{}\n",
                    citation.path,
                    citation.line,
                    citation.snippet,
                    citation
                        .symbol
                        .as_ref()
                        .map(|symbol| format!(" [{symbol}]"))
                        .unwrap_or_default()
                ));
            }
        }
        if !self.related.is_empty() {
            out.push_str(&format!("Related: {}\n", self.related.join(", ")));
        }
        for note in &self.notes {
            out.push_str(&format!("Note: {note}\n"));
        }
        out
    }
}

/// Words that carry no repository meaning on their own.
const STOPWORDS: &[&str] = &[
    "the",
    "a",
    "an",
    "is",
    "are",
    "was",
    "were",
    "be",
    "been",
    "being",
    "in",
    "on",
    "of",
    "for",
    "to",
    "from",
    "with",
    "by",
    "at",
    "as",
    "and",
    "or",
    "but",
    "if",
    "then",
    "when",
    "what",
    "which",
    "who",
    "where",
    "how",
    "why",
    "does",
    "do",
    "did",
    "this",
    "that",
    "these",
    "those",
    "it",
    "its",
    "i",
    "we",
    "you",
    "they",
    "there",
    "here",
    "should",
    "could",
    "would",
    "can",
    "will",
    "used",
    "use",
    "uses",
    "using",
    "happen",
    "happens",
    "called",
    "call",
    "implemented",
    "implement",
    "implementing",
    "defined",
    "define",
    "located",
    "find",
    "me",
    "please",
    "code",
    "file",
    "files",
    "module",
    "modules",
    "function",
    "functions",
    "component",
    "components",
    "project",
    "repo",
    "repository",
    "break",
    "breaks",
    "change",
    "changes",
    "if",
    "depends",
    "depend",
    "imports",
    "import",
    "tests",
    "test",
    "cover",
    "covers",
    "coverage",
    "new",
    "feature",
    "be",
    "add",
    "added",
];

/// Extract the identifiers a question is about.
pub fn subjects(question: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // Backticked or quoted spans are explicit subjects.
    for (open, close) in [('`', '`'), ('"', '"'), ('\'', '\'')] {
        let mut rest = question;
        while let Some(start) = rest.find(open) {
            let after = &rest[start + open.len_utf8()..];
            let Some(end) = after.find(close) else {
                break;
            };
            let span = after[..end].trim();
            if !span.is_empty() {
                out.push(span.to_string());
            }
            rest = &after[end + close.len_utf8()..];
        }
    }
    for word in question.split(|c: char| {
        c.is_whitespace() || matches!(c, ',' | ';' | ':' | '?' | '!' | '(' | ')' | '[' | ']' | '.')
    }) {
        let cleaned = word.trim_matches(|c: char| {
            !(c.is_alphanumeric() || c == '_' || c == '-' || c == '/' || c == '.')
        });
        if cleaned.is_empty() || cleaned.len() < 2 {
            continue;
        }
        let lowered = cleaned.to_lowercase();
        if STOPWORDS.contains(&lowered.as_str()) {
            continue;
        }
        if out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(cleaned))
        {
            continue;
        }
        out.push(cleaned.to_string());
    }
    out
}

/// Answer a question from the workspace, building the index when needed.
pub fn answer(root: &Path, question: &str, max_files: usize) -> Answer {
    let (index, _) = crate::index::refresh(root, false, max_files);
    answer_with_index(root, &index, question)
}

/// Answer a question against an already loaded index.
pub fn answer_with_index(root: &Path, index: &RepoIndex, question: &str) -> Answer {
    let kind = QuestionKind::classify(question);
    let subjects = subjects(question);
    let mut answer = Answer {
        question: question.to_string(),
        kind,
        subjects: subjects.clone(),
        citations: Vec::new(),
        related: Vec::new(),
        notes: Vec::new(),
    };
    if subjects.is_empty() {
        answer.notes.push(
            "the question names no symbol or path; mention the identifier you mean, for example `authenticate`"
                .into(),
        );
        return answer;
    }
    if index.files.is_empty() {
        answer
            .notes
            .push("the repository index is empty; run `harmus index --refresh`".into());
        return answer;
    }

    let definitions = definitions_for(index, &subjects);
    match kind {
        QuestionKind::Where | QuestionKind::Unknown => {
            let mut citations = Vec::new();
            for subject in &subjects {
                citations.extend(definitions.get(subject).cloned().unwrap_or_default());
            }
            citations.extend(path_citations(index, &subjects));
            citations.extend(reference_citations(root, index, &subjects, 8));
            // A definition beats a code reference, which beats a mention in a
            // comment, doc string, or test fixture.
            citations.sort_by_key(|citation| match citation.reason.as_str() {
                "symbol" => 0,
                _ if is_definition_line(&citation.snippet) => 1,
                "path" => 4,
                _ if is_comment_line(&citation.snippet) => 3,
                _ => 2,
            });
            dedupe_citations(&mut citations);
            citations.truncate(12);
            answer.citations = citations;
            if answer.citations.is_empty() {
                answer.notes.push(format!(
                    "no source mentions {}; the name may be spelled differently",
                    subjects.join(", ")
                ));
            } else if !answer
                .citations
                .iter()
                .any(|citation| citation.reason == "symbol")
            {
                answer.notes.push(format!(
                    "no declaration of {} was found; the citations are references, not definitions",
                    subjects.join(", ")
                ));
            }
        }
        QuestionKind::Dependents => {
            let mut related: BTreeSet<String> = BTreeSet::new();
            let mut citations = Vec::new();
            for (subject, hits) in &definitions {
                for citation in hits {
                    related.extend(index.importers(&citation.path));
                }
                citations.extend(reference_citations(root, index, &[subject.clone()], 10));
            }
            related.retain(|path| {
                !definitions
                    .values()
                    .flatten()
                    .any(|citation| &citation.path == path)
            });
            dedupe_citations(&mut citations);
            citations.retain(|citation| !related.contains(&citation.path));
            answer.citations = citations;
            answer.related = related.into_iter().collect();
            if answer.is_empty() {
                answer.notes.push(format!(
                    "nothing references {} outside its own definition",
                    subjects.join(", ")
                ));
            }
        }
        QuestionKind::Tests => {
            let mut related: BTreeSet<String> = BTreeSet::new();
            for hits in definitions.values() {
                for citation in hits {
                    related.extend(index.tests_for(&citation.path, 3));
                }
            }
            for citation in definitions.values().flatten() {
                if let Some(citation) = inline_test_citation(root, &citation.path, &subjects) {
                    related.insert(citation.path.clone());
                    answer.citations.push(citation);
                }
            }
            for file in index.files.values() {
                if !file.is_test {
                    continue;
                }
                let mentions = subjects.iter().any(|subject| {
                    file.symbols
                        .iter()
                        .any(|symbol| symbol.eq_ignore_ascii_case(subject))
                });
                if mentions {
                    related.insert(file.path.clone());
                }
            }
            if related.is_empty() {
                for subject in &subjects {
                    for citation in reference_citations(root, index, &[subject.clone()], 20) {
                        let is_test = index
                            .files
                            .get(&citation.path)
                            .map(|file| file.is_test)
                            .unwrap_or(false);
                        if is_test {
                            related.insert(citation.path);
                        }
                    }
                }
            }
            answer.related = related.into_iter().collect();
            if answer.related.is_empty() {
                answer.notes.push(format!(
                    "no test file references {}; the behaviour may be untested",
                    subjects.join(", ")
                ));
            }
        }
        QuestionKind::Impact => {
            let mut changed: Vec<String> = Vec::new();
            for hits in definitions.values() {
                for citation in hits {
                    changed.push(citation.path.clone());
                }
            }
            if changed.is_empty() {
                changed = path_citations(index, &subjects)
                    .into_iter()
                    .map(|citation| citation.path)
                    .collect();
            }
            if changed.is_empty() {
                answer.notes.push(format!(
                    "no file defines {}; impact cannot be computed",
                    subjects.join(", ")
                ));
                return answer;
            }
            changed.sort();
            changed.dedup();
            let impact = crate::index::impact(index, &changed, 3);
            answer.citations = definitions.values().flatten().take(6).cloned().collect();
            answer.related = impact.dependents.to_vec();
            if !impact.tests.is_empty() {
                answer
                    .notes
                    .push(format!("tests to rerun: {}", impact.tests.join(", ")));
            }
            if answer.related.is_empty() {
                answer
                    .notes
                    .push("nothing imports the defining files; the change is local".into());
            }
        }
        QuestionKind::CallFlow => {
            for (subject, hits) in &definitions {
                if let Some(first) = hits.first() {
                    answer.citations.push(Citation {
                        symbol: Some(subject.clone()),
                        reason: "symbol".into(),
                        ..first.clone()
                    });
                }
                for citation in reference_citations(root, index, &[subject.clone()], 8) {
                    if !answer.citations.iter().any(|existing| {
                        existing.path == citation.path && existing.line == citation.line
                    }) {
                        answer.citations.push(citation);
                    }
                }
            }
            if answer.citations.is_empty() {
                answer.notes.push(format!(
                    "no definition of {} was found in the index",
                    subjects.join(", ")
                ));
            } else {
                answer.notes.push(
                    "call flow is a static approximation from the index and a text scan, not a runtime trace"
                        .into(),
                );
            }
        }
    }
    answer
}

/// Definition citations per subject, from index symbols.
fn definitions_for(
    index: &RepoIndex,
    subjects: &[String],
) -> std::collections::BTreeMap<String, Vec<Citation>> {
    let mut out = std::collections::BTreeMap::new();
    for subject in subjects {
        let mut hits = Vec::new();
        for (path, symbol) in index.symbols(subject) {
            hits.push(Citation {
                path,
                line: 0,
                snippet: String::new(),
                symbol: Some(symbol),
                reason: "symbol".into(),
            });
        }
        if hits.is_empty() {
            // Case-insensitive fallback for names typed in another case.
            for file in index.files.values() {
                for symbol in &file.symbols {
                    if symbol.eq_ignore_ascii_case(subject) {
                        hits.push(Citation {
                            path: file.path.clone(),
                            line: 0,
                            snippet: String::new(),
                            symbol: Some(symbol.clone()),
                            reason: "symbol".into(),
                        });
                    }
                }
            }
        }
        out.insert(subject.clone(), hits);
    }
    out
}

/// True when the line declares something rather than mentioning it.
fn is_definition_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    let keywords = [
        "fn ",
        "pub fn ",
        "def ",
        "func ",
        "function ",
        "class ",
        "struct ",
        "enum ",
        "interface ",
        "trait ",
        "impl ",
        "type ",
        "const ",
        "static ",
        "export ",
        "module ",
        "namespace ",
    ];
    keywords.iter().any(|keyword| trimmed.starts_with(keyword))
}

/// Comment, doc, and prose lines are weak evidence: they describe code, they
/// are not the code.
fn is_comment_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("//")
        || trimmed.starts_with('#')
        || trimmed.starts_with('*')
        || trimmed.starts_with("/*")
        || trimmed.starts_with("--")
        || trimmed.starts_with("<!--")
}

/// A test inside the same file as the code it covers.
///
/// `index.tests_for` maps files to test files. Rust, Python, and JavaScript
/// projects also keep tests in a `#[cfg(test)]` module, `unittest` class, or
/// `describe` block at the bottom of the implementation file; those are real
/// coverage and must not be reported as "untested".
fn inline_test_citation(root: &Path, path: &str, subjects: &[String]) -> Option<Citation> {
    let content = std::fs::read_to_string(root.join(path)).ok()?;
    let mut in_tests = false;
    let mut mentions_subject = false;
    let mut module_line = 0usize;
    let mut best_line = 0usize;
    let mut enclosing_fn = 0usize;
    for (number, line) in content.lines().enumerate() {
        let trimmed = line.trim_start();
        let starts_tests = trimmed.starts_with("#[cfg(test)]")
            || trimmed.starts_with("#[test]")
            || trimmed.starts_with("mod tests")
            || trimmed.starts_with("describe(")
            || trimmed.starts_with("class Test");
        if starts_tests && !in_tests {
            in_tests = true;
            module_line = number + 1;
        }
        if in_tests && (trimmed.starts_with("fn ") || trimmed.starts_with("pub fn ")) {
            enclosing_fn = number + 1;
        }
        if !in_tests || !subjects.iter().any(|subject| contains_word(line, subject)) {
            continue;
        }
        mentions_subject = true;
        if best_line == 0 {
            // Cite the test that exercises the subject, not the module header.
            best_line = if enclosing_fn > 0 {
                enclosing_fn
            } else {
                number + 1
            };
        }
    }
    if !mentions_subject {
        return None;
    }
    let test_line = if best_line > 0 {
        best_line
    } else {
        module_line
    };
    let snippet = content
        .lines()
        .nth(test_line.saturating_sub(1))
        .map(|line| crate::util::truncate_str(line.trim(), 160))
        .unwrap_or_default();
    Some(Citation {
        path: path.to_string(),
        line: test_line,
        snippet,
        symbol: None,
        reason: "inline-test".into(),
    })
}

/// Files whose path names one of the subjects.
fn path_citations(index: &RepoIndex, subjects: &[String]) -> Vec<Citation> {
    let mut out = Vec::new();
    for file in index.files.values() {
        let lower = file.path.to_lowercase();
        for subject in subjects {
            let needle = subject.to_lowercase();
            if needle.len() >= 3 && lower.contains(&needle) {
                out.push(Citation {
                    path: file.path.clone(),
                    line: 0,
                    snippet: String::new(),
                    symbol: Some(subject.clone()),
                    reason: "path".into(),
                });
                break;
            }
        }
    }
    out
}

/// Scan files for whole-word references to the subjects and cite the first
/// line of each file that mentions one. The scan is bounded so a large
/// repository stays responsive.
fn reference_citations(
    root: &Path,
    index: &RepoIndex,
    subjects: &[String],
    limit: usize,
) -> Vec<Citation> {
    let mut out = Vec::new();
    if subjects.is_empty() {
        return out;
    }
    for (scanned, file) in index.files.values().enumerate() {
        if out.len() >= limit || scanned >= 4_000 {
            break;
        }
        let path = root.join(&file.path);
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        for (number, line) in content.lines().enumerate() {
            let matched = subjects.iter().find(|subject| contains_word(line, subject));
            if let Some(subject) = matched {
                out.push(Citation {
                    path: file.path.clone(),
                    line: number + 1,
                    snippet: crate::util::truncate_str(line.trim(), 160),
                    symbol: Some(subject.clone()),
                    reason: "reference".into(),
                });
                break;
            }
        }
    }
    out
}

/// Whole-word match that treats `_` and `-` as word characters, so `auth`
/// does not match `author` and `run` does not match `runner`.
pub fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let needle_bytes = needle.as_bytes();
    let mut start = 0;
    while let Some(found) = haystack[start..].find(needle) {
        let index = start + found;
        let before_ok = index == 0 || !is_word_byte(bytes[index - 1]);
        let end = index + needle_bytes.len();
        let after_ok = end >= bytes.len() || !is_word_byte(bytes[end]);
        if before_ok && after_ok {
            return true;
        }
        start = index + 1;
        if start >= haystack.len() {
            break;
        }
    }
    false
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-'
}

/// Keep one citation per file and line. The caller sorts by strength first, so
/// a declaration wins over a reference to the same line.
fn dedupe_citations(citations: &mut Vec<Citation>) {
    let mut seen: BTreeSet<(String, usize)> = BTreeSet::new();
    citations.retain(|citation| seen.insert((citation.path.clone(), citation.line)));
}

/// Fill in the line and snippet for definition citations, which come from the
/// index without a line number.
pub fn locate(root: &Path, citations: &mut [Citation]) {
    for citation in citations.iter_mut() {
        if citation.line > 0 {
            continue;
        }
        let Some(symbol) = &citation.symbol else {
            continue;
        };
        let path = root.join(&citation.path);
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut fallback: Option<(usize, String)> = None;
        for (number, line) in content.lines().enumerate() {
            if !contains_word(line, symbol) {
                continue;
            }
            if looks_like_definition(line, symbol) {
                citation.line = number + 1;
                citation.snippet = crate::util::truncate_str(line.trim(), 160);
                break;
            }
            fallback.get_or_insert((number + 1, crate::util::truncate_str(line.trim(), 160)));
        }
        if citation.line == 0 {
            // A path-only match still gets a real line, never line 0.
            let (number, snippet) = fallback.unwrap_or_else(|| {
                (
                    1,
                    content
                        .lines()
                        .next()
                        .map(|line| crate::util::truncate_str(line.trim(), 160))
                        .unwrap_or_default(),
                )
            });
            citation.line = number;
            citation.snippet = snippet;
        }
    }
}

/// A crude but useful definition test: the line declares the name rather than
/// merely mentioning it.
fn looks_like_definition(line: &str, symbol: &str) -> bool {
    let trimmed = line.trim_start();
    let keywords = [
        "fn ",
        "def ",
        "func ",
        "function ",
        "class ",
        "struct ",
        "enum ",
        "interface ",
        "type ",
        "trait ",
        "impl ",
        "const ",
        "let ",
        "var ",
        "pub ",
        "export ",
        "async ",
        "static ",
        "module ",
        "namespace ",
    ];
    if keywords.iter().any(|keyword| trimmed.starts_with(keyword)) {
        return true;
    }
    // `name(` or `name:` or `name =` also declare something.
    let after = line.find(symbol).map(|index| &line[index + symbol.len()..]);
    matches!(
        after.and_then(|rest| rest.trim_start().chars().next()),
        Some('(') | Some(':') | Some('=')
    )
}

/// Resolve citations to line numbers before rendering.
pub fn answer_located(root: &Path, question: &str, max_files: usize) -> Answer {
    let mut answer = answer(root, question, max_files);
    locate(root, &mut answer.citations);
    // Locating can collapse two citations onto the same line; keep one.
    dedupe_citations(&mut answer.citations);
    answer.citations.truncate(12);
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("harmus-answer-{}", crate::util::short_id()));
        for (path, content) in files {
            let full = dir.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, content).unwrap();
        }
        dir
    }

    #[test]
    fn classifies_common_questions() {
        assert_eq!(
            QuestionKind::classify("Where is authentication implemented?"),
            QuestionKind::Where
        );
        assert_eq!(
            QuestionKind::classify("Which modules depend on the Cache interface?"),
            QuestionKind::Dependents
        );
        assert_eq!(
            QuestionKind::classify("Which tests cover the parser?"),
            QuestionKind::Tests
        );
        assert_eq!(
            QuestionKind::classify("What could break if this API changes?"),
            QuestionKind::Impact
        );
        assert_eq!(
            QuestionKind::classify("What happens when `run` is called?"),
            QuestionKind::CallFlow
        );
    }

    #[test]
    fn extracts_subjects_and_drops_stopwords() {
        let found = subjects("Where is `authenticate` implemented in the auth module?");
        assert!(found.contains(&"authenticate".to_string()));
        assert!(found.contains(&"auth".to_string()));
        assert!(!found.iter().any(|word| word == "the"));
    }

    #[test]
    fn answers_where_with_real_file_and_line() {
        let dir = repo(&[
            (
                "src/auth.rs",
                "pub fn login() {}\n\npub fn authenticate() {\n    check();\n}\n",
            ),
            ("src/main.rs", "fn main() { authenticate(); }\n"),
        ]);
        let answer = answer_located(&dir, "where is authenticate implemented?", 1_000);
        assert_eq!(answer.kind, QuestionKind::Where);
        let hit = answer
            .citations
            .iter()
            .find(|citation| citation.path == "src/auth.rs")
            .expect("a citation for the defining file");
        assert_eq!(hit.line, 3);
        assert!(hit.snippet.contains("authenticate"));
        assert!(answer.render().contains("src/auth.rs:3"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn prefers_declarations_over_comment_mentions() {
        let dir = repo(&[
            (
                "src/notes.rs",
                "// the parser is described here\n// parser parser parser\n",
            ),
            ("src/parser.rs", "pub fn parser() {}\n"),
            ("src/use.rs", "fn run() { parser(); }\n"),
        ]);
        let answer = answer_located(&dir, "where is parser implemented?", 1_000);
        let first = answer.citations.first().expect("at least one citation");
        assert_eq!(first.path, "src/parser.rs", "{:?}", answer.citations);
        let comment_rank = answer
            .citations
            .iter()
            .position(|citation| citation.path == "src/notes.rs");
        let code_rank = answer
            .citations
            .iter()
            .position(|citation| citation.path == "src/use.rs");
        assert!(
            comment_rank > code_rank,
            "comments must rank below code: {:?}",
            answer.citations
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reports_inline_tests_as_coverage() {
        let dir = repo(&[(
            "src/session.rs",
            "pub fn branch_session() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn branching_keeps_the_original() {\n        branch_session();\n    }\n}\n",
        )]);
        let answer = answer_located(&dir, "which tests cover branch_session?", 1_000);
        assert_eq!(answer.kind, QuestionKind::Tests);
        let hit = answer
            .citations
            .iter()
            .find(|citation| citation.reason == "inline-test")
            .expect("an inline test citation");
        assert_eq!(hit.path, "src/session.rs");
        assert_eq!(hit.line, 6, "cites the test fn, not the module header");
        assert!(hit.snippet.contains("branching_keeps_the_original"));
        assert!(answer.notes.is_empty(), "{:?}", answer.notes);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn says_when_a_name_has_references_but_no_declaration() {
        let dir = repo(&[(
            "src/log.rs",
            "fn log() {\n    eprintln!(\"authentication failed\");\n}\n",
        )]);
        let answer = answer_located(&dir, "where is authentication implemented?", 1_000);
        assert!(!answer.citations.is_empty());
        assert!(
            answer
                .notes
                .iter()
                .any(|note| note.contains("no declaration of authentication")),
            "{:?}",
            answer.notes
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn answers_impact_from_the_import_graph() {
        let dir = repo(&[
            ("src/cache.rs", "pub fn get() {}\n"),
            (
                "src/api.rs",
                "use crate::cache;\n\nfn handler() { cache::get(); }\n",
            ),
            ("tests/cache_test.rs", "use crate::cache;\n"),
        ]);
        let answer = answer(&dir, "what could break if cache changes?", 1_000);
        assert_eq!(answer.kind, QuestionKind::Impact);
        assert!(answer
            .related
            .iter()
            .any(|path| path.contains("api.rs") || path.contains("cache")));
    }

    #[test]
    fn never_invents_a_citation() {
        let dir = repo(&[("src/lib.rs", "pub fn present() {}\n")]);
        let answer = answer_located(&dir, "where is teleport implemented?", 1_000);
        assert!(answer.citations.is_empty());
        assert!(answer
            .notes
            .iter()
            .any(|note| note.contains("no source mentions")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn whole_word_matching_rejects_prefixes() {
        assert!(contains_word("let auth = 1;", "auth"));
        assert!(!contains_word("let author = 1;", "auth"));
        assert!(!contains_word("runner()", "run"));
        assert!(contains_word("run()", "run"));
    }
}
