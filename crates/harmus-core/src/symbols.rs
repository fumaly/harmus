//! Symbol lookup: definition and reference search across the workspace,
//! using per-language definition patterns. Regex-based, dependency-free,
//! and ignore-aware.

use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

/// A symbol match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolHit {
    pub path: String,
    pub line: u64,
    pub kind: &'static str,
    pub text: String,
}

const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

struct Language {
    extensions: &'static [&'static str],
    definitions: &'static [&'static str],
}

const LANGUAGES: &[Language] = &[
    Language {
        extensions: &["rs"],
        definitions: &[
            r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?(?:const\s+)?fn\s+(?P<name>[A-Za-z_]\w*)",
            r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:struct|enum|trait|type|mod|union)\s+(?P<name>[A-Za-z_]\w*)",
            r"^\s*macro_rules!\s*(?P<name>[A-Za-z_]\w*)",
        ],
    },
    Language {
        extensions: &["ts", "tsx", "js", "jsx", "mjs", "cjs"],
        definitions: &[
            r"^\s*(?:export\s+)?(?:default\s+)?(?:declare\s+)?(?:async\s+)?function\s*\*?\s*(?P<name>[A-Za-z_$][\w$]*)",
            r"^\s*(?:export\s+)?(?:default\s+)?(?:declare\s+)?(?:abstract\s+)?(?:class|interface|type|enum|namespace)\s+(?P<name>[A-Za-z_$][\w$]*)",
            r"^\s*(?:export\s+)?(?:const|let|var)\s+(?P<name>[A-Za-z_$][\w$]*)",
            r"^\s*(?:(?:public|private|protected|static|async|readonly|get|set)\s+)*(?P<name>[A-Za-z_$][\w$]*)\s*\(",
        ],
    },
    Language {
        extensions: &["py", "pyi"],
        definitions: &[
            r"^\s*(?:async\s+)?def\s+(?P<name>[A-Za-z_]\w*)",
            r"^\s*class\s+(?P<name>[A-Za-z_]\w*)",
        ],
    },
    Language {
        extensions: &["go"],
        definitions: &[
            r"^\s*func\s+(?:\([^)]*\)\s*)?(?P<name>[A-Za-z_]\w*)",
            r"^\s*type\s+(?P<name>[A-Za-z_]\w*)",
        ],
    },
    Language {
        extensions: &[
            "java", "kt", "kts", "cs", "swift", "scala", "c", "h", "cc", "cpp", "hpp", "m", "mm",
        ],
        definitions: &[
            r"^\s*(?:(?:public|private|protected|internal|static|final|abstract|sealed|data|open|override|inline|virtual|async|export|constexpr|extern)\s+)*(?:class|struct|interface|enum|record|type|trait|protocol)\s+(?P<name>[A-Za-z_]\w*)",
            r"^\s*(?:(?:public|private|protected|internal|static|final|abstract|open|override|inline|virtual|async)\s+)*[A-Za-z_][\w:<>,\[\]\*&?]*\s+(?P<name>[A-Za-z_]\w*)\s*\([^;]*$",
        ],
    },
    Language {
        extensions: &["rb"],
        definitions: &[r"^\s*(?:def|class|module)\s+(?P<name>[A-Za-z_]\w*[?!]?)"],
    },
    Language {
        extensions: &["php"],
        definitions: &[
            r"^\s*(?:public\s+|private\s+|protected\s+|static\s+)*function\s+(?P<name>[A-Za-z_]\w*)",
        ],
    },
];

/// Patterns compiled once per (language, pattern) pair.
fn compiled() -> &'static Vec<(usize, Vec<Regex>)> {
    static COMPILED: OnceLock<Vec<(usize, Vec<Regex>)>> = OnceLock::new();
    COMPILED.get_or_init(|| {
        LANGUAGES
            .iter()
            .enumerate()
            .map(|(i, lang)| {
                (
                    i,
                    lang.definitions
                        .iter()
                        .filter_map(|p| Regex::new(p).ok())
                        .collect(),
                )
            })
            .collect()
    })
}

fn language_for(path: &Path) -> Option<usize> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    LANGUAGES
        .iter()
        .position(|l| l.extensions.contains(&ext.as_str()))
}

/// Definition names in one file, for the repository index.
pub fn definitions_in(path: &Path, text: &str) -> Vec<String> {
    let Some(lang_index) = language_for(path) else {
        return Vec::new();
    };
    let patterns: &[Regex] = compiled()
        .iter()
        .find(|(i, _)| *i == lang_index)
        .map(|(_, p)| p.as_slice())
        .unwrap_or(&[]);
    let sanitized = sanitize_source(path, text);
    let mut out = Vec::new();
    for line in sanitized.lines() {
        for pattern in patterns {
            if let Some(captures) = pattern.captures(line) {
                if let Some(name) = captures.name("name") {
                    let name = name.as_str().to_string();
                    if !KEYWORDS.contains(&name.as_str()) && !out.contains(&name) {
                        out.push(name);
                    }
                    break;
                }
            }
        }
    }
    out
}

/// Replace comment and string-literal contents with spaces, keeping newlines.
///
/// Regexes alone cannot tell a declaration from the same text inside a
/// comment or a string. This small per-language lexical pass makes the
/// regex-based patterns operate on code only, without pulling in a full
/// parser or a heavy dependency. It is deliberately approximate: unterminated
/// constructs degrade to "the rest of the file is code" rather than hiding
/// declarations.
pub fn sanitize_source(path: &Path, text: &str) -> String {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        Code,
        LineComment,
        BlockComment,
        /// String with the given delimiter and whether backslash escapes apply.
        Str(u8, bool),
    }

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_lowercase();
    let hash_comments = matches!(ext.as_str(), "py" | "pyi" | "rb" | "sh" | "bash" | "zsh");
    let c_comments = !hash_comments;
    let php = ext == "php";
    let python = matches!(ext.as_str(), "py" | "pyi");

    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut state = State::Code;
    let mut i = 0;
    let mut triple: Option<u8> = None;
    while i < bytes.len() {
        let byte = bytes[i];
        let next = bytes.get(i + 1).copied();
        match state {
            State::Code => {
                if python
                    && triple.is_none()
                    && (byte == b'"' || byte == b'\'')
                    && bytes.get(i + 1) == Some(&byte)
                    && bytes.get(i + 2) == Some(&byte)
                {
                    triple = Some(byte);
                    out.extend_from_slice(b"   ");
                    i += 3;
                    continue;
                }
                if let Some(quote) = triple {
                    if byte == b'\\' && next.is_some() {
                        out.extend_from_slice(b"  ");
                        i += 2;
                        continue;
                    }
                    if byte == quote && next == Some(quote) && bytes.get(i + 2) == Some(&quote) {
                        triple = None;
                        out.extend_from_slice(b"   ");
                        i += 3;
                        continue;
                    }
                    out.push(if byte == b'\n' { b'\n' } else { b' ' });
                    i += 1;
                    continue;
                }
                if c_comments && byte == b'/' && next == Some(b'/') {
                    state = State::LineComment;
                    out.extend_from_slice(b"  ");
                    i += 2;
                    continue;
                }
                if (c_comments || php) && byte == b'/' && next == Some(b'*') {
                    state = State::BlockComment;
                    out.extend_from_slice(b"  ");
                    i += 2;
                    continue;
                }
                if (hash_comments || php) && byte == b'#' {
                    state = State::LineComment;
                    out.push(b' ');
                    i += 1;
                    continue;
                }
                if byte == b'"' || byte == b'\'' || (byte == b'`' && c_comments) {
                    state = State::Str(byte, true);
                    out.push(b' ');
                    i += 1;
                    continue;
                }
                out.push(byte);
                i += 1;
            }
            State::LineComment => {
                if byte == b'\n' {
                    state = State::Code;
                    out.push(b'\n');
                } else {
                    out.push(b' ');
                }
                i += 1;
            }
            State::BlockComment => {
                if byte == b'*' && next == Some(b'/') {
                    state = State::Code;
                    out.extend_from_slice(b"  ");
                    i += 2;
                    continue;
                }
                out.push(if byte == b'\n' { b'\n' } else { b' ' });
                i += 1;
            }
            State::Str(quote, escaped) => {
                if escaped && byte == b'\\' && next.is_some() {
                    out.extend_from_slice(b"  ");
                    i += 2;
                    continue;
                }
                if byte == quote {
                    state = State::Code;
                }
                out.push(if byte == b'\n' { b'\n' } else { b' ' });
                i += 1;
            }
        }
    }
    // The transformation only writes ASCII or original bytes, so this cannot
    // fail in practice; fall back to the original text rather than panicking.
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

const KEYWORDS: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "function", "match", "loop", "with", "else",
    "new", "typeof", "await", "yield", "throw", "case", "do", "try",
];

/// Search `root` for `query` definitions (and references when requested).
pub fn search(root: &Path, query: &str, references: bool, max: usize) -> Vec<SymbolHit> {
    let mut hits = Vec::new();
    let query = query.trim();
    if query.is_empty() {
        return hits;
    }
    let reference_re = match Regex::new(&format!(r"\b{}\b", regex::escape(query))) {
        Ok(re) => re,
        Err(_) => return hits,
    };
    let files = crate::ignore::walk_files(root);
    for rel in files {
        if hits.len() >= max {
            break;
        }
        let Some(lang_index) = language_for(&rel) else {
            continue;
        };
        let abs = root.join(&rel);
        if abs
            .metadata()
            .map(|m| m.len() > MAX_FILE_BYTES)
            .unwrap_or(true)
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&abs) else {
            continue;
        };
        if text.contains('\0') {
            continue;
        }
        let patterns: &[Regex] = compiled()
            .iter()
            .find(|(i, _)| *i == lang_index)
            .map(|(_, p)| p.as_slice())
            .unwrap_or(&[]);
        let path = rel.to_string_lossy().to_string();
        let sanitized = sanitize_source(&rel, &text);
        let original_lines: Vec<&str> = text.lines().collect();
        for (index, line) in sanitized.lines().enumerate() {
            if hits.len() >= max {
                break;
            }
            let display = original_lines.get(index).copied().unwrap_or(line);
            let mut is_definition = false;
            for pattern in patterns {
                if let Some(captures) = pattern.captures(line) {
                    if captures.name("name").map(|m| m.as_str()) == Some(query) {
                        is_definition = true;
                        break;
                    }
                }
            }
            if is_definition {
                hits.push(SymbolHit {
                    path: path.clone(),
                    line: index as u64 + 1,
                    kind: "definition",
                    text: display.trim().chars().take(200).collect(),
                });
                continue;
            }
            if references && reference_re.is_match(line) && !is_keyword_line(line, query) {
                hits.push(SymbolHit {
                    path: path.clone(),
                    line: index as u64 + 1,
                    kind: "reference",
                    text: display.trim().chars().take(200).collect(),
                });
            }
        }
    }
    hits
}

fn is_keyword_line(line: &str, query: &str) -> bool {
    KEYWORDS.contains(&query) && line.trim_start().starts_with(query)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("harmus-sym-{}", crate::util::short_id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("src/lib.rs"),
            "pub struct Widget;\nimpl Widget {\n    pub fn render(&self) {}\n}\nfn helper() { render(); }\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/app.ts"),
            "export function render() {}\nclass Widget {}\nconst render = 1;\n",
        )
        .unwrap();
        dir
    }

    #[test]
    fn finds_definitions_across_languages() {
        let dir = project();
        let hits = search(&dir, "render", false, 100);
        assert!(hits
            .iter()
            .any(|h| h.path.ends_with("lib.rs") && h.kind == "definition"));
        assert!(hits
            .iter()
            .any(|h| h.path.ends_with("app.ts") && h.kind == "definition"));
        assert!(!hits.iter().any(|h| h.kind == "reference"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_references() {
        let dir = project();
        let hits = search(&dir, "render", true, 100);
        assert!(hits
            .iter()
            .any(|h| h.kind == "reference" && h.text.contains("helper")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn respects_ignore_rules() {
        let dir = project();
        std::fs::create_dir_all(dir.join("vendor")).unwrap();
        std::fs::write(dir.join("vendor/v.rs"), "pub fn render() {}\n").unwrap();
        std::fs::write(dir.join(".harmusignore"), "vendor/\n").unwrap();
        let hits = search(&dir, "render", true, 100);
        assert!(!hits.iter().any(|h| h.path.contains("vendor")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn empty_query_returns_nothing() {
        let dir = project();
        assert!(search(&dir, "  ", true, 10).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ignores_declarations_inside_comments_and_strings() {
        let dir = project();
        std::fs::write(
            dir.join("src/commented.rs"),
            "// pub fn hidden() {}\n/* pub struct Hidden; */\nconst S: &str = \"pub fn hidden_string() {}\";\npub fn visible() {}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/commented.py"),
            "# def hidden():\nDOC = \"\"\"\ndef hidden_doc():\n\"\"\"\ndef visible_py():\n    pass\n",
        )
        .unwrap();
        let names = definitions_in(Path::new("src/commented.rs"), "// pub fn hidden() {}\n/* pub struct Hidden; */\nconst S: &str = \"pub fn hidden_string() {}\";\npub fn visible() {}\n");
        assert!(names.contains(&"visible".to_string()), "{names:?}");
        assert!(!names.contains(&"hidden".to_string()), "{names:?}");
        assert!(!names.contains(&"hidden_string".to_string()), "{names:?}");
        let py = std::fs::read_to_string(dir.join("src/commented.py")).unwrap();
        let py_names = definitions_in(Path::new("src/commented.py"), &py);
        assert!(py_names.contains(&"visible_py".to_string()), "{py_names:?}");
        assert!(!py_names.contains(&"hidden".to_string()), "{py_names:?}");
        assert!(
            !py_names.contains(&"hidden_doc".to_string()),
            "{py_names:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
