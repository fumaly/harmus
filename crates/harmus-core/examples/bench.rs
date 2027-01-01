//! Reproducible micro-benchmarks for the parts of Harmus that dominate
//! latency: repository indexing, session loading, context sizing, and the
//! repository overview.
//!
//! Only APIs that exist in both v1.0.0 and v1.1.0 are measured here, so the
//! same file can be dropped into a v1.0.0 checkout to produce a baseline.
//!
//!   cargo run --release --example bench           # human table
//!   cargo run --release --example bench -- --json # machine-readable
//!
//! The fixture is synthetic and deterministic: 400 Rust files with an import
//! graph and a 2,000-message session transcript.

use std::path::{Path, PathBuf};
use std::time::Instant;

use harmus_core::types::{ContentBlock, Message, Role};

fn main() {
    let json = std::env::args().any(|arg| arg == "--json");
    let work = std::env::temp_dir().join(format!("harmus-bench-{}", harmus_core::util::short_id()));
    let repo = work.join("repo");
    build_fixture(&repo, 400);
    let session_dir = work.join("session");
    std::fs::create_dir_all(&session_dir).unwrap();
    let session_path = build_session(&session_dir, 2_000);

    // Cold index: no cached index file exists yet.
    let cold = median(3, || {
        let _ = std::fs::remove_dir_all(repo.join(".harmus"));
        let start = Instant::now();
        let (index, _) = harmus_core::index::refresh(&repo, true, 10_000);
        assert!(!index.files.is_empty());
        start.elapsed().as_secs_f64() * 1000.0
    });
    // Warm index: everything is cached and unchanged.
    let (_, _) = harmus_core::index::refresh(&repo, true, 10_000);
    let warm = median(5, || {
        let start = Instant::now();
        let (index, _) = harmus_core::index::refresh(&repo, false, 10_000);
        assert!(!index.files.is_empty());
        start.elapsed().as_secs_f64() * 1000.0
    });

    let load = median(5, || {
        let start = Instant::now();
        let transcript = harmus_core::session::load_transcript(&session_path).unwrap();
        assert_eq!(transcript.messages.len(), 2_000);
        start.elapsed().as_secs_f64() * 1000.0
    });

    let transcript = harmus_core::session::load_transcript(&session_path).unwrap();
    let tokens = median(5, || {
        let start = Instant::now();
        let count = harmus_core::compact::history_tokens(&transcript.messages, "system prompt");
        assert!(count > 0);
        start.elapsed().as_secs_f64() * 1000.0
    });

    let overview = median(5, || {
        let start = Instant::now();
        let overview = harmus_core::repo::overview(&repo);
        assert!(overview.file_count > 0);
        start.elapsed().as_secs_f64() * 1000.0
    });

    if json {
        println!(
            "{}",
            serde_json::json!({
                "fixture": { "files": 400, "sessionMessages": 2_000 },
                "indexColdMs": round(cold),
                "indexWarmMs": round(warm),
                "sessionLoadMs": round(load),
                "historyTokensMs": round(tokens),
                "repoOverviewMs": round(overview),
                "historyTokens": harmus_core::compact::history_tokens(&transcript.messages, "system prompt"),
            })
        );
    } else {
        println!("Harmus benchmark (400 files, 2000-message session)");
        println!("  index cold        {cold:>8.2} ms");
        println!("  index warm        {warm:>8.2} ms");
        println!("  session load      {load:>8.2} ms");
        println!("  history tokens    {tokens:>8.2} ms");
        println!("  repo overview     {overview:>8.2} ms");
    }
    let _ = std::fs::remove_dir_all(&work);
}

fn round(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// Median of `runs` samples, which ignores a single slow outlier.
fn median(runs: usize, mut sample: impl FnMut() -> f64) -> f64 {
    let mut values: Vec<f64> = (0..runs).map(|_| sample()).collect();
    values.sort_by(|a, b| a.partial_cmp(b).unwrap());
    values[values.len() / 2]
}

fn build_fixture(root: &Path, files: usize) {
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    for index in 0..files {
        let imports = if index == 0 {
            String::new()
        } else {
            format!("use crate::m{};\n", index - 1)
        };
        let body = format!(
            "{imports}\npub fn function_{index}(value: u64) -> u64 {{\n    let doubled = value * 2;\n    doubled + {index}\n}}\n\npub struct Struct{index} {{\n    pub field: u64,\n}}\n\n#[cfg(test)]\nmod tests_{index} {{\n    #[test]\n    fn works() {{ assert_eq!(super::function_{index}(1), {}); }}\n}}\n",
            2 + index
        );
        std::fs::write(root.join("src").join(format!("m{index}.rs")), body).unwrap();
    }
    std::fs::write(
        root.join("src").join("lib.rs"),
        (0..files)
            .map(|index| format!("pub mod m{index};\n"))
            .collect::<String>(),
    )
    .unwrap();
}

fn build_session(root: &Path, messages: usize) -> PathBuf {
    let session = harmus_core::session::Session::new(
        root.to_path_buf(),
        root.to_path_buf(),
        "mock/echo".into(),
        vec![],
        "system".into(),
    );
    for index in 0..messages {
        let message = if index % 2 == 0 {
            Message::user_text(format!(
                "step {index}: explain the change in src/m{index}.rs and keep the public API stable"
            ))
        } else {
            Message {
                role: Role::Assistant,
                content: vec![
                    ContentBlock::Text {
                        text: format!("Looking at m{index}.rs, the function doubles its input."),
                    },
                    ContentBlock::ToolUse {
                        id: format!("call-{index}"),
                        name: "read".into(),
                        input: serde_json::json!({ "path": format!("src/m{index}.rs") }),
                    },
                ],
            }
        };
        session.persist_message(&message);
    }
    session.path.clone()
}
