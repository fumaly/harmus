//! End-to-end checks for the v1.1.0 surfaces: development modes, grounded
//! repository answers, session branching, and the redacted diagnostic report.

use std::io::Write;
use std::process::{Command, Stdio};

fn temp_project() -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("harmus-v11-{}-{unique}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname=\"fixture\"\n").unwrap();
    std::fs::write(dir.join("src/lib.rs"), "pub mod auth;\npub mod cache;\n").unwrap();
    std::fs::write(
        dir.join("src/auth.rs"),
        "pub fn login() {}\n\npub fn authenticate(token: &str) -> bool {\n    !token.is_empty()\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/cache.rs"),
        "pub fn get(key: &str) -> Option<u64> {\n    let _ = key;\n    None\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("tests/auth_test.rs"),
        "use fixture::auth;\n\n#[test]\nfn authenticates() {\n    assert!(auth::authenticate(\"t\"));\n}\n",
    )
    .unwrap();
    dir
}

fn exchange(cwd: &str, requests: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_harmus-core"))
        .arg("rpc")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn harmus-core rpc");
    {
        let stdin = child.stdin.as_mut().expect("stdin");
        for request in requests {
            writeln!(stdin, "{request}").unwrap();
        }
        writeln!(
            stdin,
            "{}",
            serde_json::json!({"jsonrpc": "2.0", "id": 9999, "method": "shutdown"})
        )
        .unwrap();
    }
    let output = child.wait_with_output().expect("rpc output");
    let _ = cwd;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect()
}

fn call(id: u64, method: &str, params: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
}

fn response(responses: &[serde_json::Value], id: u64) -> &serde_json::Value {
    responses
        .iter()
        .find(|value| value.get("id").and_then(|v| v.as_u64()) == Some(id))
        .unwrap_or_else(|| panic!("no response for id {id}: {responses:?}"))
}

#[test]
fn modes_list_reports_every_mode_with_its_write_scope() {
    let root = temp_project();
    let cwd = root.to_string_lossy().to_string();
    let responses = exchange(
        &cwd,
        &[
            call(1, "initialize", serde_json::json!({"cwd": cwd})),
            call(2, "modes.list", serde_json::json!({"cwd": cwd})),
        ],
    );
    let result = &response(&responses, 2)["result"];
    let modes = result["modes"].as_array().expect("modes");
    assert!(modes.len() >= 5, "expected the v1.1 mode set: {modes:?}");
    let names: Vec<&str> = modes
        .iter()
        .filter_map(|mode| mode["mode"].as_str())
        .collect();
    for expected in ["architect", "coding", "debug", "review", "research"] {
        assert!(
            names.contains(&expected),
            "missing mode {expected}: {names:?}"
        );
    }
    let architect = modes
        .iter()
        .find(|mode| mode["mode"] == "architect")
        .expect("architect policy");
    assert_eq!(architect["writes"], "none");
    assert_eq!(architect["allowExternalTools"], false);
    let coding = modes
        .iter()
        .find(|mode| mode["mode"] == "coding")
        .expect("coding policy");
    assert_eq!(coding["writes"], "all");
    assert_eq!(coding["active"], true);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn repo_answer_cites_real_files_and_lines() {
    let root = temp_project();
    let cwd = root.to_string_lossy().to_string();
    let responses = exchange(
        &cwd,
        &[
            call(1, "initialize", serde_json::json!({"cwd": cwd})),
            call(
                2,
                "repo.answer",
                serde_json::json!({"cwd": cwd, "question": "where is authenticate implemented?"}),
            ),
            call(
                3,
                "repo.answer",
                serde_json::json!({"cwd": cwd, "question": "which tests cover authenticate?"}),
            ),
            call(
                4,
                "repo.answer",
                serde_json::json!({"cwd": cwd, "question": "where is teleport implemented?"}),
            ),
        ],
    );

    let answer = &response(&responses, 2)["result"]["answer"];
    assert_eq!(answer["kind"], "where");
    let citations = answer["citations"].as_array().expect("citations");
    let auth = citations
        .iter()
        .find(|citation| citation["path"] == "src/auth.rs")
        .unwrap_or_else(|| panic!("no citation for src/auth.rs: {citations:?}"));
    assert_eq!(auth["line"], 3, "definition line: {auth:?}");
    // The citation must exist in the file it points at.
    let content = std::fs::read_to_string(root.join("src/auth.rs")).unwrap();
    let line = content.lines().nth(2).unwrap();
    assert!(line.contains("authenticate"), "line 3 is {line:?}");

    let tests = &response(&responses, 3)["result"]["answer"];
    assert_eq!(tests["kind"], "tests");
    let related: Vec<&str> = tests["related"]
        .as_array()
        .expect("related")
        .iter()
        .filter_map(|value| value.as_str())
        .collect();
    assert!(
        related.iter().any(|path| path.contains("auth_test.rs")),
        "expected the covering test file: {related:?}"
    );

    let missing = &response(&responses, 4)["result"]["answer"];
    assert!(missing["citations"].as_array().unwrap().is_empty());
    let notes: Vec<&str> = missing["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .filter_map(|value| value.as_str())
        .collect();
    assert!(notes.iter().any(|note| note.contains("no source mentions")));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn session_branch_forks_a_session_and_keeps_the_original() {
    let root = temp_project();
    let cwd = root.to_string_lossy().to_string();
    let responses = exchange(
        &cwd,
        &[
            call(1, "initialize", serde_json::json!({"cwd": cwd})),
            call(
                2,
                "session.create",
                serde_json::json!({"cwd": cwd, "model": "mock/echo"}),
            ),
        ],
    );
    let session_id = response(&responses, 2)["result"]["sessionId"]
        .as_str()
        .expect("session id")
        .to_string();

    // Requests are dispatched concurrently, so branch and list run in
    // separate exchanges to keep the ordering deterministic.
    let responses = exchange(
        &cwd,
        &[
            call(1, "initialize", serde_json::json!({"cwd": cwd})),
            call(
                2,
                "session.branch",
                serde_json::json!({"cwd": cwd, "id": session_id, "name": "explore"}),
            ),
        ],
    );
    let branch = &response(&responses, 2)["result"];
    let branch_id = branch["sessionId"].as_str().expect("branch id").to_string();
    assert_ne!(branch_id, session_id);
    assert_eq!(branch["name"], "explore");
    assert_eq!(branch["parent"], session_id);

    let responses = exchange(
        &cwd,
        &[
            call(1, "initialize", serde_json::json!({"cwd": cwd})),
            call(2, "session.list", serde_json::json!({"cwd": cwd})),
        ],
    );
    let sessions = response(&responses, 2)["result"]["sessions"]
        .as_array()
        .expect("sessions");
    let ids: Vec<&str> = sessions
        .iter()
        .filter_map(|session| session["id"].as_str())
        .collect();
    assert!(
        ids.contains(&session_id.as_str()),
        "original removed: {ids:?}"
    );
    assert!(ids.contains(&branch_id.as_str()), "branch missing: {ids:?}");
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn doctor_report_is_written_and_redacted() {
    let root = temp_project();
    let report = root.join("report.txt");
    let output = Command::new(env!("CARGO_BIN_EXE_harmus-core"))
        .args(["doctor", "--report"])
        .arg(&report)
        .arg("--cwd")
        .arg(&root)
        .env("HARMUS_API_KEY", "sk-live-should-never-appear-1234567890")
        .env("OPENAI_API_KEY", "sk-openai-should-never-appear-0987654321")
        .output()
        .expect("run doctor");
    assert!(
        output.stdout.windows(6).any(|window| window == b"report"),
        "doctor reported the export: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let text = std::fs::read_to_string(&report).expect("report file");
    assert!(text.contains("Harmus diagnostic report"));
    assert!(text.contains("version"));
    assert!(text.contains("mode"));
    assert!(text.contains("index"));
    assert!(!text.contains("sk-live-should-never-appear"));
    assert!(!text.contains("sk-openai-should-never-appear"));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn doctor_report_subcommand_writes_without_running_the_whole_doctor() {
    let root = temp_project();
    let report = root.join("nested").join("report.txt");
    let output = Command::new(env!("CARGO_BIN_EXE_harmus-core"))
        .arg("doctor-report")
        .arg("--report")
        .arg(&report)
        .arg("--redact-paths")
        .arg("--cwd")
        .arg(&root)
        .output()
        .expect("run doctor-report");
    assert!(
        output.status.success(),
        "doctor-report failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = std::fs::read_to_string(&report).expect("report file");
    assert!(text.contains("Harmus diagnostic report"));
    assert!(
        !text.contains(root.to_string_lossy().as_ref()),
        "paths are redacted"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn modes_cli_lists_policies_as_json() {
    let root = temp_project();
    let output = Command::new(env!("CARGO_BIN_EXE_harmus-core"))
        .args(["modes", "--json", "--cwd"])
        .arg(&root)
        .output()
        .expect("run modes");
    assert!(output.status.success());
    let value: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("modes json output");
    assert!(value["modes"].as_array().unwrap().len() >= 5);
    assert_eq!(value["active"], "coding");
    std::fs::remove_dir_all(&root).unwrap();
}
