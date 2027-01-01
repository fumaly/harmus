//! Subcommands for the v0.6.0 orchestration surfaces: the repository index,
//! skills, memory, the persisted task graph, workflows, agent roles, and the
//! autonomy policy.
//!
//! These read and write the same state the agent loop uses, so the output never
//! drifts from what the agent sees.

use std::path::Path;

use harmus_core::config::{Config, TaskKind};
use harmus_core::session::SessionSummary;
use serde_json::{json, Value};

use crate::{
    approval_hook, create_session, cwd_arg, flag_value, has_flag, positional, print_event,
};

pub fn cmd_index(args: &[String]) -> i32 {
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    if !config.index.enabled {
        eprintln!("# the repository index is disabled (index.enabled = false)");
    }
    if has_flag(args, "--diagnose") {
        let diagnostics = harmus_core::index::diagnose(&config.project_root);
        if has_flag(args, "--json") {
            println!("{}", json!(diagnostics));
        } else {
            print!("{}", diagnostics.render());
        }
        return 0;
    }
    let (index, stats) = harmus_core::index::refresh(
        &config.project_root,
        has_flag(args, "--refresh"),
        config.index.max_files,
    );
    if has_flag(args, "--inspect") {
        print!("{}", harmus_core::index::inspect(&index));
        return 0;
    }
    if has_flag(args, "--json") {
        println!(
            "{}",
            json!({
                "stats": stats,
                "files": index.files.len(),
                "edges": index.edges.len(),
                "partial": index.partial,
                "entryPoints": index.entry_points(),
                "modules": index.modules(),
                "builtAt": index.built_at,
                "diagnostics": harmus_core::index::diagnose(&config.project_root),
            })
        );
        return 0;
    }
    println!("{}", stats.summary_line());
    println!("  root        : {}", index.root);
    println!("  built at    : {}", index.built_at);
    if !index.entry_points().is_empty() {
        println!("  entry points: {}", index.entry_points().join(", "));
    }
    let modules = index.modules();
    if !modules.is_empty() {
        println!("  modules:");
        for (name, summary) in modules.iter().take(20) {
            println!(
                "    {:<24} {} file(s), {} symbol(s)",
                name, summary.files, summary.symbols
            );
        }
    }
    0
}

fn print_skill_issues(issues: &[harmus_core::skills::SkillIssue]) {
    if issues.is_empty() {
        return;
    }
    println!("\nDiagnostics:");
    for issue in issues {
        println!("  [{}] {}: {}", issue.severity, issue.path, issue.message);
    }
}

pub fn cmd_skills(args: &[String]) -> i32 {
    const FLAGS: &[&str] = &["--cwd"];
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let catalog = harmus_core::skills::discover(&config.project_root);
    let words = positional(args, FLAGS);
    match words.first().map(String::as_str) {
        None | Some("list") => {
            if has_flag(args, "--json") {
                println!(
                    "{}",
                    json!({ "skills": catalog.skills, "issues": catalog.issues })
                );
                return 0;
            }
            if catalog.skills.is_empty() {
                println!(
                    "No skills found. Add Markdown files under {} to create one.",
                    config.project_root.join(".harmus/skills").display()
                );
            } else {
                println!("{:<24} {:<9} {:<9} DESCRIPTION", "NAME", "STATUS", "SCOPE");
                for skill in &catalog.skills {
                    println!("{}", skill.summary_line());
                }
            }
            print_skill_issues(&catalog.issues);
            i32::from(catalog.errors() > 0)
        }
        Some("validate") => {
            let mut failed = 0;
            for skill in &catalog.skills {
                let issues = harmus_core::skills::validate(skill);
                if issues.iter().any(|issue| issue.is_error()) {
                    failed += 1;
                    println!("FAIL {}", skill.name);
                } else {
                    println!("ok   {}", skill.name);
                }
                for issue in issues {
                    println!("     [{}] {}", issue.severity, issue.message);
                }
            }
            let catalog_issues = harmus_core::skills::validate_catalog(&catalog);
            let catalog_issues: Vec<_> = catalog_issues
                .into_iter()
                .filter(|issue| issue.is_error())
                .collect();
            for issue in &catalog_issues {
                println!("FAIL [{}] {}", issue.path, issue.message);
            }
            print_skill_issues(&catalog.issues);
            if has_flag(args, "--json") {
                println!(
                    "{}",
                    json!({
                        "skills": catalog.skills.len(),
                        "failed": failed + catalog_issues.len(),
                        "issues": catalog.issues,
                        "catalogIssues": catalog_issues,
                    })
                );
            }
            i32::from(failed > 0 || !catalog_issues.is_empty())
        }
        Some("recommend") => {
            let task = words.iter().skip(1).cloned().collect::<Vec<_>>().join(" ");
            let recommendations = harmus_core::skills::recommend(&catalog, &task, 5);
            if has_flag(args, "--json") {
                println!("{}", json!({ "recommendations": recommendations }));
                return 0;
            }
            if recommendations.is_empty() {
                println!("No active skill matches `{task}`.");
            }
            for recommendation in recommendations {
                println!(
                    "{:<24} {:.0}  {}",
                    recommendation.name, recommendation.score, recommendation.description
                );
                println!("  why: {}", recommendation.reason);
            }
            0
        }
        Some("usage") => {
            let usage = harmus_core::skills::usage_stats(&config.project_root);
            if has_flag(args, "--json") {
                println!("{}", json!(usage));
                return 0;
            }
            if usage.is_empty() {
                println!("No skill usage recorded yet.");
                return 0;
            }
            println!(
                "{:<24} {:>4} {:>9} {:>9} LAST USED",
                "NAME", "USES", "SUCCESS", "AVG MS"
            );
            for (name, stats) in usage {
                let average = if stats.uses == 0 {
                    0
                } else {
                    stats.total_ms / stats.uses as u64
                };
                println!(
                    "{:<24} {:>4} {:>8.0}% {:>9} {}",
                    name,
                    stats.uses,
                    stats.success_rate() * 100.0,
                    average,
                    stats.last_used
                );
            }
            0
        }
        Some("show") => {
            let Some(name) = words.get(1) else {
                eprintln!("usage: harmus-core skills show <name>");
                return 2;
            };
            let Some(skill) = catalog.find(name) else {
                eprintln!("# no skill named `{name}`");
                return 1;
            };
            if has_flag(args, "--json") {
                println!(
                    "{}",
                    json!({
                        "skill": skill,
                        "issues": harmus_core::skills::validate(skill),
                        "blocker": harmus_core::skills::activation_blocker(skill),
                    })
                );
            } else {
                print!("{}", skill.render());
                println!(
                    "\nstatus: {}\nscope: {}\npath: {}",
                    skill.status.as_str(),
                    skill.scope.as_str(),
                    skill.path
                );
                if let Some(blocker) = harmus_core::skills::activation_blocker(skill) {
                    println!("blocked: {blocker}");
                }
            }
            0
        }
        Some(action @ ("approve" | "enable" | "disable")) => {
            let Some(name) = words.get(1) else {
                eprintln!("usage: harmus-core skills {action} <name>");
                return 2;
            };
            let status = if action == "disable" {
                harmus_core::skills::SkillStatus::Disabled
            } else {
                harmus_core::skills::SkillStatus::Active
            };
            match harmus_core::skills::set_status(&config.project_root, name, status) {
                Ok(path) => {
                    println!("{}: {} → {}", name, path.display(), status.as_str());
                    0
                }
                Err(error) => {
                    eprintln!("# {error}");
                    1
                }
            }
        }
        Some(other) => {
            eprintln!(
                "harmus-core skills: unknown subcommand `{other}` (list, show, validate, recommend, usage, approve, enable, disable)"
            );
            2
        }
    }
}

pub fn cmd_memory(args: &[String]) -> i32 {
    const FLAGS: &[&str] = &["--cwd", "--kind", "--scope", "--confidence", "--stale-days"];
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let root = &config.project_root;
    let words = positional(args, FLAGS);
    let rest = words.iter().skip(1).cloned().collect::<Vec<_>>().join(" ");
    match words.first().map(String::as_str) {
        None | Some("list") => {
            let store = harmus_core::memory::load(root);
            if has_flag(args, "--json") {
                println!(
                    "{}",
                    json!({ "entries": store.entries, "issues": store.issues })
                );
                return 0;
            }
            if store.entries.is_empty() {
                println!("No memory entries recorded.");
            }
            for entry in &store.entries {
                println!("{}", entry.render());
                println!();
            }
            for issue in &store.issues {
                println!("warning: {issue}");
            }
            0
        }
        Some("search") => {
            let entries = harmus_core::memory::search(root, &rest, 50);
            if has_flag(args, "--json") {
                println!("{}", json!({ "entries": entries }));
                return 0;
            }
            if entries.is_empty() {
                println!("No memory entries match `{rest}`.");
            }
            for entry in &entries {
                println!("{}", entry.render());
                println!();
            }
            0
        }
        Some("add") => {
            let kind = flag_value(args, "--kind")
                .and_then(|raw| harmus_core::memory::MemoryKind::parse(&raw))
                .unwrap_or(harmus_core::memory::MemoryKind::Note);
            let scope = flag_value(args, "--scope")
                .and_then(|raw| harmus_core::memory::MemoryScope::parse(&raw))
                .unwrap_or(harmus_core::memory::MemoryScope::Project);
            match harmus_core::memory::add(
                root,
                scope,
                kind,
                &rest,
                "user",
                Vec::new(),
                Vec::new(),
                false,
                None,
            ) {
                Ok(outcome) => {
                    println!(
                        "{} {} ({})",
                        if outcome.duplicate {
                            "updated"
                        } else {
                            "recorded"
                        },
                        outcome.entry.id,
                        outcome.entry.kind.as_str()
                    );
                    0
                }
                Err(error) => {
                    eprintln!("# {error}");
                    1
                }
            }
        }
        Some("forget") => {
            let Some(id) = words.get(1) else {
                eprintln!("usage: harmus-core memory forget <id>");
                return 2;
            };
            match harmus_core::memory::forget(root, id) {
                Ok(entry) => {
                    println!("forgot {}: {}", entry.id, entry.text);
                    0
                }
                Err(error) => {
                    eprintln!("# {error}");
                    1
                }
            }
        }
        Some("correct") => {
            let Some(id) = words.get(1) else {
                eprintln!("usage: harmus-core memory correct <id> <new text> [--confidence low|medium|high]");
                return 2;
            };
            let text = words.iter().skip(2).cloned().collect::<Vec<_>>().join(" ");
            let confidence = flag_value(args, "--confidence");
            match harmus_core::memory::correct(root, id, &text, "user", confidence.as_deref()) {
                Ok(entry) => {
                    println!("corrected {}", entry.id);
                    0
                }
                Err(error) => {
                    eprintln!("# {error}");
                    1
                }
            }
        }
        Some("verify") => {
            let Some(id) = words.get(1) else {
                eprintln!("usage: harmus-core memory verify <id>");
                return 2;
            };
            match harmus_core::memory::mark_verified(root, id) {
                Ok(entry) => {
                    println!(
                        "verified {} at {}",
                        entry.id,
                        entry.verified_at.unwrap_or_default()
                    );
                    0
                }
                Err(error) => {
                    eprintln!("# {error}");
                    1
                }
            }
        }
        Some("diagnose") => {
            let stale_days = flag_value(args, "--stale-days")
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(90);
            let diagnostics = harmus_core::memory::diagnose(root, stale_days);
            if has_flag(args, "--json") {
                println!("{}", json!(diagnostics));
            } else {
                print!("{}", diagnostics.render());
            }
            if diagnostics.secret_shaped.is_empty() {
                0
            } else {
                1
            }
        }
        Some("prune") => {
            let removed = harmus_core::memory::prune_expired(root);
            println!(
                "removed {removed} expired entr{}",
                if removed == 1 { "y" } else { "ies" }
            );
            0
        }
        Some(other) => {
            eprintln!(
                "harmus-core memory: unknown subcommand `{other}` (list, search, add, correct, verify, diagnose, forget, prune)"
            );
            2
        }
    }
}

fn latest_session_with_tasks(summaries: Vec<SessionSummary>) -> Option<SessionSummary> {
    summaries.into_iter().find(|summary| summary.plan.is_some())
}

pub fn cmd_tasks(args: &[String]) -> i32 {
    const FLAGS: &[&str] = &["--cwd", "--session"];
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let words = positional(args, FLAGS);
    let session_id = flag_value(args, "--session").or_else(|| {
        latest_session_with_tasks(harmus_core::session::list_sessions(&config.project_root))
            .map(|summary| summary.id)
    });
    let Some(session_id) = session_id else {
        eprintln!("# no session with tasks; pass --session <id>");
        return 1;
    };
    let Some(summary) = harmus_core::session::find_session(&config.project_root, &session_id)
    else {
        eprintln!("# no session matching `{session_id}`");
        return 1;
    };
    let Ok(transcript) = harmus_core::session::load_transcript(&summary.path) else {
        eprintln!("# cannot read {}", summary.path.display());
        return 1;
    };
    let Some(mut plan) = transcript.plan else {
        eprintln!("# session {session_id} has no task graph");
        return 1;
    };

    match words.first().map(String::as_str) {
        None | Some("list") => {
            if has_flag(args, "--json") {
                println!(
                    "{}",
                    json!({ "plan": plan.to_json(), "summary": plan.summary_line() })
                );
            } else {
                print!("{}", plan.render());
                println!("\n{}", plan.summary_line());
                if !plan.workflow.is_empty() {
                    println!("workflow: {}", plan.workflow);
                }
            }
            0
        }
        Some("show") => {
            let Some(id) = words.get(1) else {
                eprintln!("usage: harmus-core tasks show <id> [--session <id>]");
                return 2;
            };
            let Some(index) = plan.find_task(id) else {
                eprintln!("# no task matching `{id}`");
                return 1;
            };
            let step = &plan.steps[index];
            let status = plan.effective_status(index);
            if has_flag(args, "--json") {
                println!(
                    "{}",
                    json!({
                        "task": step,
                        "status": status.as_str(),
                        "blocked": plan.is_blocked(index),
                        "ready": plan.is_ready(index),
                        "dependsOn": plan.dependencies.iter().filter(|d| d.from == index).map(|d| plan.steps[d.to].id.clone()).collect::<Vec<_>>(),
                    })
                );
            } else {
                println!(
                    "{} [{}] {} ({} · {} attempt(s))",
                    if step.id.is_empty() {
                        format!("t{}", index + 1)
                    } else {
                        step.id.clone()
                    },
                    status.as_str(),
                    step.title,
                    if step.agent.is_empty() {
                        "unassigned"
                    } else {
                        step.agent.as_str()
                    },
                    step.attempts
                );
                if !step.description.is_empty() {
                    println!("{}", step.description);
                }
                if !step.note.is_empty() {
                    println!("note: {}", step.note);
                }
                println!("status: {}", status.as_str());
                let deps = plan
                    .dependencies
                    .iter()
                    .filter(|dep| dep.from == index)
                    .map(|dep| plan.steps[dep.to].id.as_str())
                    .collect::<Vec<_>>();
                if !deps.is_empty() {
                    println!("depends on: {}", deps.join(", "));
                }
                println!(
                    "blocked: {} · ready: {}",
                    plan.is_blocked(index),
                    plan.is_ready(index)
                );
            }
            0
        }
        Some(action @ ("cancel" | "retry")) => {
            let target = words.get(1);
            let result = match (action, target) {
                ("cancel", Some(id)) => plan
                    .find_task(id)
                    .ok_or_else(|| format!("no task matching `{id}`"))
                    .and_then(|index| plan.cancel(index)),
                ("cancel", None) => {
                    plan.cancel_all();
                    Ok(())
                }
                ("retry", Some(id)) => plan
                    .find_task(id)
                    .ok_or_else(|| format!("no task matching `{id}`"))
                    .and_then(|index| plan.retry(index)),
                ("retry", None) => Err("usage: harmus-core tasks retry <id>".into()),
                _ => unreachable!(),
            };
            match result {
                Ok(()) => match append_plan_record(&summary.path, &plan) {
                    Ok(()) => {
                        println!("{}", plan.summary_line());
                        0
                    }
                    Err(error) => {
                        eprintln!("# {error}");
                        1
                    }
                },
                Err(error) => {
                    eprintln!("# {error}");
                    1
                }
            }
        }
        Some(other) => {
            eprintln!(
                "harmus-core tasks: unknown subcommand `{other}` (list, show, cancel, retry)"
            );
            2
        }
    }
}

/// Appends the updated plan to the transcript so the CLI and the agent loop
/// agree after a manual cancel or retry.
fn append_plan_record(path: &Path, plan: &harmus_core::plan::Plan) -> Result<(), String> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let record = json!({
        "type": "plan",
        "plan": plan.to_json(),
        "at": harmus_core::util::timestamp_iso(),
    });
    writeln!(file, "{record}").map_err(|e| format!("cannot write {}: {e}", path.display()))
}

pub fn cmd_workflows(args: &[String]) -> i32 {
    const FLAGS: &[&str] = &["--cwd", "--model"];
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let words = positional(args, FLAGS);
    match words.first().map(String::as_str) {
        None | Some("list") => {
            let workflows = harmus_core::workflow::discover(&config.project_root);
            if has_flag(args, "--json") {
                println!("{}", serde_json::to_value(&workflows).unwrap_or_default());
                return 0;
            }
            println!("{:<20} {:<6} DESCRIPTION", "NAME", "STEPS");
            for workflow in &workflows {
                println!("{}", workflow.summary_line());
            }
            0
        }
        Some("show") => {
            let Some(name) = words.get(1) else {
                eprintln!("usage: harmus-core workflows show <name>");
                return 2;
            };
            match harmus_core::workflow::find(&config.project_root, name) {
                Some(workflow) => {
                    if has_flag(args, "--json") {
                        println!("{}", serde_json::to_value(&workflow).unwrap_or_default());
                    } else {
                        print!("{}", workflow.render());
                        let issues = harmus_core::workflow::validate(&workflow);
                        if !issues.is_empty() {
                            println!("issues:");
                            for issue in issues {
                                println!("  - {issue}");
                            }
                        }
                    }
                    0
                }
                None => {
                    eprintln!("# no workflow named `{name}`");
                    1
                }
            }
        }
        Some("run") => {
            let Some(name) = words.get(1) else {
                eprintln!("usage: harmus-core workflows run <name> <goal> [--yes] [--model id]");
                return 2;
            };
            let goal = words[2..].join(" ");
            if goal.trim().is_empty() {
                eprintln!("usage: harmus-core workflows run <name> <goal> [--yes] [--model id]");
                return 2;
            }
            let Some(workflow) = harmus_core::workflow::find(&config.project_root, name) else {
                eprintln!("# no workflow named `{name}`");
                return 1;
            };
            let resolved = match config.resolve_task_model(
                TaskKind::Implementation,
                flag_value(args, "--model").as_deref(),
            ) {
                Ok(resolved) => resolved,
                Err(error) => {
                    eprintln!("harmus-core: {error}");
                    return 1;
                }
            };
            let provider = harmus_core::agent::provider_for(&resolved);
            let session = create_session(&cwd, &config, &resolved, &[]);
            let auto = has_flag(args, "--yes");
            let approve = approval_hook(auto);
            let json_mode = has_flag(args, "--json");
            let mut emit = |event: harmus_core::orchestrator::TaskEvent| {
                print_event(&event.to_agent_event(), json_mode, false);
            };
            match harmus_core::workflow::run(
                &session,
                &config,
                &workflow,
                &goal,
                provider.as_ref(),
                auto,
                Some(&approve),
                &mut emit,
            ) {
                Ok(report) => {
                    if json_mode {
                        println!("{}", serde_json::to_value(&report).unwrap_or_default());
                    } else {
                        println!("\n{}", report.render());
                    }
                    if report.failed() > 0 || !report.conflicts.is_empty() {
                        1
                    } else {
                        0
                    }
                }
                Err(error) => {
                    eprintln!("# {error}");
                    1
                }
            }
        }
        Some(other) => {
            eprintln!("harmus-core workflows: unknown subcommand `{other}` (list, show, run)");
            2
        }
    }
}

pub fn cmd_agents(args: &[String]) -> i32 {
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let profile = |role: harmus_core::subagent::AgentRole| {
        harmus_core::subagent::RoleProfile::for_config(&config, role)
    };
    if has_flag(args, "--json") {
        let roles: Vec<Value> = harmus_core::subagent::AgentRole::ALL
            .iter()
            .map(|role| {
                let effective = profile(*role);
                json!({
                    "role": role.as_str(),
                    "description": role.description(),
                    "readOnly": role.read_only(),
                    "writesFiles": role.writes_files(),
                    "tools": effective.tools,
                    "model": effective.model,
                    "fallbacks": effective.fallbacks,
                    "maxSteps": effective.max_steps,
                    "maxToolCalls": effective.max_tool_calls,
                    "timeoutSecs": effective.timeout_secs,
                    "tokenBudget": effective.token_budget,
                })
            })
            .collect();
        println!("{}", json!({ "agents": roles }));
        return 0;
    }
    println!("{:<14} {:<10} {:<22} DESCRIPTION", "ROLE", "MODE", "MODEL");
    for role in harmus_core::subagent::AgentRole::ALL {
        let effective = profile(*role);
        println!(
            "{:<14} {:<10} {:<22} {}",
            role.as_str(),
            if role.read_only() {
                "read-only"
            } else {
                "writes"
            },
            effective
                .model
                .clone()
                .unwrap_or_else(|| "(session model)".to_string()),
            role.description()
        );
    }
    println!(
        "\nDelegation: {} (max {} per turn, {} parallel, {}s timeout)",
        if config.subagents.enabled {
            "enabled"
        } else {
            "disabled"
        },
        config.subagents.max_delegations,
        config.subagents.max_parallel,
        config.subagents.timeout_secs
    );
    println!(
        "File changes by subagents: {}",
        if config.subagents.allow_implementation {
            "allowed"
        } else {
            "disabled (subagents.allowImplementation)"
        }
    );
    println!(
        "Workspace isolation: {} (parallel writes: {})",
        config.workspaces.isolation.as_str(),
        if config.workspaces.parallel_writes {
            "enabled"
        } else {
            "disabled (workspaces.parallelWrites)"
        }
    );
    let review = harmus_core::subagent::RoleProfile::for_config(
        &config,
        harmus_core::subagent::AgentRole::Review,
    );
    println!(
        "Review agent: {} (gate: {})",
        review
            .model
            .clone()
            .unwrap_or_else(|| "(session model)".to_string()),
        match config.review_gate {
            harmus_core::review::GatePolicy::Blocking =>
                "blocking — a critical finding stops integration",
            harmus_core::review::GatePolicy::Advisory => "advisory — findings are reported only",
            harmus_core::review::GatePolicy::Off => "off — write tasks are not reviewed",
        }
    );
    println!(
        "MCP: {}",
        if !config.mcp.enabled {
            "disabled (mcp.enabled)".to_string()
        } else if config.mcp.servers.is_empty() {
            "enabled, no servers configured".to_string()
        } else {
            format!(
                "enabled, {} server(s): {}",
                config.mcp.servers.len(),
                config
                    .mcp
                    .servers
                    .iter()
                    .map(|server| server.name.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    );
    0
}

/// `harmus-core workspaces [list|clean] [--json]`
pub fn cmd_workspaces(args: &[String]) -> i32 {
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let manager =
        harmus_core::workspace::WorkspaceManager::new(&config.project_root, config.workspaces.keep);
    let action = positional(args, &[])
        .into_iter()
        .next()
        .unwrap_or_else(|| "list".to_string());
    match action.as_str() {
        "clean" | "prune" => {
            let removed = match manager.prune() {
                Ok(removed) => removed,
                Err(error) => {
                    eprintln!("# {error}");
                    return 1;
                }
            };
            if has_flag(args, "--json") {
                println!(
                    "{}",
                    json!({
                        "removed": removed.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>(),
                    })
                );
            } else if removed.is_empty() {
                println!("no workspaces to clean");
            } else {
                for path in removed {
                    println!("removed {}", path.display());
                }
            }
            0
        }
        "list" => {
            let available = manager.available();
            let workspaces = manager.list();
            if has_flag(args, "--json") {
                println!(
                    "{}",
                    json!({
                        "available": available,
                        "isolation": config.workspaces.isolation.as_str(),
                        "parallelWrites": config.workspaces.parallel_writes,
                        "maxParallelWrites": config.workspaces.max_parallel_writes,
                        "workspaces": workspaces,
                    })
                );
                return 0;
            }
            println!(
                "isolation: {} (worktree available: {})",
                config.workspaces.isolation.as_str(),
                if available { "yes" } else { "no" }
            );
            println!(
                "parallel writes: {}{}",
                if config.workspaces.parallel_writes {
                    "enabled"
                } else {
                    "disabled"
                },
                if config.workspaces.parallel_writes && !available {
                    " — needs a git repository with a commit"
                } else {
                    ""
                }
            );
            if workspaces.is_empty() {
                println!("no isolated workspaces");
            } else {
                for workspace in workspaces {
                    println!(
                        "{:<16} {:<8} {}{}",
                        workspace.task_id,
                        if workspace.registered {
                            "live"
                        } else {
                            "stale"
                        },
                        workspace.path.display(),
                        if workspace.files.is_empty() {
                            String::new()
                        } else {
                            format!(" ({})", workspace.files.join(", "))
                        }
                    );
                }
            }
            0
        }
        other => {
            eprintln!("workspaces: unknown action `{other}` (list, clean)");
            2
        }
    }
}

/// `harmus-core mcp [list] [--json]`
pub fn cmd_mcp(args: &[String]) -> i32 {
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let action = positional(args, &[])
        .into_iter()
        .next()
        .unwrap_or_else(|| "list".to_string());
    if action != "list" {
        eprintln!("mcp: unknown action `{action}` (list)");
        return 2;
    }
    if !config.mcp.enabled {
        if has_flag(args, "--json") {
            println!(
                "{}",
                json!({ "enabled": false, "servers": [], "tools": [] })
            );
        } else {
            println!(
                "MCP is disabled (mcp.enabled = false). Configure servers under `mcp.servers` and enable it explicitly."
            );
        }
        return 0;
    }
    let registry = harmus_core::mcp::McpRegistry::from_config(&config, &config.project_root);
    let (tools, status) = registry.discover();
    registry.shutdown();
    if has_flag(args, "--json") {
        println!(
            "{}",
            json!({ "enabled": true, "servers": status, "tools": tools })
        );
    } else {
        print!(
            "{}",
            harmus_core::mcp::render_status(&tools, &status, Some(&registry))
        );
    }
    0
}

/// `harmus-core artifacts [--session ID] [--json]`
pub fn cmd_artifacts(args: &[String]) -> i32 {
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let sessions: Vec<String> = match flag_value(args, "--session") {
        Some(id) => vec![id],
        None => harmus_core::session::list_sessions(&config.project_root)
            .iter()
            .map(|meta| meta.id.clone())
            .take(10)
            .collect(),
    };
    let mut boards: Vec<Value> = Vec::new();
    for id in &sessions {
        let board = harmus_core::artifacts::ArtifactBoard::for_session(&config.project_root, id);
        let artifacts = board.all();
        if artifacts.is_empty() && flag_value(args, "--session").is_none() {
            continue;
        }
        if has_flag(args, "--json") {
            boards.push(json!({ "session": id, "artifacts": artifacts }));
        } else {
            println!("session {id}");
            for artifact in &artifacts {
                println!(
                    "  [{}] {} — {}",
                    artifact.kind.as_str(),
                    artifact.task_id,
                    artifact.title
                );
            }
        }
    }
    if has_flag(args, "--json") {
        println!("{}", json!({ "sessions": boards }));
    } else if boards.is_empty() && flag_value(args, "--session").is_none() {
        println!("no artifacts recorded");
    }
    0
}

pub fn cmd_autonomy(args: &[String]) -> i32 {
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    if has_flag(args, "--json") {
        println!(
            "{}",
            json!({
                "level": config.autonomy.as_str(),
                "description": config.autonomy.description(),
                "allowDestructive": config.allow_destructive,
                "confirmBash": config.confirm_bash,
            })
        );
        return 0;
    }
    println!("autonomy: {}", config.autonomy.as_str());
    println!("  {}", config.autonomy.description());
    println!(
        "  destructive commands: {}",
        if config.allow_destructive {
            "allowed without approval (security.allowDestructive)"
        } else {
            "require approval"
        }
    );
    println!(
        "  confirmBash: {}",
        if config.confirm_bash { "on" } else { "off" }
    );
    println!("  publishing (commit, push, merge, tag, PR): always requires approval");
    0
}

pub fn cmd_deliver(args: &[String]) -> i32 {
    const FLAGS: &[&str] = &[
        "--cwd",
        "--message",
        "--json",
        "--commit",
        "--yes",
        "--review",
    ];
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let root = config.project_root.clone();
    let mut paths = positional(args, FLAGS);
    if paths.is_empty() {
        match harmus_core::git::status(&root) {
            Ok(status) => {
                paths = status
                    .into_iter()
                    .map(|entry| entry.path)
                    .filter(|path| !path.starts_with(".harmus/"))
                    .collect();
            }
            Err(error) => {
                eprintln!("# deliver: cannot read the working tree: {error}");
                return 2;
            }
        }
    }
    let evidence = harmus_core::evidence::latest_any(&root);
    let review_findings = if has_flag(args, "--review") {
        match harmus_core::review::collect_input(&root, false, &paths) {
            Ok(input) => harmus_core::review::static_findings_at(Some(&root), &input)
                .into_iter()
                .filter(|finding| finding.severity == harmus_core::review::Severity::High)
                .count(),
            Err(error) => {
                eprintln!("# deliver: review could not run: {error}");
                return 2;
            }
        }
    } else {
        0
    };
    let goal = flag_value(args, "--message").unwrap_or_default();
    let mut report =
        harmus_core::delivery::prepare_with(&root, &paths, &[], evidence, review_findings, &goal);
    let message = if goal.is_empty() {
        report.commit_message.clone()
    } else {
        goal
    };
    let wants_commit = has_flag(args, "--commit");
    let approved = has_flag(args, "--yes");
    if has_flag(args, "--json") && !wants_commit {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
        return 0;
    }
    print!("{}", report.render());
    if !wants_commit {
        return 0;
    }
    if !approved {
        eprintln!("# deliver: committing needs explicit approval; re-run with --commit --yes");
        return 2;
    }
    match harmus_core::delivery::commit(&root, &mut report, &message, false) {
        Ok(info) => {
            if has_flag(args, "--json") {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&info).unwrap_or_default()
                );
            } else {
                println!(
                    "committed {} ({} file(s)); nothing was pushed",
                    info.short_sha,
                    info.files.len()
                );
            }
            0
        }
        Err(error) => {
            eprintln!("# deliver: {error}");
            2
        }
    }
}

pub fn cmd_trace(args: &[String]) -> i32 {
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let session_id = flag_value(args, "--session").or_else(|| {
        harmus_core::session::list_sessions(&config.project_root)
            .into_iter()
            .next()
            .map(|summary| summary.id)
    });
    let Some(session_id) = session_id else {
        eprintln!("# no sessions yet; run a request first");
        return 1;
    };
    let records = harmus_core::trace::read(&config.project_root, &session_id);
    if has_flag(args, "--json") {
        println!(
            "{}",
            json!({
                "session": session_id,
                "summary": harmus_core::trace::summarize(&records),
                "events": records,
            })
        );
        return 0;
    }
    if records.is_empty() {
        println!("No trace recorded for session {session_id}.");
        return 0;
    }
    println!("session: {session_id}");
    print!("{}", harmus_core::trace::render(&records));
    0
}

/// `harmus-core update` — check for a newer release and, with `--yes`, install
/// it through whichever path owns this installation.
pub fn cmd_update(args: &[String]) -> i32 {
    use harmus_core::update::{self, release::Channel, CheckOptions};

    if has_flag(args, "--help") || has_flag(args, "-h") {
        let help = [
            "harmus-core update [options]",
            "",
            "Reports the installed version, the newest release in the channel, how",
            "Harmus was installed, and what running the update would do.",
            "",
            "OPTIONS:",
            "  --check              only check (the default when no flag is given)",
            "  --yes | -y           perform the update when it is safe to do so",
            "  --version <x.y.z>    target one release instead of the newest",
            "  --channel <name>     stable (default) or preview",
            "  --force              ignore the cached release metadata",
            "  --rollback           restore the binaries kept by the last update",
            "  --json               machine-readable report",
            "",
            "Package-manager installations are updated through their owner",
            "(npm, Bun, pnpm, Yarn, Homebrew). Nix and Docker installations are",
            "never modified in place; the correct commands are printed instead.",
        ];
        println!("{}", help.join("\n"));
        return 0;
    }

    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);

    let channel_flag = flag_value(args, "--channel")
        .as_deref()
        .and_then(Channel::parse);

    // `--cached` and `--status` only read the local metadata cache.
    if has_flag(args, "--cached") && !has_flag(args, "--status") {
        if !config.updates.enabled || !config.updates.notify {
            return 0;
        }
        let status = update::status_from_cache(&config.updates, channel_flag);
        match status.notice() {
            Some(notice) => println!("{notice}"),
            None => return 0,
        }
        return 0;
    }

    if has_flag(args, "--status") {
        let status = update::status_from_cache(&config.updates, channel_flag);
        if has_flag(args, "--json") {
            println!("{}", status.to_json());
        } else {
            print!("{}", status.render());
        }
        return 0;
    }

    let channel = match flag_value(args, "--channel").as_deref() {
        None => None,
        Some(name) => match Channel::parse(name) {
            Some(channel) => Some(channel),
            None => {
                eprintln!("harmus-core update: unknown channel `{name}` (use stable or preview)");
                return 2;
            }
        },
    };

    if has_flag(args, "--rollback") {
        let installation = update::detect::detect();
        return match update::rollback(&installation) {
            Ok(message) => {
                if has_flag(args, "--json") {
                    println!("{}", json!({ "ok": true, "message": message }));
                } else {
                    println!("{message}");
                }
                0
            }
            Err(error) => {
                if has_flag(args, "--json") {
                    println!("{}", json!({ "ok": false, "error": error }));
                } else {
                    eprintln!("harmus-core update: {error}");
                }
                1
            }
        };
    }

    let options = CheckOptions {
        version: flag_value(args, "--version"),
        channel,
        force: has_flag(args, "--force"),
        timeout: Some(std::time::Duration::from_secs(config.updates.timeout_secs)),
    };
    let status = update::check(&config.updates, &options);
    let approve = has_flag(args, "--yes") || has_flag(args, "-y") || has_flag(args, "--install");
    let json = has_flag(args, "--json");

    if !approve {
        if json {
            println!("{}", status.to_json());
        } else {
            print!("{}", status.render());
        }
        return if status.error.is_some() && status.latest.is_none() {
            1
        } else {
            0
        };
    }

    if status.error.is_some() && status.latest.is_none() {
        if json {
            println!("{}", status.to_json());
        } else {
            print!("{}", status.render());
        }
        return 1;
    }

    let mut steps: Vec<String> = Vec::new();
    let result = update::run(&status, true, &mut |step| {
        if !json {
            eprintln!("  {step}");
        }
        steps.push(step.to_string());
    });
    match result {
        Ok(message) => {
            if json {
                let mut value = status.to_json();
                value["ok"] = json!(true);
                value["message"] = json!(message);
                value["steps"] = json!(steps);
                println!("{value}");
            } else {
                print!("{}", status.render());
                println!("\n{message}");
            }
            0
        }
        Err(error) => {
            if json {
                let mut value = status.to_json();
                value["ok"] = json!(false);
                value["error"] = json!(error);
                value["steps"] = json!(steps);
                println!("{value}");
            } else {
                print!("{}", status.render());
                eprintln!("\nharmus-core update: {error}");
            }
            1
        }
    }
}

/// `harmus-core modes [--json]` — the development modes and what each enforces.
pub fn cmd_modes(args: &[String]) -> i32 {
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let active = match harmus_core::mode::ModePolicy::from_config(&config) {
        Ok(policy) => policy,
        Err(error) => {
            eprintln!("harmus-core modes: {error}");
            return 1;
        }
    };
    let policies: Vec<harmus_core::mode::ModePolicy> = harmus_core::mode::Mode::ALL
        .iter()
        .map(|mode| harmus_core::mode::ModePolicy::resolve(*mode, &config))
        .collect();
    if has_flag(args, "--json") {
        println!(
            "{}",
            json!({
                "active": active.mode.as_str(),
                "modes": policies.iter().map(|policy| policy.to_json()).collect::<Vec<_>>(),
            })
        );
        return 0;
    }
    println!(
        "mode: {} (configure with --mode, HARMUS_MODE, or mode in settings)",
        active.mode.as_str()
    );
    for policy in &policies {
        let marker = if policy.mode == active.mode { "*" } else { " " };
        println!(
            "{marker} {:<10} writes {:<12} {}",
            policy.mode.as_str(),
            policy.writes.as_str(),
            policy.mode.description()
        );
        println!("    tools: {}", policy.tool_names().join(", "));
        let mut rules = Vec::new();
        if policy.require_plan {
            rules.push("requires a plan".to_string());
        }
        if policy.require_verification {
            rules.push("requires passing checks".to_string());
        }
        if policy.writes.allows_any() && policy.read_before_write > 0 {
            rules.push(format!(
                "reads {} file(s) before writing",
                policy.read_before_write
            ));
        }
        if policy.writes.allows_any() && policy.require_command_before_write {
            rules.push("observes the failure before editing".to_string());
        }
        if !policy.allow_external_tools {
            rules.push("plugin/MCP tools off".to_string());
        }
        if !rules.is_empty() {
            println!("    rules: {}", rules.join("; "));
        }
    }
    0
}

/// `harmus-core answer "<question>" [--json]` — grounded repository answers.
pub fn cmd_answer(args: &[String]) -> i32 {
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let question = positional(args, &["--cwd"]).join(" ");
    if question.trim().is_empty() {
        eprintln!("harmus-core answer: provide a question, e.g. `harmus answer \"where is auth implemented?\"`");
        return 2;
    }
    let answer = harmus_core::answer::answer_located(
        &config.project_root,
        &question,
        config.index.max_files,
    );
    if has_flag(args, "--json") {
        println!("{}", json!(answer));
        return 0;
    }
    print!("{}", answer.render());
    0
}

/// `harmus-core doctor --report [path]` — write a redacted diagnostic report.
///
/// The report is written locally, never uploaded. Secrets are stripped with
/// the same redaction rules the trace writer uses, and configured paths can be
/// replaced with placeholders through `--redact-paths`.
pub fn cmd_doctor_report(args: &[String]) -> i32 {
    let cwd = cwd_arg(args);
    let config = Config::load(&cwd);
    let target = flag_value(args, "--report")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            config
                .project_root
                .join(".harmus")
                .join("doctor-report.txt")
        });
    let redact_paths = has_flag(args, "--redact-paths");

    let installation = harmus_core::update::detect::detect();
    let model = config
        .resolve_model(None)
        .map(|resolved| resolved.id())
        .unwrap_or_else(|_| "(not resolved)".to_string());
    let policy = harmus_core::mode::ModePolicy::from_config(&config);
    let diagnostics = harmus_core::index::diagnose(&config.project_root);
    let sessions = harmus_core::session::list_sessions(&config.project_root);
    let skills = harmus_core::skills::discover(&config.project_root);
    let memory = harmus_core::memory::load(&config.project_root);

    let mut report = String::new();
    report.push_str("Harmus diagnostic report\n");
    report.push_str(&format!(
        "generated   : {}\n",
        harmus_core::util::timestamp_iso()
    ));
    report.push_str(&format!("version     : {}\n", harmus_core::VERSION));
    report.push_str(&format!("product     : {}\n", harmus_core::PRODUCT));
    report.push_str(&format!("os          : {}\n", std::env::consts::OS));
    report.push_str(&format!("arch        : {}\n", std::env::consts::ARCH));
    report.push_str(&format!(
        "install     : {} (read-only: {})\n",
        installation.source.as_str(),
        installation.read_only
    ));
    report.push_str(&format!("model       : {model}\n"));
    report.push_str(&format!(
        "context     : {} tokens, compact at {:.0}%\n",
        config
            .context_window
            .unwrap_or(harmus_core::config::DEFAULT_CONTEXT_WINDOW),
        config.compact_threshold * 100.0
    ));
    report.push_str(&format!(
        "security    : autonomy={}, confirmBash={}, allowDestructive={}, workspaceOnly={}\n",
        config.autonomy.as_str(),
        config.confirm_bash,
        config.allow_destructive,
        !config.allow_outside_workspace
    ));
    match &policy {
        Ok(policy) => {
            report.push_str(&format!(
                "mode        : {} (writes {})\n",
                policy.mode.as_str(),
                policy.writes.as_str()
            ));
            report.push_str(&format!(
                "strategy    : {}\n",
                match config.strategy.force {
                    Some(forced) => format!("forced {}", forced.as_str()),
                    None if config.strategy.auto => "adaptive".to_string(),
                    None => "planned".to_string(),
                }
            ));
        }
        Err(error) => report.push_str(&format!("mode        : invalid ({error})\n")),
    }
    report.push_str(&format!(
        "index       : present={}, files={}, stale={}, partial={}\n",
        diagnostics.present,
        diagnostics.files,
        diagnostics.stale.len(),
        diagnostics.partial
    ));
    report.push_str(&format!("sessions    : {}\n", sessions.len()));
    report.push_str(&format!(
        "skills      : {} found, {} active, {} error(s)\n",
        skills.skills.len(),
        skills.active().len(),
        skills.errors()
    ));
    report.push_str(&format!("memory      : {} entries\n", memory.entries.len()));
    report.push_str(&format!(
        "mcp         : {} server(s) configured\n",
        config.mcp.servers.len()
    ));
    if let Some(root) = harmus_core::git::repo_root(&cwd) {
        report.push_str(&format!(
            "git         : branch {}\n",
            harmus_core::git::branch(&cwd).unwrap_or_else(|| "(detached)".into())
        ));
        let _ = root;
    }

    if redact_paths {
        let home = std::env::var("HOME").unwrap_or_default();
        let project = config.project_root.to_string_lossy().to_string();
        if !home.is_empty() {
            report = report.replace(&home, "<home>");
        }
        if !project.is_empty() {
            report = report.replace(&project, "<project>");
        }
    }
    let report = harmus_core::security::redact_secrets(&report);
    if let Some(parent) = target.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::write(&target, &report) {
        Ok(()) => {
            println!("report written to {}", target.display());
            println!("  redacted: API keys, tokens, passwords; uploaded: never");
            if !redact_paths {
                println!("  tip: add --redact-paths to replace home and project paths");
            }
            0
        }
        Err(error) => {
            eprintln!("harmus-core: cannot write report: {error}");
            1
        }
    }
}
