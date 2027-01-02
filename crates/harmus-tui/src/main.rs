//! harmus-tui — the Harmus interactive terminal UI, built with OpenTUI.
//!
//! A split-footer transcript with markdown rendering, syntax highlighting,
//! collapsible tool output, streaming status, input history, multiline
//! input, and session management. Harmus is a Fumaly project.
//!
//! The event loop never blocks on agent work. Agent turns, verification,
//! compaction, review, and repository inspection run on worker threads and
//! report through a channel. A self-rescheduling timer drains that channel,
//! commits finished transcript rows to the scrollback once, and repaints the
//! status line. The timer stops when there is nothing to do, so an idle TUI
//! uses no CPU.

mod render;
mod transcript;

use harmus_core::agent::{provider_for, run_planning_turn, run_turn, AgentEvent, AgentHooks};
use harmus_core::config::Config;
use harmus_core::context::load_context_files;
use harmus_core::plan::Plan;
use harmus_core::security::ApprovalRequest;
use harmus_core::session::{self, Session};
use harmus_core::system::build_system_prompt;
use harmus_core::update as updater;
use harmus_core::verify::VerificationReport;
use opentui::input::KeyEventKind;
use opentui::native::MouseTracking;
use opentui::prelude::*;
use opentui::split::{Scrollback, SnapshotOptions, SplitFooter};
use render::{status_line, History, StatusInfo, StyleKey, StyledLine};
use std::cell::{Cell, RefCell};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use transcript::{Entry, EntryKind, SearchHit, Transcript};

const FOOTER_HEIGHT: u16 = 7;
/// How often the pump drains worker messages while something is happening.
const PUMP_INTERVAL: Duration = Duration::from_millis(33);
/// The spinner changes at this rate; the rest of the status line is cached.
const SPINNER_INTERVAL: Duration = Duration::from_millis(100);
/// Token counts, the plan summary, and the provider kind refresh this often.
const STATUS_REFRESH: Duration = Duration::from_millis(500);
/// A resize waits this long before the transcript is rebuilt, so a drag or an
/// SSH reconnect does not replay once per resize event.
const REPLAY_DEBOUNCE: Duration = Duration::from_millis(120);
/// Rows per scrollback snapshot; the native renderer has a per-frame limit.
const MAX_BATCH_ROWS: usize = 256;
/// How long a background command may keep the pump alive without a reply.
const BACKGROUND_GRACE: Duration = Duration::from_secs(30);
const CANCEL_REPEAT: Duration = Duration::from_millis(300);
const CANCEL_GRACE: Duration = Duration::from_millis(800);
const IDLE_DETAIL: &str =
    " Enter sends · Ctrl+J newline · Ctrl+P/N history · Ctrl+O expand · Esc quits";
const IDLE_DETAIL_NARROW: &str = " Enter sends · Ctrl+J newline · Esc quits";
const IDLE_DETAIL_COMPACT: &str = " Enter sends · Ctrl+J newline · Esc";
const IDLE_DETAIL_TINY: &str = " Esc quits · Ctrl+O expand";
const DRAFT_DETAIL: &str = " Enter sends · Ctrl+J newline · Esc clears · Ctrl+O expand";
const RUNNING_DETAIL: &str = " typing works · Enter queues · Esc cancels";
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

#[derive(Clone)]
struct Ui {
    transcript: Rc<RefCell<Transcript>>,
    dirty: Rc<Cell<bool>>,
    running: Rc<Cell<bool>>,
    spinner: Rc<Cell<usize>>,
    approval: Rc<RefCell<Option<PendingApproval>>>,
    queued: Rc<RefCell<Option<String>>>,
    activity: Rc<RefCell<Option<String>>>,
    tasks: Rc<RefCell<TaskBoard>>,
    last_status: Rc<RefCell<String>>,
    tokens: Rc<RefCell<(usize, u64)>>,
    tokens_at: Rc<Cell<Instant>>,
    replay_at: Rc<Cell<Option<Instant>>>,
    pump_scheduled: Rc<Cell<bool>>,
    last_spinner: Rc<Cell<Instant>>,
    pending: Rc<Cell<usize>>,
    pending_until: Rc<Cell<Option<Instant>>>,
    cancel_at: Rc<Cell<Option<Instant>>>,
    /// A cleared turn still finishing: its events must not repopulate the view.
    discard: Rc<Cell<bool>>,
    search: Rc<RefCell<Option<SearchState>>>,
    /// Whether new output should follow the bottom of the transcript.
    scroll_follow: Rc<Cell<bool>>,
    /// First visible rendered row when the user has scrolled away from the bottom.
    scroll_top: Rc<Cell<usize>>,
    /// Rendered rows at the last scroll measurement.
    scroll_total: Rc<Cell<usize>>,
    /// Rendered rows, reused across scroll steps until the transcript changes.
    rows_cache: Rc<RefCell<Option<RowCache>>>,
    /// Development mode reported by the last turn.
    mode: Rc<RefCell<Option<String>>>,
    /// Execution strategy reported by the last turn.
    strategy: Rc<RefCell<Option<String>>>,
}

struct RowCache {
    width: usize,
    revision: u64,
    rows: Rc<Vec<StyledLine>>,
}

/// Compact view of the task graph for the status area.
#[derive(Debug, Clone, Default)]
struct TaskBoard {
    workflow: String,
    workflow_status: String,
    order: Vec<String>,
    items: std::collections::HashMap<String, TaskItem>,
}

#[derive(Debug, Clone, Default)]
struct TaskItem {
    title: String,
    agent: String,
    status: String,
    summary: String,
    /// Live supervision counters from the running agent.
    turns: u32,
    tool_calls: u32,
    tokens: u64,
    elapsed_ms: u64,
    /// Integration outcome for an isolated task.
    integration: String,
    /// Artifacts this task posted (kind: title).
    artifacts: Vec<String>,
}

impl TaskBoard {
    fn clear(&mut self) {
        self.workflow.clear();
        self.workflow_status.clear();
        self.order.clear();
        self.items.clear();
    }

    fn set_workflow(&mut self, name: &str, status: &str) {
        if self.workflow != name {
            self.clear();
        }
        self.workflow = name.to_string();
        self.workflow_status = status.to_string();
    }

    fn update(&mut self, id: &str, title: &str, agent: &str, status: &str, summary: &str) {
        if !self.items.contains_key(id) {
            self.order.push(id.to_string());
        }
        let item = self.items.entry(id.to_string()).or_default();
        if !title.is_empty() {
            item.title = title.to_string();
        }
        if !agent.is_empty() {
            item.agent = agent.to_string();
        }
        item.status = status.to_string();
        if !summary.is_empty() {
            item.summary = summary.to_string();
        }
    }

    /// Update live counters for a running task.
    fn progress(
        &mut self,
        id: &str,
        agent: &str,
        turns: u32,
        tool_calls: u32,
        tokens: u64,
        elapsed_ms: u64,
    ) {
        if !self.items.contains_key(id) {
            self.order.push(id.to_string());
        }
        let item = self.items.entry(id.to_string()).or_default();
        if !agent.is_empty() {
            item.agent = agent.to_string();
        }
        item.turns = turns;
        item.tool_calls = tool_calls;
        item.tokens = tokens;
        item.elapsed_ms = elapsed_ms;
        if item.status.is_empty() {
            item.status = "running".to_string();
        }
    }

    fn set_integration(&mut self, task_id: &str, status: &str) {
        if let Some(item) = self.items.get_mut(task_id) {
            item.integration = status.to_string();
        }
    }

    fn add_artifact(&mut self, task_id: &str, kind: &str, title: &str) {
        if let Some(item) = self.items.get_mut(task_id) {
            item.artifacts.push(format!("{kind}: {title}"));
        }
    }

    /// One line per running agent: role, objective, progress.
    fn agents_line(&self) -> Option<String> {
        let mut running: Vec<&TaskItem> = self
            .order
            .iter()
            .filter_map(|id| self.items.get(id))
            .filter(|item| matches!(item.status.as_str(), "in_progress" | "running" | "started"))
            .collect();
        if running.is_empty() {
            return None;
        }
        running.truncate(3);
        let parts: Vec<String> = running
            .iter()
            .map(|item| {
                let role = if item.agent.is_empty() {
                    "task"
                } else {
                    item.agent.as_str()
                };
                let stats = if item.turns > 0 {
                    format!(
                        " ({}t·{}c·{}s)",
                        item.turns,
                        item.tool_calls,
                        item.elapsed_ms / 1000
                    )
                } else {
                    String::new()
                };
                format!("{role}: {}{stats}", truncate_chars(&item.title, 40))
            })
            .collect();
        Some(format!(" agents ▸ {}", parts.join("  ·  ")))
    }

    fn sync_plan(&mut self, plan: &Plan) {
        self.order = plan.steps.iter().map(|step| step.id.clone()).collect();
        self.items.clear();
        for (index, step) in plan.steps.iter().enumerate() {
            let status = plan.effective_status(index).as_str().to_string();
            self.items.insert(
                step.id.clone(),
                TaskItem {
                    title: step.title.clone(),
                    agent: step.agent.clone(),
                    status,
                    summary: step.note.clone(),
                    ..TaskItem::default()
                },
            );
        }
        if !plan.workflow.is_empty() {
            self.workflow = plan.workflow.clone();
        }
    }

    fn counts(&self) -> (usize, usize, usize) {
        let mut done = 0;
        let mut failed = 0;
        let mut running = 0;
        for item in self.items.values() {
            match item.status.as_str() {
                "completed" => done += 1,
                "failed" => failed += 1,
                "in_progress" | "running" | "started" => running += 1,
                _ => {}
            }
        }
        (done, failed, running)
    }

    fn current(&self) -> Option<&TaskItem> {
        self.order.iter().find_map(|id| {
            self.items.get(id).filter(|item| {
                matches!(item.status.as_str(), "in_progress" | "running" | "started")
            })
        })
    }

    fn render(&self) -> String {
        if self.items.is_empty() {
            return "No tasks recorded.".to_string();
        }
        let (done, failed, running) = self.counts();
        let mut out = String::new();
        if !self.workflow.is_empty() {
            // A plan synced from disk carries no live status, so the board's
            // own counters decide; a finished run must not keep saying running.
            let status = match self.workflow_status.as_str() {
                "finished" | "cancelled" | "incomplete" => self.workflow_status.as_str(),
                _ if running > 0 => "running",
                _ if failed > 0 => "incomplete",
                _ if done == self.items.len() && done > 0 => "finished",
                _ => "pending",
            };
            out.push_str(&format!("Workflow: {} ({status})", self.workflow));
            out.push('\n');
        }
        if let Some(agents) = self.agents_line() {
            out.push_str(&agents);
            out.push('\n');
        }
        for id in &self.order {
            let Some(item) = self.items.get(id) else {
                continue;
            };
            let mark = match item.status.as_str() {
                "completed" => "✓",
                "failed" => "✗",
                "in_progress" | "running" | "started" => "●",
                "blocked" => "⊘",
                "cancelled" | "skipped" => "–",
                _ => "○",
            };
            out.push_str(&format!(
                "  {mark} {:<12} {:<11} {}",
                id, item.agent, item.title
            ));
            if !item.integration.is_empty() {
                out.push_str(&format!(" [integration: {}]", item.integration));
            }
            if item.turns > 0
                && matches!(item.status.as_str(), "in_progress" | "running" | "started")
            {
                out.push_str(&format!(
                    " · {}t {}c {}tok {}s",
                    item.turns,
                    item.tool_calls,
                    item.tokens,
                    item.elapsed_ms / 1000
                ));
            }
            if !item.summary.is_empty() {
                out.push_str(&format!(
                    " — {}",
                    truncate_chars(&one_line(&item.summary), 100)
                ));
            }
            out.push('\n');
        }
        out.push_str(&format!("{done} completed"));
        if failed > 0 {
            out.push_str(&format!(", {failed} failed"));
        }
        out
    }
}

#[derive(Clone)]
struct SearchState {
    query: String,
    hits: Vec<SearchHit>,
    index: usize,
    truncated: bool,
    saved_follow: bool,
    saved_top: usize,
    revision: u64,
    width: usize,
}

impl Ui {
    fn new() -> Ui {
        Ui {
            transcript: Rc::new(RefCell::new(Transcript::new())),
            dirty: Rc::new(Cell::new(false)),
            running: Rc::new(Cell::new(false)),
            spinner: Rc::new(Cell::new(0)),
            approval: Rc::new(RefCell::new(None)),
            queued: Rc::new(RefCell::new(None)),
            activity: Rc::new(RefCell::new(None)),
            tasks: Rc::new(RefCell::new(TaskBoard::default())),
            last_status: Rc::new(RefCell::new(String::new())),
            tokens: Rc::new(RefCell::new((usize::MAX, 0))),
            tokens_at: Rc::new(Cell::new(Instant::now() - STATUS_REFRESH * 2)),
            replay_at: Rc::new(Cell::new(None)),
            pump_scheduled: Rc::new(Cell::new(false)),
            last_spinner: Rc::new(Cell::new(Instant::now())),
            pending: Rc::new(Cell::new(0)),
            pending_until: Rc::new(Cell::new(None)),
            cancel_at: Rc::new(Cell::new(None)),
            discard: Rc::new(Cell::new(false)),
            search: Rc::new(RefCell::new(None)),
            scroll_follow: Rc::new(Cell::new(true)),
            scroll_top: Rc::new(Cell::new(0)),
            scroll_total: Rc::new(Cell::new(0)),
            rows_cache: Rc::new(RefCell::new(None)),
            mode: Rc::new(RefCell::new(None)),
            strategy: Rc::new(RefCell::new(None)),
        }
    }

    /// Record the mode the agent reported for this turn.
    fn set_mode(&self, mode: &str) {
        let mut current = self.mode.borrow_mut();
        if current.as_deref() != Some(mode) {
            *current = Some(mode.to_string());
            drop(current);
            self.dirty.set(true);
        }
    }

    fn mode(&self) -> Option<String> {
        self.mode.borrow().clone()
    }

    fn set_strategy(&self, strategy: &str) {
        let mut current = self.strategy.borrow_mut();
        if current.as_deref() != Some(strategy) {
            *current = Some(strategy.to_string());
            drop(current);
            self.dirty.set(true);
        }
    }

    fn strategy(&self) -> Option<String> {
        self.strategy.borrow().clone()
    }

    fn push(&self, entry: Entry) {
        self.transcript.borrow_mut().push(entry);
        self.dirty.set(true);
    }

    fn info(&self, text: impl Into<String>) {
        self.push(Entry::new(EntryKind::Info, "", text));
    }

    fn error(&self, text: impl Into<String>) {
        self.push(Entry::new(EntryKind::Error, "", text));
    }

    fn notice(&self, text: impl Into<String>) {
        self.push(Entry::new(EntryKind::Notice, "", text));
    }

    /// Takes the queued prompt without holding its borrow across the caller's
    /// repaint, which reads the queue to show the `queued` marker.
    fn take_queued(&self) -> Option<String> {
        self.queued.borrow_mut().take()
    }

    /// Takes the active search so the caller can update it without holding
    /// the borrow across transcript measurement or a repaint.
    fn take_search(&self) -> Option<SearchState> {
        self.search.borrow_mut().take()
    }

    /// Queues one prompt for the next turn. A second prompt is refused so the
    /// first one is not silently replaced.
    fn queue_prompt(&self, text: String) -> bool {
        let mut queued = self.queued.borrow_mut();
        if queued.is_some() {
            return false;
        }
        *queued = Some(text);
        true
    }

    fn set_activity(&self, activity: Option<String>) {
        *self.activity.borrow_mut() = activity;
        self.dirty.set(true);
    }

    /// Rebuilds the transcript at the next pump, after clearing the scrollback.
    fn request_replay(&self) {
        self.replay_at.set(Some(Instant::now()));
        self.dirty.set(true);
    }

    fn defer_replay(&self, at: Instant) {
        self.replay_at.set(Some(at));
        self.dirty.set(true);
    }

    /// Clears the view. A running turn is cancelled by the caller; its late
    /// events are dropped until its completion arrives.
    fn begin_clear(&self) -> bool {
        let running = self.running.get();
        if running {
            self.discard.set(true);
        }
        self.transcript.borrow_mut().clear();
        self.tasks.borrow_mut().clear();
        *self.search.borrow_mut() = None;
        self.reset_scroll();
        self.dirty.set(true);
        running
    }

    fn reset_scroll(&self) {
        self.scroll_follow.set(true);
        self.scroll_top.set(0);
        self.scroll_total.set(0);
        *self.rows_cache.borrow_mut() = None;
    }

    fn accepts_events(&self) -> bool {
        !self.discard.get()
    }

    /// Ends a cancelled turn whose events were discarded.
    fn finish_discard(&self) {
        self.discard.set(false);
        self.running.set(false);
        self.set_activity(None);
        self.transcript.borrow_mut().finalize_stream();
    }

    fn begin_background(&self) {
        self.pending.set(self.pending.get() + 1);
        self.pending_until
            .set(Some(Instant::now() + BACKGROUND_GRACE));
    }

    fn end_background(&self) {
        let pending = self.pending.get().saturating_sub(1);
        self.pending.set(pending);
        if pending == 0 {
            self.pending_until.set(None);
        }
    }

    fn wants_pump(&self) -> bool {
        if self.running.get()
            || self.dirty.get()
            || self.replay_at.get().is_some()
            || self.approval.borrow().is_some()
            || self.queued.borrow().is_some()
        {
            return true;
        }
        match (self.pending.get(), self.pending_until.get()) {
            (0, _) => false,
            (_, Some(until)) => Instant::now() < until,
            (_, None) => false,
        }
    }
}

type SharedSession = Rc<RefCell<Arc<Session>>>;
type PendingApproval = (ApprovalRequest, mpsc::Sender<bool>);

enum UiMsg {
    Event(AgentEvent),
    Done(Box<Result<harmus_core::agent::TurnOutcome, String>>),
    PlanDone(Result<Plan, String>),
    Verification {
        report: VerificationReport,
        evidence: Option<harmus_core::evidence::VerificationEvidence>,
    },
    Compacted(Result<Option<harmus_core::compact::CompactionOutcome>, String>),
    Review(Result<harmus_core::review::ReviewReport, String>),
    Workflow(Result<Box<harmus_core::orchestrator::OrchestrationReport>, String>),
    Approval(ApprovalRequest, mpsc::Sender<bool>),
    Entries(Vec<Entry>),
    Notice(String),
    Resumed(Box<Result<Arc<Session>, String>>),
    /// Result of an explicit `/update` check.
    UpdateCheck(Box<updater::UpdateStatus>),
    /// Result of the startup update check; shown as a single line.
    UpdateNotice(Box<updater::UpdateStatus>),
    /// Progress line from a running update.
    Progress(String),
}

#[derive(Clone)]
struct AppState {
    ui: Ui,
    session: SharedSession,
    config: Config,
    tx: mpsc::Sender<UiMsg>,
    rx: Rc<RefCell<mpsc::Receiver<UiMsg>>>,
    footer: SplitFooter,
    scrollback: Scrollback,
    status: Text,
    detail: Text,
    prompt: Textarea,
    /// Prompt content rows currently applied to the footer layout.
    prompt_rows: Cell<u16>,
    history: Rc<RefCell<History>>,
    theme: Theme,
}

/// Human-readable diagnosis for terminal failures we have seen in practice.
/// The native session reports EIO (5) when its PTY or controlling terminal is
/// gone, ENOTTY (25) when a stream is not a terminal, and `OutputFailed` when
/// the terminal disappears while the UI is running.
fn terminal_failure_hint(error: &opentui::Error) -> Option<&'static str> {
    match error {
        opentui::Error::Io(io) => match io.raw_os_error() {
            Some(5) => Some(
                "the terminal reported EIO (os error 5). The terminal was closed, or the process that owned it exited while the TUI was starting. Start harmus-tui from an interactive shell; over SSH, allocate a PTY with `ssh -t`.",
            ),
            Some(25) => Some(
                "stdin and stdout must both be an interactive terminal (TTY). Run `harmus tui` directly from a terminal, not through a pipe or a daemon.",
            ),
            _ => None,
        },
        opentui::Error::Native { operation, .. } if operation.contains("drain_stdout") => Some(
            "the terminal closed while Harmus was running, so output could not be written. The session is saved; resume it with `harmus tui --continue`.",
        ),
        _ => None,
    }
}

fn stage<T>(name: &str, result: opentui::Result<T>) -> opentui::Result<T> {
    result.map_err(|error| {
        use std::io::Write;
        // stderr may be the hung-up terminal, so report without eprintln!'s panic.
        let _ = writeln!(std::io::stderr(), "harmus-tui: {name}: {error}");
        error
    })
}

/// Reject environments where a full-screen TUI cannot work before the native
/// terminal session is created. This produces an actionable message instead of
/// an ENOTTY/EIO failure from deep inside the renderer.
fn check_terminal() -> Result<(), String> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err(
            "stdin and stdout must both be an interactive terminal (TTY). Run `harmus tui` from an interactive shell, not through a pipe; over SSH, allocate a PTY with `ssh -t`."
                .into(),
        );
    }
    if std::env::var("TERM").is_ok_and(|term| term == "dumb") {
        return Err(
            "TERM=dumb cannot address the screen. Set TERM=xterm-256color (or another full-screen terminal type) and retry."
                .into(),
        );
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "harmus-tui: {error}");
        if let Some(hint) = terminal_failure_hint(&error) {
            let _ = writeln!(std::io::stderr(), "harmus-tui: {hint}");
        }
        std::process::exit(1);
    }
}

fn run() -> opentui::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut model: Option<String> = None;
    let mut cwd: Option<String> = None;
    let mut resume: Option<String> = None;
    let mut continue_last = false;
    let mut initial: Option<String> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model" | "-m" => model = args.next(),
            "--cwd" => cwd = args.next(),
            "--resume" | "-r" => resume = args.next(),
            "--continue" | "-c" => continue_last = true,
            "--help" | "-h" => {
                println!(
                    "harmus-tui [--model provider/model] [--cwd dir] [--resume id | --continue] [initial prompt]"
                );
                return Ok(());
            }
            "version" | "--version" | "-V" => {
                println!("harmus-tui {}", harmus_core::VERSION);
                return Ok(());
            }
            _ => initial = Some(arg),
        }
    }
    if let Err(message) = check_terminal() {
        eprintln!("harmus-tui: {message}");
        std::process::exit(2);
    }
    let cwd = cwd
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    let cwd = harmus_core::util::absolute(&cwd);
    let config = Config::load(&cwd);

    if continue_last && resume.is_none() {
        resume = session::list_sessions(&config.project_root)
            .first()
            .map(|s| s.id.clone());
    }

    let resumed = resume
        .as_deref()
        .and_then(|id| session::find_session(&config.project_root, id));
    let session = if let Some(summary) = resumed.as_ref() {
        let context_files = load_context_files(&cwd);
        let ignore_patterns = harmus_core::ignore::harmusignore_patterns(&config.project_root);
        let system_prompt = build_system_prompt(&cwd, &context_files, &[], &ignore_patterns);
        match Session::resume(
            &summary.path,
            cwd.clone(),
            config.project_root.clone(),
            context_files,
            system_prompt,
            model.clone(),
        ) {
            Ok(session) => Arc::new(session),
            Err(e) => {
                eprintln!("harmus-tui: cannot resume {}: {e}", summary.id);
                std::process::exit(1);
            }
        }
    } else {
        let resolved = match config.resolve_model(model.as_deref()) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("harmus-tui: cannot start: {e}");
                eprintln!(
                    "  pick a model:  harmus models            (then: harmus-tui --model <id>)"
                );
                eprintln!(
                    "  or set a key:  export ANTHROPIC_API_KEY=... / OPENAI_API_KEY=... etc."
                );
                std::process::exit(1);
            }
        };
        let context_files = load_context_files(&cwd);
        let ignore_patterns = harmus_core::ignore::harmusignore_patterns(&config.project_root);
        let system_prompt = build_system_prompt(&cwd, &context_files, &[], &ignore_patterns);
        Arc::new(Session::new(
            cwd.clone(),
            config.project_root.clone(),
            resolved.id(),
            context_files,
            system_prompt,
        ))
    };
    if let Ok(resolved) = config.resolve_model(Some(&session.model_id())) {
        session.set_context_window(config.context_window_for(&resolved));
    }
    session.set_pre_dirty(harmus_core::git::dirty_paths(&config.project_root));

    let session: SharedSession = Rc::new(RefCell::new(session));

    pin_footer_to_bottom();

    let mut options = AppOptions {
        exit_on_ctrl_c: false,
        ..AppOptions::default()
    };
    options.host.split_footer = Some(FOOTER_HEIGHT);
    options.host.terminal.mouse = MouseTracking::Buttons;
    let app = stage("cannot initialize the terminal", App::new(options))?;
    let theme = app.theme();
    let footer = SplitFooter::of(app.session()).expect("the app runs in a split footer");
    let scrollback = stage("cannot initialize the scrollback", Scrollback::new(&app))?;

    let status = Text::new(&app, "").fg(theme.muted);
    let detail = Text::new(&app, "").fg(theme.muted);
    let prompt = Textarea::new(&app)
        .placeholder("Ask Harmus…")
        .height(3)
        .bind("enter", EditorAction::Submit)
        .bind("shift+enter", EditorAction::Newline)
        .bind("ctrl+j", EditorAction::Newline);
    app.root()
        .padding_x(1)
        .child(
            &View::new(&app)
                .border(BorderStyle::Rounded)
                .border_color(theme.accent)
                .child(&prompt),
        )
        .child(&status)
        .child(&detail);

    let (tx, rx) = mpsc::channel::<UiMsg>();
    let ui = Ui::new();
    let state = AppState {
        ui: ui.clone(),
        session: session.clone(),
        config: config.clone(),
        tx: tx.clone(),
        rx: Rc::new(RefCell::new(rx)),
        footer: footer.clone(),
        scrollback: scrollback.clone(),
        status: status.clone(),
        detail: detail.clone(),
        prompt: prompt.clone(),
        prompt_rows: Cell::new(0),
        history: Rc::new(RefCell::new(History::default())),
        theme,
    };

    // Banner and any resumed transcript. Only the banner is marked as the
    // header, so a later /resume replaces the conversation without leaving
    // the previous session list behind.
    {
        let session = session.borrow().clone();
        ui.info(format!(
            "Harmus v{} · {}",
            harmus_core::VERSION,
            session.model_id()
        ));
        ui.info(format!(
            "{} · {}",
            cwd.display(),
            plural(session.context_files.len(), "context file")
        ));
        ui.transcript.borrow_mut().mark_header();
        if resumed.is_some() {
            ui.transcript
                .borrow_mut()
                .load(transcript_entries(&session));
            ui.info(format!(
                "resumed session {} — {}",
                session.id,
                plural(session.message_count(), "message")
            ));
        }
    }
    apply_layout(&state);
    update_status(&state, Instant::now(), true);
    let banner_rows = state
        .ui
        .transcript
        .borrow_mut()
        .flush(content_width(&state));
    state.ui.scroll_total.set(banner_rows.len());
    stage(
        "cannot write the transcript",
        write_rows(&state, banner_rows),
    )?;
    state.ui.dirty.set(false);

    // Optional startup check: one cached release lookup in the background, so
    // the event loop is never blocked and nothing is installed without consent.
    if updater::check_due(&state.config.updates) {
        state.ui.begin_background();
        spawn_update_check(state.tx.clone(), state.config.clone(), false, true);
        schedule(&app, &state);
    }

    {
        let st = state.clone();
        prompt.clone().on_change(move |cx, _text| {
            apply_layout(&st);
            schedule(cx.app(), &st);
        });
    }

    // Submit handler.
    {
        let st = state.clone();
        prompt.clone().on_submit(move |cx, value| {
            let line = value.trim().to_owned();
            if line.is_empty() {
                return;
            }
            let pending = st.ui.approval.borrow_mut().take();
            if let Some((request, reply)) = pending {
                let answer = line
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_lowercase();
                let approved = match answer.as_str() {
                    "y" | "yes" => Some(true),
                    "n" | "no" => Some(false),
                    _ => None,
                };
                if let Some(approved) = approved {
                    let _ = reply.send(approved);
                    set_prompt(&st, "");
                    st.ui.notice(format!(
                        "{}: {}",
                        if approved { "approved" } else { "denied" },
                        one_line(&request.command)
                    ));
                    st.ui.set_activity(None);
                    refresh_detail(&st);
                    schedule(cx.app(), &st);
                    return;
                } else if line.starts_with('/') {
                    // Commands stay available during approval; /clear can
                    // cancel the turn and the rest leave the request pending.
                    *st.ui.approval.borrow_mut() = Some((request, reply));
                } else {
                    // Keep the approval pending and treat this as the next
                    // prompt, not as a silent denial.
                    *st.ui.approval.borrow_mut() = Some((request, reply));
                    if !st.ui.queue_prompt(line.clone()) {
                        st.ui
                            .notice("a message is already queued — wait or press Esc");
                        refresh_detail(&st);
                        schedule(cx.app(), &st);
                        return;
                    }
                    st.history.borrow_mut().push(&line);
                    st.history.borrow_mut().reset();
                    set_prompt(&st, "");
                    refresh_detail(&st);
                    schedule(cx.app(), &st);
                    return;
                }
            }
            if line.starts_with('/') {
                set_prompt(&st, "");
                st.history.borrow_mut().push(&line);
                st.history.borrow_mut().reset();
                // A command reports in the transcript. Reveal its output and
                // leave find mode, except for /find itself.
                if line.split_whitespace().next() != Some("/find") {
                    *st.ui.search.borrow_mut() = None;
                    if !st.ui.scroll_follow.get() {
                        st.ui.scroll_follow.set(true);
                        st.ui.request_replay();
                    }
                }
                handle_command(cx, &st, line);
                refresh_detail(&st);
                schedule(cx.app(), &st);
                return;
            }
            if st.ui.running.get() {
                // Keep the text instead of discarding it: it runs when the
                // current turn finishes.
                if !st.ui.queue_prompt(line.clone()) {
                    st.ui
                        .notice("a message is already queued — wait or press Esc");
                    refresh_detail(&st);
                    schedule(cx.app(), &st);
                    return;
                }
                st.history.borrow_mut().push(&line);
                st.history.borrow_mut().reset();
                set_prompt(&st, "");
                refresh_detail(&st);
                schedule(cx.app(), &st);
                return;
            }
            set_prompt(&st, "");
            st.history.borrow_mut().push(&line);
            st.history.borrow_mut().reset();
            start_turn(cx.app(), &st, line);
        });
    }

    // Keys.
    {
        let st = state.clone();
        app.on_key_capture(move |cx, key| {
            if key.matches("escape") || key.matches("ctrl+c") {
                if key.kind == KeyEventKind::Repeat {
                    cx.stop_propagation();
                    return;
                }
                let now = Instant::now();
                let may_clear_draft = key.matches("escape");
                if st.ui.running.get() {
                    if let Some((_, reply)) = st.ui.approval.borrow_mut().take() {
                        let _ = reply.send(false);
                    }
                    let already = st.session.borrow().cancel.swap(true, Ordering::Relaxed);
                    let recent = st
                        .ui
                        .cancel_at
                        .get()
                        .map(|at| now.duration_since(at) < CANCEL_REPEAT)
                        .unwrap_or(false);
                    st.ui.cancel_at.set(Some(now));
                    if already && !recent {
                        check(cx, st.footer.leave());
                        stop_connect_server();
                        cx.quit();
                    } else {
                        st.ui.set_activity(Some("cancelling".into()));
                        update_status(&st, now, true);
                        schedule(cx.app(), &st);
                    }
                } else if st
                    .ui
                    .cancel_at
                    .get()
                    .map(|at| now.duration_since(at) < CANCEL_GRACE)
                    .unwrap_or(false)
                {
                    // The turn ended while Esc was in flight; do not quit on it.
                    st.ui.cancel_at.set(None);
                } else if may_clear_draft
                    && st.prompt.text().trim().is_empty()
                    && st.ui.search.borrow().is_some()
                {
                    clear_search(&st);
                    schedule(cx.app(), &st);
                } else if may_clear_draft && !st.prompt.text().trim().is_empty() {
                    set_prompt(&st, "");
                    st.history.borrow_mut().reset();
                    refresh_detail(&st);
                    schedule(cx.app(), &st);
                } else {
                    check(cx, st.footer.leave());
                    cx.quit();
                }
                cx.stop_propagation();
            } else if key.matches("pageup") {
                scroll_page(&st, false);
                schedule(cx.app(), &st);
                cx.stop_propagation();
            } else if key.matches("pagedown") {
                scroll_page(&st, true);
                schedule(cx.app(), &st);
                cx.stop_propagation();
            } else if st.prompt.text().trim().is_empty()
                && (key.matches("home") || key.matches("ctrl+home"))
            {
                scroll_home(&st);
                schedule(cx.app(), &st);
                cx.stop_propagation();
            } else if st.prompt.text().trim().is_empty()
                && (key.matches("end") || key.matches("ctrl+end"))
            {
                scroll_end(&st);
                schedule(cx.app(), &st);
                cx.stop_propagation();
            } else if key.matches("ctrl+l") {
                st.ui.request_replay();
                schedule(cx.app(), &st);
                cx.stop_propagation();
            } else if key.matches("ctrl+o") {
                st.ui.transcript.borrow_mut().toggle_expand();
                refresh_search(&st);
                if st.ui.search.borrow().is_some() {
                    show_search_hit(&st);
                }
                st.ui.request_replay();
                refresh_detail(&st);
                schedule(cx.app(), &st);
                cx.stop_propagation();
            } else if key.matches("ctrl+p") {
                let previous = st.history.borrow_mut().previous(&st.prompt.text());
                if let Some(text) = previous {
                    set_prompt(&st, &text);
                }
                refresh_detail(&st);
                schedule(cx.app(), &st);
                cx.stop_propagation();
            } else if key.matches("ctrl+n") {
                let next = st.history.borrow_mut().next();
                if let Some(text) = next {
                    set_prompt(&st, &text);
                }
                refresh_detail(&st);
                schedule(cx.app(), &st);
                cx.stop_propagation();
            } else if key.matches("ctrl+g") {
                st.ui.begin_background();
                spawn_git(st.tx.clone(), st.session.borrow().cwd.clone());
                schedule(cx.app(), &st);
                cx.stop_propagation();
            }
        });
    }

    // Resizing rebuilds the transcript once the user stops dragging.
    {
        let st = state.clone();
        app.on_resize(move |cx, _width, _height| {
            apply_layout(&st);
            refresh_search(&st);
            if st.ui.search.borrow().is_some() {
                show_search_hit(&st);
            }
            st.ui.defer_replay(Instant::now() + REPLAY_DEBOUNCE);
            schedule(cx.app(), &st);
        });
    }

    // The wheel scrolls the transcript when the pointer is above the footer.
    {
        let st = state.clone();
        app.on_mouse(move |cx, event| {
            let delta = match event.kind {
                MouseEventKind::ScrollUp => -3,
                MouseEventKind::ScrollDown => 3,
                _ => return,
            };
            let (_, height) = st.footer.terminal_size();
            let top = height.saturating_sub(st.footer.footer_height());
            if event.y >= top {
                return;
            }
            scroll_lines(&st, delta);
            schedule(cx.app(), &st);
        });
    }

    prompt.focus();

    if let Some(text) = initial {
        start_turn(&app, &state, text);
    }

    let result = app.run();
    if result.is_ok() {
        // Leave the shell prompt below the transcript, as OpenTUI's split mode expects.
        println!();
    }
    result
}

fn start_turn(app: &App, st: &AppState, text: String) {
    st.session.borrow().cancel.store(false, Ordering::Relaxed);
    st.ui.discard.set(false);
    *st.ui.search.borrow_mut() = None;
    let scrolled = !st.ui.scroll_follow.get();
    st.ui.push(Entry::new(EntryKind::User, "", text.clone()));
    if scrolled {
        st.ui.reset_scroll();
        st.ui.request_replay();
    }
    st.ui.running.set(true);
    st.ui.set_activity(None);
    st.ui.cancel_at.set(None);
    st.ui.last_spinner.set(Instant::now());
    refresh_detail(st);
    spawn_turn(
        st.tx.clone(),
        st.session.borrow().clone(),
        turn_config(st),
        text,
    );
    schedule(app, st);
}

/// Configuration for the next turn, with the mode the user selected.
fn turn_config(st: &AppState) -> Config {
    let mut config = st.config.clone();
    if let Some(mode) = st.ui.mode() {
        config.mode = Some(mode);
    }
    config
}

fn schedule(app: &App, st: &AppState) {
    if st.ui.pump_scheduled.replace(true) {
        return;
    }
    let st = st.clone();
    app.set_timeout(PUMP_INTERVAL, move |cx| {
        st.ui.pump_scheduled.set(false);
        pump(cx, &st);
        if st.ui.wants_pump() {
            schedule(cx.app(), &st);
        }
    });
}

fn pump(cx: &mut Cx<'_>, st: &AppState) {
    let mut changed = false;
    let mut completed = false;
    while let Ok(message) = st.rx.borrow().try_recv() {
        changed = true;
        match message {
            UiMsg::Event(event) => {
                if st.ui.accepts_events() {
                    apply_event(st, event);
                }
            }
            UiMsg::Done(result) => completed = handle_done(st, *result),
            UiMsg::PlanDone(result) => {
                if st.ui.discard.get() {
                    st.ui.finish_discard();
                    continue;
                }
                st.ui.running.set(false);
                st.ui.set_activity(None);
                match result {
                    Ok(plan) => st.ui.push(Entry::new(EntryKind::Plan, "", plan.render())),
                    Err(e) => st.ui.error(format!("planning failed: {e}")),
                }
            }
            UiMsg::Verification { report, evidence } => {
                if st.ui.discard.get() {
                    st.ui.finish_discard();
                    continue;
                }
                st.ui.running.set(false);
                st.ui.set_activity(None);
                let body = match &evidence {
                    Some(evidence) => evidence.render(),
                    None => report.render(),
                };
                st.ui.push(Entry::new(
                    EntryKind::Verification { ok: report.ok },
                    "",
                    cap_lines(body, 240, "verification output truncated"),
                ));
                if let Some(evidence) = evidence {
                    if evidence.unverified() {
                        st.ui
                            .notice("verification ran no checks; the change is unverified");
                    } else if evidence.ok {
                        st.ui.info(format!(
                            "verification passed · {} check(s) · {}",
                            evidence.checks.len(),
                            evidence.summary_line()
                        ));
                    } else {
                        st.ui
                            .error(format!("verification failed · {}", evidence.summary_line()));
                    }
                }
            }
            UiMsg::Review(Ok(report)) => {
                if st.ui.discard.get() {
                    st.ui.finish_discard();
                    continue;
                }
                st.ui.running.set(false);
                st.ui.set_activity(None);
                st.ui.push(Entry::new(
                    EntryKind::Review,
                    "",
                    cap_lines(report.render(), 300, "review truncated"),
                ));
            }
            UiMsg::Review(Err(e)) => {
                if st.ui.discard.get() {
                    st.ui.finish_discard();
                    continue;
                }
                st.ui.running.set(false);
                st.ui.set_activity(None);
                st.ui.error(format!("review failed: {e}"));
            }
            UiMsg::Workflow(Ok(report)) => {
                if st.ui.discard.get() {
                    st.ui.finish_discard();
                    continue;
                }
                st.ui.running.set(false);
                st.ui.set_activity(None);
                if let Some(plan) = st.session.borrow().plan() {
                    st.ui.tasks.borrow_mut().sync_plan(&plan);
                }
                st.ui.push(Entry::new(
                    EntryKind::Plan,
                    "",
                    cap_lines(report.render(), 300, "workflow report truncated"),
                ));
            }
            UiMsg::Workflow(Err(e)) => {
                if st.ui.discard.get() {
                    st.ui.finish_discard();
                    continue;
                }
                st.ui.running.set(false);
                st.ui.set_activity(None);
                st.ui.error(format!("workflow failed: {e}"));
            }
            UiMsg::Compacted(Ok(Some(outcome))) => {
                if st.ui.discard.get() {
                    st.ui.finish_discard();
                    continue;
                }
                st.ui.running.set(false);
                st.ui.set_activity(None);
                st.ui.notice(format!(
                    "compacted {} message(s), kept {} ({} → {} tokens)",
                    outcome.removed, outcome.kept, outcome.before_tokens, outcome.after_tokens
                ));
            }
            UiMsg::Compacted(Ok(None)) => {
                if st.ui.discard.get() {
                    st.ui.finish_discard();
                    continue;
                }
                st.ui.running.set(false);
                st.ui.set_activity(None);
                st.ui.info("nothing to compact");
            }
            UiMsg::Compacted(Err(e)) => {
                if st.ui.discard.get() {
                    st.ui.finish_discard();
                    continue;
                }
                st.ui.running.set(false);
                st.ui.set_activity(None);
                st.ui.error(format!("compaction failed: {e}"));
            }
            UiMsg::Approval(request, reply) => {
                if !st.ui.accepts_events() {
                    let _ = reply.send(false);
                    continue;
                }
                // The model's turn ended at the tool call, so the approval
                // notice can end the message instead of waiting behind it.
                st.ui.transcript.borrow_mut().finalize_stream();
                st.ui.push(Entry::new(
                    EntryKind::Notice,
                    "",
                    format!(
                        "approval needed ({}): {}",
                        request.detail,
                        one_line(&request.command)
                    ),
                ));
                *st.ui.approval.borrow_mut() = Some((request, reply));
                st.ui.set_activity(Some("awaiting approval".into()));
                refresh_detail(st);
            }
            UiMsg::UpdateCheck(status) => {
                st.ui.end_background();
                st.ui.set_activity(None);
                let actionable = matches!(
                    status.action,
                    updater::Action::SelfManaged | updater::Action::PackageManager { .. }
                );
                st.ui.push(Entry::new(EntryKind::Info, "", status.render()));
                if actionable {
                    st.ui.info(
                        "run /update yes to install it — nothing changes until then".to_string(),
                    );
                }
            }
            UiMsg::UpdateNotice(status) => {
                st.ui.end_background();
                st.ui.set_activity(None);
                if let Some(notice) = status.notice() {
                    if st.config.updates.notify {
                        st.ui.info(notice);
                    }
                }
            }
            UiMsg::Progress(step) => {
                st.ui.set_activity(Some(step));
            }
            UiMsg::Entries(entries) => {
                st.ui.end_background();
                for entry in entries {
                    st.ui.push(entry);
                }
            }
            UiMsg::Notice(text) => {
                st.ui.end_background();
                st.ui.notice(text);
            }
            UiMsg::Resumed(result) => {
                st.ui.end_background();
                handle_resumed(cx.app(), st, *result);
            }
        }
    }

    if completed {
        let queued = st.ui.take_queued();
        if let Some(text) = queued {
            start_turn(cx.app(), st, text);
            changed = true;
        }
    }

    let now = Instant::now();
    if let Some(at) = st.ui.replay_at.get() {
        if now >= at {
            st.ui.replay_at.set(None);
            if let Err(error) = replay(st) {
                cx.fail(error);
                return;
            }
            changed = true;
        }
    }

    let width = content_width(st);
    if st.ui.scroll_follow.get() {
        let rows = st.ui.transcript.borrow_mut().flush(width);
        if !rows.is_empty() {
            if let Err(error) = write_rows(st, rows) {
                cx.fail(error);
                return;
            }
            changed = true;
        }
    } else if changed && st.ui.running.get() {
        // Keep the row count current while the user reads scrollback, without
        // replaying the transcript or moving the viewport.
        let rows = st.ui.transcript.borrow_mut().flush(width);
        if !rows.is_empty() {
            st.ui
                .scroll_total
                .set(st.ui.scroll_total.get().saturating_add(rows.len()));
            refresh_detail(st);
        }
    }
    st.ui.dirty.set(false);

    if changed && !st.ui.scroll_follow.get() && !st.ui.running.get() {
        // The turn ended while the view was scrolled: refresh the row count
        // without moving the viewport.
        let total = ensure_rows(st, content_width(st)).len();
        st.ui.scroll_total.set(total);
        refresh_search(st);
        refresh_detail(st);
    }

    if st.ui.pending.get() > 0 && st.ui.pending_until.get().is_some_and(|until| now >= until) {
        // A worker never reported back; stop waiting for it.
        st.ui.pending.set(0);
        st.ui.pending_until.set(None);
    }

    let running = st.ui.running.get();
    let spinner_due = running && now.duration_since(st.ui.last_spinner.get()) >= SPINNER_INTERVAL;
    if spinner_due {
        st.ui.spinner.set(st.ui.spinner.get().wrapping_add(1));
        st.ui.last_spinner.set(now);
    }
    if changed || spinner_due || now.duration_since(st.ui.tokens_at.get()) >= STATUS_REFRESH {
        update_status(st, now, changed);
    }
}

fn handle_done(st: &AppState, result: Result<harmus_core::agent::TurnOutcome, String>) -> bool {
    if st.ui.discard.get() {
        st.ui.finish_discard();
        if let Some(text) = st.ui.take_queued() {
            restore_queued(st, text);
        }
        refresh_detail(st);
        st.ui.dirty.set(true);
        return false;
    }
    st.ui.running.set(false);
    st.ui.set_activity(None);
    st.ui.transcript.borrow_mut().finalize_stream();
    let completed = match result {
        Ok(outcome) => {
            let usage = outcome.usage;
            let tools = if outcome.tool_calls > 0 {
                format!(" · {}", plural(outcome.tool_calls as usize, "tool"))
            } else {
                String::new()
            };
            st.ui.info(format!(
                "done · {}{} · {} in / {} out",
                plural(outcome.turns as usize, "turn"),
                tools,
                usage.input_tokens,
                usage.output_tokens
            ));
            match outcome.verified {
                Some(false) => st
                    .ui
                    .error("verification failed — the changes are not verified"),
                Some(true) => st.ui.info("verified"),
                None => {
                    if !outcome.changes.is_empty() {
                        st.ui.notice(format!(
                            "{} changed; unverified",
                            plural(outcome.changes.len(), "file")
                        ));
                    }
                }
            }
            if let Some(report) = &outcome.report {
                for issue in &report.remaining {
                    st.ui.notice(format!("remaining: {issue}"));
                }
            }
            if outcome.verified == Some(false)
                || outcome
                    .report
                    .as_ref()
                    .is_some_and(|report| !report.remaining.is_empty())
            {
                reveal_transcript(st);
            }
            true
        }
        Err(error) => {
            if error == "cancelled" {
                st.ui.cancel_at.set(None);
                st.ui.notice("cancelled");
            } else {
                st.ui.error(error);
                reveal_transcript(st);
            }
            false
        }
    };
    if !completed {
        // A queued prompt was not run; put it back so it is not lost.
        if let Some(text) = st.ui.take_queued() {
            restore_queued(st, text);
        }
    }
    refresh_detail(st);
    st.ui.dirty.set(true);
    completed
}

fn handle_resumed(app: &App, st: &AppState, result: Result<Arc<Session>, String>) {
    match result {
        Ok(resumed) => {
            *st.session.borrow_mut() = resumed.clone();
            *st.ui.search.borrow_mut() = None;
            let entries = transcript_entries(&resumed);
            st.ui.transcript.borrow_mut().load(entries);
            st.ui.reset_scroll();
            st.ui.info(format!(
                "resumed session {} — {}",
                resumed.id,
                resumed.model_id()
            ));
            st.ui.request_replay();
            st.ui.tokens.borrow_mut().0 = usize::MAX;
            refresh_detail(st);
            app.focus(&st.prompt);
        }
        Err(error) => st.ui.error(format!("resume failed: {error}")),
    }
}

fn apply_event(st: &AppState, event: AgentEvent) {
    match event {
        AgentEvent::TurnStart { .. } => {
            st.ui.transcript.borrow_mut().begin_assistant();
            st.ui.set_activity(None);
        }
        AgentEvent::TextDelta { text } => {
            st.ui.transcript.borrow_mut().append_text(&text);
        }
        AgentEvent::ToolStart { name, input } => {
            let preview = harmus_core::tools::input_preview(&name, &input);
            st.ui
                .transcript
                .borrow_mut()
                .push_tool_start(&name, truncate_chars(&preview, 100));
            st.ui
                .set_activity(Some(format!("{name} · {}", truncate_chars(&preview, 48))));
        }
        AgentEvent::ToolEnd {
            name,
            output,
            error,
            duration_ms,
        } => {
            st.ui
                .transcript
                .borrow_mut()
                .finish_tool_at(&name, output, error, duration_ms);
            st.ui.set_activity(None);
        }
        AgentEvent::Plan { plan } => {
            if let Some(plan) = Plan::from_json(&plan) {
                st.ui.tasks.borrow_mut().sync_plan(&plan);
                st.ui.push(Entry::new(EntryKind::Plan, "", plan.render()));
            }
        }
        AgentEvent::Compaction {
            removed,
            kept,
            before_tokens,
            after_tokens,
        } => {
            st.ui.notice(format!(
                "compacted {removed} message(s), kept {kept} ({before_tokens} → {after_tokens} tokens)"
            ));
        }
        AgentEvent::Verification {
            ok,
            skipped,
            summary,
        } => {
            if !skipped {
                st.ui
                    .push(Entry::new(EntryKind::Verification { ok }, "", summary));
            }
        }
        AgentEvent::Mode { mode, .. } => {
            st.ui.set_mode(&mode);
        }
        AgentEvent::Strategy {
            strategy,
            reason,
            escalated,
            ..
        } => {
            let prefix = if escalated {
                "strategy changed"
            } else {
                "strategy"
            };
            st.ui.set_strategy(&strategy);
            st.ui.notice(format!("{prefix}: {strategy} — {reason}"));
        }
        AgentEvent::Notice { text } => st.ui.notice(text),
        AgentEvent::Subagent {
            role,
            status,
            summary,
        } => st.ui.notice(format!("subagent {role} {status}: {summary}")),
        AgentEvent::Task {
            id,
            title,
            agent,
            status,
            summary,
        } => {
            st.ui
                .tasks
                .borrow_mut()
                .update(&id, &title, &agent, &status, &summary);
            match status.as_str() {
                "started" => {
                    let label = if agent.is_empty() {
                        title.clone()
                    } else {
                        format!("{agent} · {title}")
                    };
                    st.ui.set_activity(Some(truncate_chars(&label, 60)));
                }
                "conflict" => st.ui.error(format!("conflicting changes: {summary}")),
                "blocked" => st.ui.notice(format!("task {id} blocked: {summary}")),
                _ => {
                    st.ui.set_activity(None);
                    let detail = if summary.is_empty() {
                        String::new()
                    } else {
                        format!(" — {}", truncate_chars(&one_line(&summary), 160))
                    };
                    st.ui.notice(format!("task {id} {status}: {title}{detail}"));
                }
            }
        }
        AgentEvent::TaskProgress {
            id,
            agent,
            turns,
            tool_calls,
            tokens,
            elapsed_ms,
        } => {
            st.ui
                .tasks
                .borrow_mut()
                .progress(&id, &agent, turns, tool_calls, tokens, elapsed_ms);
        }
        AgentEvent::Artifact {
            task_id,
            kind,
            title,
        } => {
            st.ui
                .tasks
                .borrow_mut()
                .add_artifact(&task_id, &kind, &title);
            st.ui.notice(format!("artifact {task_id} {kind}: {title}"));
        }
        AgentEvent::Integration {
            task_id,
            status,
            summary,
        } => {
            st.ui.tasks.borrow_mut().set_integration(&task_id, &status);
            if status == "conflict" || status == "invalid" || status == "user_change" {
                st.ui.error(format!(
                    "integration {task_id} {status}: {}",
                    truncate_chars(&one_line(&summary), 160)
                ));
            } else {
                st.ui.notice(format!("integration {task_id}: {status}"));
            }
        }
        AgentEvent::Workflow {
            name,
            status,
            summary,
        } => {
            st.ui.tasks.borrow_mut().set_workflow(&name, &status);
            if status == "started" {
                st.ui.info(format!("workflow {name}: {summary}"));
            } else {
                st.ui.notice(format!("workflow {name} {status}: {summary}"));
            }
        }
        AgentEvent::Usage { .. } | AgentEvent::TurnEnd { .. } => {}
    }
    st.ui.dirty.set(true);
}

/// The `harmus connect` process started by `/connect`, killed when the TUI exits.
static CONNECT_SERVER: Mutex<Option<std::process::Child>> = Mutex::new(None);

fn connect_slot() -> std::sync::MutexGuard<'static, Option<std::process::Child>> {
    CONNECT_SERVER.lock().unwrap_or_else(|e| e.into_inner())
}

fn stop_connect_server() -> bool {
    connect_slot()
        .take()
        .map(|mut child| {
            let _ = child.kill();
            let _ = child.wait();
            true
        })
        .unwrap_or(false)
}

/// Start `harmus connect` for this session's directory and show the pairing
/// link. The CLI does the serving; the TUI only keeps its stdin open.
fn start_connect_server(cx: &mut Cx<'_>, st: &AppState) {
    if connect_slot().is_some() {
        st.ui
            .error("the connect server is already running; /connect stop stops it".to_string());
        return;
    }
    let cli = std::env::var("HARMUS_CLI").unwrap_or_else(|_| "harmus".to_string());
    let cwd = st.session.borrow().cwd.to_string_lossy().to_string();
    let mut child = match std::process::Command::new(&cli)
        .args(["connect", "--json", "--no-open", "--cwd", &cwd])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            st.ui.error(format!(
                "cannot start `{cli} connect`: {error} — is Harmus 1.1.2 or newer installed?"
            ));
            return;
        }
    };
    let Some(stdout) = child.stdout.take() else {
        st.ui
            .error("cannot read from the connect server".to_string());
        return;
    };
    if let Some(stderr) = child.stderr.take() {
        // Drain stderr so the child never blocks on a full pipe.
        std::thread::spawn(move || {
            use std::io::Read;
            let _ = std::io::BufReader::new(stderr).read_to_end(&mut Vec::new());
        });
    }
    *connect_slot() = Some(child);
    st.ui.info("starting the connect server …".to_string());
    let tx = st.tx.clone();
    std::thread::spawn(move || {
        use std::io::BufRead;
        let mut lines = std::io::BufReader::new(stdout).lines();
        let first = match lines.next() {
            Some(Ok(line)) => line,
            _ => String::new(),
        };
        let message = match serde_json::from_str::<serde_json::Value>(&first) {
            Ok(value) => format!(
                "paired with app.harmus.sh\n  open:  {}\n  local: {}\nAnyone with the link can use this Harmus until it stops (/connect stop).",
                value["appUrl"].as_str().unwrap_or("?"),
                value["localUrl"].as_str().unwrap_or("?")
            ),
            Err(_) => {
                "the connect server did not report a link; try `harmus connect` in a shell".to_string()
            }
        };
        let _ = tx.send(UiMsg::Notice(message));
        for line in lines {
            let _ = line;
        }
    });
    let _ = cx;
    schedule(cx.app(), st);
}

fn handle_command(cx: &mut Cx<'_>, st: &AppState, line: String) {
    let (cmd, rest) = line.split_once(' ').unwrap_or((line.as_str(), ""));
    match cmd {
        "/quit" | "/exit" => {
            check(cx, st.footer.leave());
            stop_connect_server();
            cx.quit();
        }
        "/help" => {
            for text in [
                "/model [id] — show or switch the model",
                "/mode [name] — show or switch the development mode",
                "/answer <question> — grounded answer with file:line citations",
                "/branch [name] — fork this session and continue on the branch",
                "/plan [goal] — show the plan, or produce one without changing files",
                "/tasks — show the task graph and agent assignments",
                "/pause · /continue — hold or continue task scheduling",
                "/cancel <task> — cancel one task without stopping the run",
                "/agents — list agent roles, models, and limits",
                "/workspaces — isolated workspaces and integration state",
                "/artifacts — what the agents reported for this session",
                "/workflow [list|show|run] — inspect or run an engineering workflow",
                "/verify — run the project's checks and record evidence",
                "/evidence — show the latest verification evidence",
                "/trace — structured timeline of this session's events",
                "/project — languages, tooling, index, memory, and session overview",
                "/update [yes|rollback] — check for, install, or revert a release",
                "/deliver — prepare a commit proposal (commits need CLI approval)",
                "/skills [task] — list skills and usage, or recommend one for a task",
                "/memory [diagnose] — inspect project memory or its quality checks",
                "/compact — compact the conversation now",
                "/context — list loaded markdown context files",
                "/status — session, model, context and token usage",
                "/sessions — recent sessions · /resume <id> to continue one",
                "/connect — pair this machine with app.harmus.sh · /connect stop",
                "/summary <text> — set a persistent task summary",
                "/git — working-tree summary",
                "/diff [path] — view changes made this session",
                "/review — review current changes without modifying files",
                "/checkpoint [restore] — list or restore agent-generated changes",
                "/expand — toggle collapsed tool output (Ctrl+O)",
                "/find <text> — search the conversation · /find next · /find prev",
                "/clear — clear the transcript view",
                "/quit — leave (Esc also works)",
                "keys: Enter send · Ctrl+J or Shift+Enter newline · Ctrl+P/N history · Ctrl+O expand",
                "Esc cancels a turn, clears a draft, or quits; typing keeps working during a turn",
            ] {
                st.ui.info(text.to_string());
            }
        }
        "/connect" => {
            let argument = rest.trim();
            match argument {
                "" => start_connect_server(cx, st),
                "stop" => {
                    if stop_connect_server() {
                        st.ui.info("connect server stopped; app.harmus.sh can no longer reach this machine".to_string());
                    } else {
                        st.ui.error("no connect server is running".to_string());
                    }
                }
                _ => st.ui.error("usage: /connect or /connect stop".to_string()),
            }
        }
        "/model" => {
            if rest.trim().is_empty() {
                st.ui
                    .info(format!("current model: {}", st.session.borrow().model_id()));
            } else if st.ui.running.get() {
                st.ui
                    .error("a turn is running — Esc cancels it before switching models");
            } else {
                let want = rest.trim();
                match st.config.resolve_model(Some(want)) {
                    Ok(resolved) => {
                        let current = st.session.borrow().clone();
                        current.set_model_id(&resolved.id());
                        current.set_context_window(st.config.context_window_for(&resolved));
                        st.ui.tokens.borrow_mut().0 = usize::MAX;
                        st.ui.info(format!("model switched to {}", resolved.id()));
                        update_status(st, Instant::now(), true);
                    }
                    Err(error) => st.ui.error(format!("model switch failed: {error}")),
                }
            }
        }
        "/mode" => {
            let want = rest.trim();
            if want.is_empty() {
                let current = st
                    .ui
                    .mode()
                    .or_else(|| st.config.mode.clone())
                    .unwrap_or_else(|| "coding".to_string());
                let mut lines = vec![format!("current mode: {current}")];
                for mode in harmus_core::mode::Mode::ALL {
                    lines.push(format!("  {:<10} {}", mode.as_str(), mode.description()));
                }
                lines.push("usage: /mode <name>".to_string());
                st.ui.info(lines.join("\n"));
            } else {
                match harmus_core::mode::Mode::parse(want) {
                    Some(mode) => {
                        st.ui.set_mode(mode.as_str());
                        st.ui.info(format!(
                            "mode set to {} — {}",
                            mode.as_str(),
                            mode.description()
                        ));
                        update_status(st, Instant::now(), true);
                    }
                    None => st.ui.error(format!(
                        "unknown mode `{want}`; valid modes: {}",
                        harmus_core::mode::Mode::ALL
                            .iter()
                            .map(|m| m.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                }
            }
        }
        "/answer" => {
            let question = rest.trim();
            if question.is_empty() {
                st.ui
                    .error("usage: /answer <question> — e.g. /answer where is auth implemented?");
            } else {
                // The scan is bounded (index + at most 4,000 file reads), so it
                // stays in the millisecond range and does not need a worker.
                let answer = harmus_core::answer::answer_located(
                    &st.config.project_root,
                    question,
                    st.config.index.max_files,
                );
                st.ui.info(answer.render());
            }
        }
        "/branch" => {
            let session = st.session.borrow().clone();
            let name = rest.trim();
            let name = (!name.is_empty()).then_some(name);
            match harmus_core::session::branch_session(&st.config.project_root, &session.id, name) {
                Ok(branch) => {
                    let id = branch.id.clone();
                    st.ui.info(format!(
                        "branched into {id}\ncontinue there with: harmus-tui --resume {id}"
                    ));
                }
                Err(error) => st.ui.error(format!("cannot branch: {error}")),
            }
        }
        "/pause" => {
            let session = st.session.borrow().clone();
            session.pause();
            st.ui.notice(
                "paused: running agents finish their turn, no new task starts until /continue",
            );
        }
        "/continue" => {
            let session = st.session.borrow().clone();
            session.unpause();
            st.ui.notice("resumed");
        }
        "/cancel" => {
            let task = rest.trim();
            if task.is_empty() {
                st.ui.error("usage: /cancel <task-id>");
            } else {
                let session = st.session.borrow().clone();
                let mut plan = session.plan();
                let index = plan.as_ref().and_then(|plan| plan.find_task(task));
                match (index, plan.as_mut()) {
                    (Some(index), Some(plan)) => {
                        let id = plan.steps[index].id.clone();
                        session.task_cancel_flag(&id);
                        session.cancel_task(&id);
                        match plan.cancel(index) {
                            Ok(()) => {
                                session.set_plan(plan.clone());
                                st.ui.tasks.borrow_mut().sync_plan(plan);
                                st.ui.notice(format!("cancelled task {id}"));
                            }
                            Err(error) => st.ui.error(format!("cannot cancel {id}: {error}")),
                        }
                    }
                    _ => st.ui.error(format!("no task matching `{task}`")),
                }
            }
        }
        "/agents" => {
            st.ui.info("agent roles:");
            for role in harmus_core::subagent::AgentRole::ALL {
                let profile = harmus_core::subagent::RoleProfile::for_config(&st.config, *role);
                st.ui.info(format!(
                    "  {:<14} {:<10} {:<22} {}",
                    role.as_str(),
                    if role.read_only() {
                        "read-only"
                    } else {
                        "writes"
                    },
                    profile
                        .model
                        .clone()
                        .unwrap_or_else(|| "(session model)".to_string()),
                    role.description()
                ));
            }
        }
        "/artifacts" => {
            let session = st.session.borrow().clone();
            let board =
                harmus_core::artifacts::ArtifactBoard::for_session(&session.root, &session.id);
            let artifacts = board.all();
            if artifacts.is_empty() {
                st.ui.info("no artifacts recorded for this session");
            } else {
                st.ui.info(format!("{} artifact(s):", artifacts.len()));
                for artifact in artifacts {
                    st.ui.push(Entry::new(
                        EntryKind::Info,
                        "",
                        format!(
                            "  [{}] {} — {}",
                            artifact.kind.as_str(),
                            artifact.task_id,
                            truncate_chars(&one_line(&artifact.title), 120)
                        ),
                    ));
                }
            }
        }
        "/workspaces" => {
            let session = st.session.borrow().clone();
            let available = harmus_core::orchestrator::isolation_available(&session.root);
            let workspaces = harmus_core::orchestrator::workspace_status(&session.root);
            st.ui.info(format!(
                "isolation: {} · worktree available: {} · parallel writes: {}",
                st.config.workspaces.isolation.as_str(),
                if available { "yes" } else { "no" },
                if st.config.workspaces.parallel_writes {
                    "on"
                } else {
                    "off"
                }
            ));
            if workspaces.is_empty() {
                st.ui.info("no isolated workspaces");
            } else {
                for workspace in workspaces {
                    st.ui.info(format!(
                        "  {:<14} {:<6} {}",
                        workspace.task_id,
                        if workspace.registered {
                            "live"
                        } else {
                            "stale"
                        },
                        workspace.path.display()
                    ));
                }
            }
        }
        "/workflow" => {
            let words: Vec<&str> = rest.split_whitespace().collect();
            match words.as_slice() {
                [] | ["list"] => {
                    let workflows = harmus_core::workflow::discover(&st.config.project_root);
                    st.ui.info("workflows:");
                    for workflow in workflows {
                        st.ui.info(format!("  {}", workflow.summary_line()));
                    }
                }
                ["show", name] => {
                    match harmus_core::workflow::find(&st.config.project_root, name) {
                        Some(workflow) => {
                            st.ui
                                .push(Entry::new(EntryKind::Plan, "", workflow.render()));
                        }
                        None => st.ui.error(format!("no workflow named `{name}`")),
                    }
                }
                ["run", name, goal @ ..] if !goal.is_empty() => {
                    if st.ui.running.get() || st.ui.pending.get() > 0 {
                        st.ui
                            .error("a turn or background command is running — wait or press Esc");
                    } else if let Some(workflow) =
                        harmus_core::workflow::find(&st.config.project_root, name)
                    {
                        let approved = goal.last() == Some(&"--yes");
                        let goal = goal
                            .iter()
                            .filter(|word| **word != "--yes")
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" ");
                        st.ui.running.set(true);
                        st.ui.set_activity(Some(format!("workflow {name}")));
                        spawn_workflow(
                            st.tx.clone(),
                            st.config.clone(),
                            st.session.borrow().clone(),
                            workflow,
                            goal,
                            approved,
                        );
                        schedule(cx.app(), st);
                    } else {
                        st.ui.error(format!("no workflow named `{name}`"));
                    }
                }
                _ => st.ui
                    .error("usage: /workflow [list] · /workflow show <name> · /workflow run <name> <goal> [--yes]"),
            }
        }
        "/tasks" => {
            let board = st.ui.tasks.borrow();
            if board.items.is_empty() {
                match st.session.borrow().plan() {
                    Some(plan) => st.ui.push(Entry::new(EntryKind::Plan, "", plan.render())),
                    None => st.ui.info("no tasks yet"),
                }
            } else {
                st.ui.push(Entry::new(EntryKind::Plan, "", board.render()));
            }
        }
        "/plan" => {
            if rest.trim().is_empty() {
                match st.session.borrow().plan() {
                    Some(plan) => st.ui.push(Entry::new(EntryKind::Plan, "", plan.render())),
                    None => st.ui.info("no plan yet — /plan <goal> to make one"),
                }
            } else if st.ui.running.get() {
                st.ui.error("a turn is already running — Esc cancels it");
            } else {
                let goal = rest.trim().to_string();
                st.ui.info(format!("planning: {goal}"));
                st.ui.running.set(true);
                st.ui.set_activity(Some("planning".into()));
                spawn_plan(
                    st.tx.clone(),
                    st.session.borrow().clone(),
                    turn_config(st),
                    goal,
                );
                schedule(cx.app(), st);
            }
        }
        "/project" => {
            let root = st.config.project_root.clone();
            let session = st.session.borrow().clone();
            spawn_report(st.tx.clone(), move || {
                vec![Entry::new(
                    EntryKind::Info,
                    "",
                    project_report(&root, &session),
                )]
            });
        }
        "/evidence" => {
            let session = st.session.borrow().clone();
            spawn_report(st.tx.clone(), move || match session.latest_evidence() {
                Some(evidence) => vec![Entry::new(
                    EntryKind::Verification { ok: evidence.ok },
                    "",
                    evidence.render(),
                )],
                None => vec![Entry::new(
                    EntryKind::Info,
                    "",
                    "no verification evidence yet — run /verify".to_string(),
                )],
            });
        }
        "/trace" => {
            let root = st.config.project_root.clone();
            let id = st.session.borrow().id.clone();
            spawn_report(st.tx.clone(), move || {
                let records = harmus_core::trace::read(&root, &id);
                let mut body = format!("session: {id}\n");
                body.push_str(&harmus_core::trace::render(&records));
                vec![Entry::new(EntryKind::Info, "", body)]
            });
        }
        "/update" => {
            let argument = rest.trim().to_ascii_lowercase();
            match argument.as_str() {
                "" | "check" => {
                    if st.ui.running.get() {
                        st.ui.error(
                            "an agent turn is running; press Esc to cancel it, then /update"
                                .to_string(),
                        );
                        return;
                    }
                    st.ui.begin_background();
                    st.ui.set_activity(Some("checking for updates".to_string()));
                    spawn_update_check(st.tx.clone(), st.config.clone(), true, false);
                    schedule(cx.app(), st);
                }
                "yes" | "install" | "apply" => {
                    if st.ui.running.get() {
                        st.ui.error(
                            "an agent turn is running; press Esc to cancel it, then /update yes"
                                .to_string(),
                        );
                        return;
                    }
                    let status = updater::status_from_cache(&st.config.updates, None);
                    let actionable = matches!(
                        status.action,
                        updater::Action::SelfManaged | updater::Action::PackageManager { .. }
                    );
                    if !actionable {
                        st.ui.push(Entry::new(EntryKind::Info, "", status.render()));
                        return;
                    }
                    st.ui.begin_background();
                    st.ui.set_activity(Some("updating Harmus".to_string()));
                    spawn_update_apply(st.tx.clone(), status);
                    schedule(cx.app(), st);
                }
                "rollback" => {
                    let installation = updater::detect::detect();
                    match updater::rollback(&installation) {
                        Ok(message) => st.ui.info(message),
                        Err(error) => st.ui.error(format!("rollback failed: {error}")),
                    }
                }
                other => st.ui.error(format!(
                    "unknown /update argument `{other}` (use /update, /update yes, or /update rollback)"
                )),
            }
        }
        "/deliver" => {
            if st.ui.running.get() {
                st.ui.error("a turn is running — wait for it to finish");
            } else {
                let root = st.config.project_root.clone();
                let session = st.session.borrow().clone();
                spawn_report(st.tx.clone(), move || {
                    let paths: Vec<String> = session
                        .changes()
                        .into_iter()
                        .map(|change| {
                            std::path::Path::new(&change.path)
                                .strip_prefix(&root)
                                .map(|path| path.to_string_lossy().to_string())
                                .unwrap_or(change.path)
                        })
                        .collect();
                    let findings = harmus_core::review::collect_input(&root, false, &paths)
                        .map(|input| {
                            harmus_core::review::static_findings_at(Some(&root), &input)
                                .into_iter()
                                .filter(|finding| {
                                    finding.severity == harmus_core::review::Severity::High
                                })
                                .count()
                        })
                        .unwrap_or(0);
                    let report = harmus_core::delivery::prepare(&root, &session, &[], findings);
                    vec![Entry::new(EntryKind::Info, "", report.render())]
                });
            }
        }
        "/skills" => {
            let config = st.config.clone();
            let task = rest.trim().to_string();
            spawn_report(st.tx.clone(), move || {
                let catalog = harmus_core::skills::discover(&config.project_root);
                let mut body = String::new();
                if task.is_empty() {
                    body.push_str("Active skills:\n");
                    for skill in catalog.active() {
                        body.push_str(&format!("  {}\n", skill.summary_line()));
                    }
                    let proposed: Vec<_> = catalog
                        .skills
                        .iter()
                        .filter(|skill| skill.status == harmus_core::skills::SkillStatus::Proposed)
                        .collect();
                    if !proposed.is_empty() {
                        body.push_str("\nAwaiting approval:\n");
                        for skill in proposed {
                            body.push_str(&format!("  {}\n", skill.summary_line()));
                        }
                    }
                    body.push_str("\nUsage:\n");
                    let usage = harmus_core::skills::usage_stats(&config.project_root);
                    if usage.is_empty() {
                        body.push_str("  none recorded\n");
                    }
                    for (name, stats) in usage.iter().take(10) {
                        body.push_str(&format!(
                            "  {:<24} {} use(s), {:.0}% success\n",
                            name,
                            stats.uses,
                            stats.success_rate() * 100.0
                        ));
                    }
                    body.push_str("\nUse /skills <task> to recommend a skill.");
                } else {
                    let recommendations = harmus_core::skills::recommend(&catalog, &task, 5);
                    if recommendations.is_empty() {
                        body.push_str(&format!("No active skill matches `{task}`."));
                    }
                    for recommendation in recommendations {
                        body.push_str(&format!(
                            "{} (score {:.0})\n  {}\n  why: {}\n",
                            recommendation.name,
                            recommendation.score,
                            recommendation.description,
                            recommendation.reason
                        ));
                    }
                }
                vec![Entry::new(EntryKind::Info, "", body)]
            });
        }
        "/memory" => {
            let config = st.config.clone();
            let diagnose = rest.trim() == "diagnose";
            spawn_report(st.tx.clone(), move || {
                let mut body = if diagnose {
                    harmus_core::memory::diagnose(&config.project_root, 90).render()
                } else {
                    let entries = harmus_core::memory::index(&config.project_root, 20);
                    let mut out = format!(
                        "Project memory: {} entr{}\n",
                        entries.len(),
                        if entries.len() == 1 { "y" } else { "ies" }
                    );
                    for entry in entries {
                        out.push_str(&format!("{}\n", entry.index_line()));
                    }
                    out.push_str("\nUse /memory diagnose for quality checks.");
                    out
                };
                if body.trim().is_empty() {
                    body = "No project memory recorded yet.".into();
                }
                vec![Entry::new(EntryKind::Info, "", body)]
            });
        }
        "/verify" => {
            if st.ui.running.get() {
                st.ui.error("a turn is already running — Esc cancels it");
            } else {
                st.ui.running.set(true);
                st.ui.set_activity(Some("verifying".into()));
                spawn_verify(
                    st.tx.clone(),
                    st.session.borrow().clone(),
                    st.config.clone(),
                );
                schedule(cx.app(), st);
            }
        }
        "/compact" => {
            if st.ui.running.get() {
                st.ui.error("a turn is already running — Esc cancels it");
            } else {
                st.ui.running.set(true);
                st.ui.set_activity(Some("compacting".into()));
                spawn_compact(
                    st.tx.clone(),
                    st.session.borrow().clone(),
                    st.config.clone(),
                );
                schedule(cx.app(), st);
            }
        }
        "/context" => {
            for file in st.session.borrow().context_files.iter() {
                st.ui
                    .info(format!("{} [{}]", file.path.display(), file.role));
            }
        }
        "/status" => {
            let update = updater::status_from_cache(&st.config.updates, None);
            st.ui.info(format!(
                "update: {} · channel {} · {}{}",
                update.installation.source.display(),
                update.channel,
                update
                    .latest_version()
                    .map(|latest| format!(
                        "latest {latest}{}",
                        if update.update_available {
                            " (available)"
                        } else {
                            ""
                        }
                    ))
                    .unwrap_or_else(|| "no cached release metadata".to_string()),
                if update.update_available {
                    " · /update"
                } else {
                    ""
                }
            ));
            let current = st.session.borrow().clone();
            let usage = current.usage_snapshot();
            let tokens =
                harmus_core::compact::history_tokens(&current.messages(), &current.system_prompt);
            st.ui
                .info(format!("session {} · {}", current.id, current.model_id()));
            st.ui.info(format!(
                "{} · ctx {} / {} ({:.0}%) · {} in / {} out",
                plural(current.message_count(), "message"),
                tokens,
                current.context_window(),
                tokens as f64 / current.context_window().max(1) as f64 * 100.0,
                usage.input_tokens,
                usage.output_tokens
            ));
            st.ui.info(format!("transcript {}", current.path.display()));
            if let Some(plan) = current.plan() {
                st.ui.push(Entry::new(EntryKind::Plan, "", plan.render()));
            }
        }
        "/sessions" => {
            st.ui.begin_background();
            spawn_sessions(st.tx.clone(), st.config.project_root.clone());
            schedule(cx.app(), st);
        }
        "/resume" => {
            if st.ui.running.get() || st.ui.pending.get() > 0 {
                st.ui
                    .error("a turn or background command is running — wait or press Esc");
            } else if rest.trim().is_empty() {
                st.ui.error("usage: /resume <id>");
            } else {
                st.ui.begin_background();
                spawn_resume(
                    st.tx.clone(),
                    st.config.clone(),
                    st.session.borrow().cwd.clone(),
                    rest.trim().to_string(),
                );
                schedule(cx.app(), st);
            }
        }
        "/summary" => {
            if rest.trim().is_empty() {
                match st.session.borrow().task_summary() {
                    Some(text) => st.ui.info(text),
                    None => st.ui.info("no task summary set"),
                }
            } else {
                st.session.borrow().set_task_summary(rest.trim());
                st.ui.info("task summary saved");
            }
        }
        "/git" => {
            st.ui.begin_background();
            spawn_git(st.tx.clone(), st.session.borrow().cwd.clone());
            schedule(cx.app(), st);
        }
        "/diff" => {
            let only = (!rest.trim().is_empty()).then(|| rest.trim().to_string());
            st.ui.begin_background();
            spawn_diff(st.tx.clone(), st.session.borrow().clone(), only);
            schedule(cx.app(), st);
        }
        "/review" => {
            if st.ui.running.get() {
                st.ui.error("a turn is already running — Esc cancels it");
            } else {
                st.ui.running.set(true);
                st.ui.set_activity(Some("reviewing".into()));
                spawn_review(st.tx.clone(), turn_config(st), st.session.borrow().clone());
                schedule(cx.app(), st);
            }
        }
        "/checkpoint" => {
            st.ui.begin_background();
            spawn_checkpoint(
                st.tx.clone(),
                st.session.borrow().clone(),
                rest.trim() == "restore",
            );
            schedule(cx.app(), st);
        }
        "/expand" => {
            let expanded = st.ui.transcript.borrow_mut().toggle_expand();
            refresh_search(st);
            if st.ui.search.borrow().is_some() {
                show_search_hit(st);
            }
            st.ui.request_replay();
            st.ui.notice(if expanded {
                "tool output expanded"
            } else {
                "tool output collapsed"
            });
            schedule(cx.app(), st);
        }
        "/find" => {
            let raw = rest.trim();
            let (query, literal) = match raw
                .strip_prefix('"')
                .and_then(|text| text.strip_suffix('"'))
            {
                Some(text) => (text, true),
                None => (raw, false),
            };
            if query.is_empty() {
                let search = st.ui.search.borrow();
                match search.as_ref() {
                    Some(search) => st.ui.info(format!(
                        "find \"{}\" · {} of {} · /find next · /find prev · /find clear",
                        search.query,
                        search.index + 1,
                        search.hits.len()
                    )),
                    None => st.ui.error("usage: /find <text>"),
                }
            } else if !literal && query == "clear" {
                if st.ui.search.borrow().is_some() {
                    clear_search(st);
                } else {
                    st.ui.error("no active search — /find <text>");
                }
            } else if !literal && (query == "next" || query == "prev") {
                if st.ui.search.borrow().is_some() {
                    search_step(st, query == "next");
                } else {
                    st.ui.error("no active search — /find <text>");
                }
            } else {
                start_search(st, query);
            }
            refresh_detail(st);
            schedule(cx.app(), st);
        }
        "/clear" => {
            let queued = st.ui.take_queued();
            if st.ui.running.get() {
                if let Some((_, reply)) = st.ui.approval.borrow_mut().take() {
                    let _ = reply.send(false);
                }
                st.session.borrow().cancel.store(true, Ordering::Relaxed);
                st.ui.set_activity(Some("cancelling".into()));
            }
            st.ui.begin_clear();
            if let Some(text) = queued {
                restore_queued(st, text);
            }
            st.ui.request_replay();
            cx.app().focus(&st.prompt);
            refresh_detail(st);
            schedule(cx.app(), st);
        }
        other => st.ui.error(format!("unknown command {other}")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FooterLayout {
    prompt_height: u16,
    footer_height: u16,
    show_status: bool,
    show_detail: bool,
}

/// Keep two transcript rows down to five terminal rows, and one row at four.
/// The prompt border accounts for two of the footer rows.
fn footer_layout(height: u16) -> FooterLayout {
    if height >= 9 {
        FooterLayout {
            prompt_height: 3,
            footer_height: FOOTER_HEIGHT,
            show_status: true,
            show_detail: true,
        }
    } else if height == 8 {
        FooterLayout {
            prompt_height: 2,
            footer_height: 6,
            show_status: true,
            show_detail: true,
        }
    } else if height == 7 {
        FooterLayout {
            prompt_height: 1,
            footer_height: 5,
            show_status: true,
            show_detail: true,
        }
    } else if height == 6 {
        FooterLayout {
            prompt_height: 1,
            footer_height: 4,
            show_status: true,
            show_detail: false,
        }
    } else if height >= 4 {
        FooterLayout {
            prompt_height: 1,
            footer_height: 3,
            show_status: false,
            show_detail: false,
        }
    } else {
        FooterLayout {
            prompt_height: 1,
            footer_height: height.max(1),
            show_status: false,
            show_detail: false,
        }
    }
}

/// Cap the composer at eight rows while keeping at least eight terminal rows
/// for the transcript on taller screens.
fn prompt_row_limit(height: u16, layout: FooterLayout) -> u16 {
    height.saturating_sub(8).min(8).max(layout.prompt_height)
}

fn prompt_row_count(text: &str) -> u16 {
    text.split('\n').count().max(1) as u16
}

fn prompt_rows(st: &AppState) -> u16 {
    prompt_row_count(&st.prompt.text())
}

/// Puts an unrun queued prompt back in the composer. If the user typed a new
/// draft while the turn was running, the draft moves to history rather than
/// being overwritten or dropping the queued prompt.
fn restore_queued(st: &AppState, text: String) {
    let draft = st.prompt.text();
    if draft.trim().is_empty() {
        set_prompt(st, &text);
        st.ui.notice("the queued message is back in the input box");
        return;
    }
    st.history.borrow_mut().push(&draft);
    st.history.borrow_mut().reset();
    set_prompt(st, &text);
    st.ui
        .notice("queued message restored; your draft is in history (Ctrl+P)");
}

fn set_prompt(st: &AppState, text: impl AsRef<str>) {
    st.prompt.set_text(text);
    apply_layout(st);
}

fn apply_layout(st: &AppState) {
    let (_width, height) = st.footer.terminal_size();
    let layout = footer_layout(height);
    let rows = prompt_rows(st).min(prompt_row_limit(height, layout)).max(1);
    if st.prompt_rows.replace(rows) != rows {
        let _ = st.prompt.height(rows);
    }
    let _ = st.status.visible(layout.show_status);
    let _ = st.detail.visible(layout.show_detail);
    let footer_height = layout.footer_height - (layout.prompt_height - rows);
    if st.footer.footer_height() != footer_height {
        let _ = st.footer.set_footer_height(footer_height);
        st.ui.request_replay();
    }
    refresh_detail(st);
}

fn start_search(st: &AppState, query: &str) {
    let (saved_follow, saved_top) = {
        let search = st.ui.search.borrow();
        search
            .as_ref()
            .map(|search| (search.saved_follow, search.saved_top))
            .unwrap_or_else(|| (st.ui.scroll_follow.get(), st.ui.scroll_top.get()))
    };
    let results = st.ui.transcript.borrow().search(query, content_width(st));
    if results.hits.is_empty() {
        *st.ui.search.borrow_mut() = None;
        if !st.ui.scroll_follow.get() {
            st.ui.scroll_follow.set(true);
            st.ui.request_replay();
        }
        st.ui.notice(format!("no matches for \"{query}\""));
        return;
    }
    *st.ui.search.borrow_mut() = Some(SearchState {
        query: query.to_string(),
        hits: results.hits,
        index: 0,
        truncated: results.truncated,
        saved_follow,
        saved_top,
        revision: st.ui.transcript.borrow().revision(),
        width: content_width(st),
    });
    show_search_hit(st);
}

fn search_step(st: &AppState, forward: bool) {
    refresh_search(st);
    let Some(mut search) = st.ui.take_search() else {
        st.ui.error("no active search — /find <text>");
        return;
    };
    let count = search.hits.len();
    if count == 0 {
        *st.ui.search.borrow_mut() = Some(search);
        return;
    }
    search.index = if forward {
        (search.index + 1) % count
    } else {
        (search.index + count - 1) % count
    };
    *st.ui.search.borrow_mut() = Some(search);
    show_search_hit(st);
}

fn show_search_hit(st: &AppState) {
    let row = {
        let search = st.ui.search.borrow();
        let Some(search) = search.as_ref() else {
            return;
        };
        let Some(hit) = search.hits.get(search.index) else {
            return;
        };
        hit.row
    };
    let rows = ensure_rows(st, content_width(st));
    let visible = visible_rows(st);
    let total = rows.len();
    let max_top = total.saturating_sub(visible);
    let top = row.saturating_sub(visible / 2).min(max_top);
    st.ui.scroll_follow.set(false);
    st.ui.scroll_top.set(top);
    st.ui.scroll_total.set(total);
    st.ui.request_replay();
    refresh_detail(st);
}

fn refresh_search(st: &AppState) {
    let Some(mut search) = st.ui.take_search() else {
        return;
    };
    let width = content_width(st);
    let revision = st.ui.transcript.borrow().revision();
    if search.revision == revision && search.width == width {
        *st.ui.search.borrow_mut() = Some(search);
        return;
    }
    let results = st.ui.transcript.borrow().search(&search.query, width);
    if results.hits.is_empty() {
        st.ui.scroll_follow.set(search.saved_follow);
        st.ui.scroll_top.set(search.saved_top);
        st.ui.scroll_total.set(0);
        st.ui.request_replay();
        return;
    }
    search.index = search.index.min(results.hits.len() - 1);
    search.hits = results.hits;
    search.truncated = results.truncated;
    search.revision = revision;
    search.width = width;
    *st.ui.search.borrow_mut() = Some(search);
}

fn clear_search(st: &AppState) {
    let Some(search) = st.ui.take_search() else {
        return;
    };
    st.ui.scroll_follow.set(search.saved_follow);
    st.ui.scroll_top.set(search.saved_top);
    st.ui.scroll_total.set(0);
    st.ui.request_replay();
    st.ui.notice("search cleared");
    refresh_detail(st);
}

fn search_detail(st: &AppState, width: u16) -> Option<String> {
    let search = st.ui.search.borrow();
    let search = search.as_ref()?;
    let hit = search.hits.get(search.index)?;
    if st.ui.running.get() {
        let room = width.saturating_sub(30) as usize;
        Some(format!(
            " find \"{}\" · {}/{} · {}",
            search.query,
            search.index + 1,
            search.hits.len(),
            truncate_chars(&one_line(&hit.text), room.max(8))
        ))
    } else {
        let more = if search.truncated { "+" } else { "" };
        Some(format!(
            " find \"{}\" · {}/{}{} · /find next · /find prev · /find clear",
            search.query,
            search.index + 1,
            search.hits.len(),
            more
        ))
    }
}

fn scroll_percent(st: &AppState) -> Option<usize> {
    if st.ui.scroll_follow.get() {
        return None;
    }
    let total = st.ui.scroll_total.get();
    if total == 0 {
        return None;
    }
    let visible = visible_rows(st);
    if visible == 0 || total <= visible {
        return None;
    }
    let top = st.ui.scroll_top.get().min(total);
    let end = (top + visible).min(total);
    Some(end.saturating_mul(100) / total)
}

fn scroll_detail(st: &AppState, width: u16) -> Option<String> {
    if st.ui.scroll_follow.get() {
        return None;
    }
    let total = st.ui.scroll_total.get();
    if total == 0 {
        return None;
    }
    let visible = visible_rows(st);
    if visible == 0 || total <= visible {
        return None;
    }
    let top = st.ui.scroll_top.get().min(total);
    let end = (top + visible).min(total);
    let percent = end.saturating_mul(100) / total;
    if width < 56 {
        Some(format!(" ↑ {percent}% · PgUp/PgDn · End"))
    } else {
        Some(format!(
            " rows {}-{} of {} · PgUp/PgDn · Home/End",
            top + 1,
            end.max(top + 1),
            total
        ))
    }
}

/// Keeps the footer hint in step with the turn, the approval prompt, and the
/// draft. A hint that names a key the current state ignores is worse than no
/// hint at all.
fn refresh_detail(st: &AppState) {
    let width = st.footer.terminal_size().0;
    let approval = st.ui.approval.borrow().clone();
    let queued = st.ui.queued.borrow().clone();
    let text = if let Some((request, _)) = approval {
        let command = one_line(&request.command);
        let queued = if queued.is_some() { " · queued" } else { "" };
        if width < 34 {
            " y/n · Esc cancels".to_string()
        } else if width < 56 {
            format!(
                " y/n: {} · Esc cancels{queued}",
                truncate_chars(&command, (width as usize).saturating_sub(29 + queued.len()))
            )
        } else {
            format!(
                " approval: {} — y/n + Enter{queued} · Esc cancels",
                truncate_chars(&command, (width as usize).saturating_sub(40 + queued.len()))
            )
        }
    } else if st.ui.running.get() {
        if st.ui.activity.borrow().as_deref() == Some("cancelling") {
            " cancelling — Esc again quits".to_string()
        } else if let Some(text) = queued {
            if width < 34 {
                " queued · Esc".to_string()
            } else if width < 56 {
                " queued · Esc cancels".to_string()
            } else {
                format!(
                    " queued: {} · Esc cancels",
                    truncate_chars(&one_line(&text), width.saturating_sub(24) as usize)
                )
            }
        } else if let Some(text) = search_detail(st, width) {
            text
        } else if let Some(mut text) = scroll_detail(st, width) {
            if !st.prompt.text().trim().is_empty() {
                text.push_str(" · Enter queues");
            }
            text
        } else if let Some(text) = task_detail(st, width) {
            text
        } else if width < 34 {
            " Esc cancels".to_string()
        } else if width < 56 {
            " typing works · Esc cancels".to_string()
        } else {
            RUNNING_DETAIL.to_string()
        }
    } else if !st.prompt.text().trim().is_empty() {
        let scroll = scroll_percent(st)
            .map(|percent| format!(" · ↑ {percent}%"))
            .unwrap_or_default();
        if width < 34 {
            " Enter sends · Esc".to_string()
        } else if width < 56 {
            format!(" Enter sends · Ctrl+J · Esc clears{scroll}")
        } else {
            format!("{DRAFT_DETAIL}{scroll}")
        }
    } else if let Some(text) = search_detail(st, width) {
        text
    } else if let Some(text) = scroll_detail(st, width) {
        text
    } else if width < 34 {
        IDLE_DETAIL_TINY.to_string()
    } else if width < 56 {
        IDLE_DETAIL_COMPACT.to_string()
    } else if width < 88 {
        IDLE_DETAIL_NARROW.to_string()
    } else {
        IDLE_DETAIL.to_string()
    };
    let text = truncate_chars(&text, content_width(st));
    if st.detail.text() != text {
        st.detail.set_text(text);
    }
}

/// Compact task progress for the detail line while a turn runs.
fn task_detail(st: &AppState, width: u16) -> Option<String> {
    let board = st.ui.tasks.borrow();
    let (done, failed, running) = board.counts();
    if running == 0 && failed == 0 {
        return None;
    }
    let total = board.items.len();
    let label = if board.workflow.is_empty() {
        format!("{done}/{total} tasks")
    } else {
        format!("{} {done}/{total}", board.workflow)
    };
    let current = board
        .current()
        .map(|item| {
            let agent = if item.agent.is_empty() {
                "task"
            } else {
                item.agent.as_str()
            };
            format!(" · {agent}: {}", item.title)
        })
        .unwrap_or_default();
    let failed = if failed > 0 {
        format!(" · {failed} failed")
    } else {
        String::new()
    };
    let text = format!(" {label}{current}{failed} · Esc cancels");
    Some(truncate_chars(&text, width.saturating_sub(2) as usize))
}

fn content_width(st: &AppState) -> usize {
    st.footer.terminal_size().0.saturating_sub(2).max(1) as usize
}

fn visible_rows(st: &AppState) -> usize {
    if st.footer.is_split() {
        st.footer
            .terminal_size()
            .1
            .saturating_sub(st.footer.footer_height()) as usize
    } else {
        0
    }
}

fn ensure_rows(st: &AppState, width: usize) -> Rc<Vec<StyledLine>> {
    let revision = st.ui.transcript.borrow().revision();
    if let Some(cache) = st.ui.rows_cache.borrow().as_ref() {
        if cache.width == width && cache.revision == revision {
            return Rc::clone(&cache.rows);
        }
    }
    let rows = Rc::new(st.ui.transcript.borrow_mut().replay(width));
    *st.ui.rows_cache.borrow_mut() = Some(RowCache {
        width,
        revision,
        rows: Rc::clone(&rows),
    });
    rows
}

fn replay(st: &AppState) -> opentui::Result<()> {
    let width = content_width(st);
    let old_total = st.ui.scroll_total.get();
    let old_top = st.ui.scroll_top.get();
    let rows = ensure_rows(st, width);
    let visible = visible_rows(st);
    let total = rows.len();
    let follow = st.ui.scroll_follow.get();
    let top = if follow {
        total.saturating_sub(visible)
    } else {
        old_top
            .saturating_mul(total)
            .checked_div(old_total)
            .unwrap_or(old_top)
    };
    st.ui.scroll_total.set(total);
    st.ui.scroll_top.set(top.min(total.saturating_sub(visible)));
    write_viewport(st, &rows, follow, visible)
}

fn write_viewport(
    st: &AppState,
    rows: &[StyledLine],
    follow: bool,
    visible: usize,
) -> opentui::Result<()> {
    if visible == 0 {
        return Ok(());
    }
    let total = rows.len();
    let max_top = total.saturating_sub(visible);
    let top = if follow {
        max_top
    } else {
        st.ui.scroll_top.get().min(max_top)
    };
    let mut window = Vec::with_capacity(visible);
    if total < visible {
        let padding = visible - total;
        if follow {
            window.extend(std::iter::repeat_with(StyledLine::default).take(padding));
            window.extend(rows.iter().cloned());
        } else {
            window.extend(rows.iter().cloned());
            window.extend(std::iter::repeat_with(StyledLine::default).take(padding));
        }
    } else {
        window.extend(rows[top..top + visible].iter().cloned());
    }
    if let Some(search) = st.ui.search.borrow().as_ref() {
        for line in &mut window {
            *line = line.highlight(&search.query);
        }
    }
    st.ui.scroll_total.set(total);
    st.ui.scroll_top.set(top);
    // Best effort: before the terminal is writable there is nothing to clear.
    let _ = st.footer.reset_for_replay(true);
    if window.is_empty() {
        // The reset cleared the screen. A zero-row snapshot asks the footer to
        // paint again; without it an empty transcript would stay blank.
        let view = View::new(st.scrollback.app());
        let options = SnapshotOptions {
            height: Some(0),
            ..SnapshotOptions::default()
        };
        let snapshot = st.scrollback.snapshot(&view, options)?;
        st.footer.write(snapshot)
    } else {
        write_rows(st, window)
    }
}

/// A failed turn or an unverified result needs to be seen even if the user was
/// reading scrollback while it ran.
fn reveal_transcript(st: &AppState) {
    if !st.ui.scroll_follow.get() {
        st.ui.scroll_follow.set(true);
        st.ui.request_replay();
    }
}

fn scroll_page(st: &AppState, down: bool) {
    let rows = ensure_rows(st, content_width(st));
    let visible = visible_rows(st);
    let total = rows.len();
    st.ui.scroll_total.set(total);
    if visible == 0 || total <= visible {
        st.ui.scroll_follow.set(true);
        st.ui.scroll_top.set(0);
        refresh_detail(st);
        return;
    }
    let max_top = total - visible;
    let current = if st.ui.scroll_follow.get() {
        max_top
    } else {
        st.ui.scroll_top.get().min(max_top)
    };
    let next = if down {
        (current + visible).min(max_top)
    } else {
        current.saturating_sub(visible)
    };
    let follow = down && next >= max_top;
    st.ui.scroll_follow.set(follow);
    st.ui.scroll_top.set(if follow { max_top } else { next });
    st.ui.request_replay();
    refresh_detail(st);
}

fn scroll_lines(st: &AppState, delta: isize) {
    let rows = ensure_rows(st, content_width(st));
    let visible = visible_rows(st);
    let total = rows.len();
    st.ui.scroll_total.set(total);
    if visible == 0 || total <= visible {
        st.ui.scroll_follow.set(true);
        st.ui.scroll_top.set(0);
        refresh_detail(st);
        return;
    }
    let max_top = total - visible;
    let current = if st.ui.scroll_follow.get() {
        max_top
    } else {
        st.ui.scroll_top.get().min(max_top)
    };
    let next = (current as isize + delta).clamp(0, max_top as isize) as usize;
    let follow = delta > 0 && next >= max_top;
    st.ui.scroll_follow.set(follow);
    st.ui.scroll_top.set(if follow { max_top } else { next });
    st.ui.request_replay();
    refresh_detail(st);
}

fn scroll_home(st: &AppState) {
    let rows = ensure_rows(st, content_width(st));
    let total = rows.len();
    let visible = visible_rows(st);
    st.ui.scroll_total.set(total);
    if visible == 0 || total <= visible {
        st.ui.scroll_follow.set(true);
        st.ui.scroll_top.set(0);
        refresh_detail(st);
        return;
    }
    st.ui.scroll_follow.set(false);
    st.ui.scroll_top.set(0);
    st.ui.request_replay();
    refresh_detail(st);
}

fn scroll_end(st: &AppState) {
    let rows = ensure_rows(st, content_width(st));
    let total = rows.len();
    let visible = visible_rows(st);
    st.ui.scroll_total.set(total);
    st.ui.scroll_follow.set(true);
    st.ui.scroll_top.set(total.saturating_sub(visible));
    st.ui.request_replay();
    refresh_detail(st);
}

fn write_rows(st: &AppState, rows: Vec<StyledLine>) -> opentui::Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let visible = visible_rows(st);
    if visible == 0 {
        return Ok(());
    }
    // A one-row scrollback cannot absorb a multi-row write; keep the newest
    // row visible and let replay supply history when the user scrolls.
    let rows = if visible == 1 {
        vec![rows.last().cloned().expect("rows is not empty")]
    } else {
        rows
    };
    for batch in rows.chunks(MAX_BATCH_ROWS) {
        let view = View::new(st.scrollback.app()).direction(FlexDirection::Column);
        for line in batch {
            let row = styled_row(st.scrollback.app(), line, &st.theme);
            view.child(&row);
        }
        let snapshot = st.scrollback.snapshot(
            &view,
            SnapshotOptions {
                trailing_newline: false,
                ..SnapshotOptions::default()
            },
        )?;
        st.footer.write(snapshot)?;
    }
    Ok(())
}

fn update_status(st: &AppState, now: Instant, force: bool) {
    let current = st.session.borrow().clone();
    let waiting = st.ui.approval.borrow().is_some();
    let running = st.ui.running.get() || waiting;
    // Token counts walk the whole history. Do that only between turns: during
    // a turn the count cannot change until the reply lands anyway.
    if !running {
        let count = current.message_count();
        let mut cache = st.ui.tokens.borrow_mut();
        let refresh = force || now.duration_since(st.ui.tokens_at.get()) >= STATUS_REFRESH;
        if refresh || cache.0 != count {
            let tokens =
                harmus_core::compact::history_tokens(&current.messages(), &current.system_prompt);
            *cache = (count, tokens);
            st.ui.tokens_at.set(now);
        }
    }
    let tokens = st.ui.tokens.borrow().1;

    let model = current.model_id();
    let plan = current.plan().map(|plan| plan.summary_line());
    let usage = current.usage_snapshot();
    let activity = if waiting {
        Some("awaiting approval".to_string())
    } else {
        st.ui.activity.borrow().clone()
    };
    let spinner = SPINNER[st.ui.spinner.get() % SPINNER.len()];
    let mode = st.ui.mode();
    let strategy = st.ui.strategy();
    let line = status_line(&StatusInfo {
        model: &model,
        mode: mode.as_deref(),
        strategy: strategy.as_deref(),
        context_percent: tokens as f64 / current.context_window().max(1) as f64 * 100.0,
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        running,
        spinner,
        activity: activity.as_deref(),
        plan: plan.as_deref(),
    });
    let line = truncate_chars(&line, content_width(st));
    if st.ui.last_status.borrow().as_str() != line {
        st.status.set_text(line.clone());
        *st.ui.last_status.borrow_mut() = line;
    }
    refresh_detail(st);
}

fn style_color(theme: &Theme, key: StyleKey) -> (Color, bool, bool) {
    match key {
        StyleKey::Text => (theme.foreground, false, false),
        StyleKey::Muted => (theme.muted, false, false),
        StyleKey::Accent => (theme.accent, false, false),
        StyleKey::Success => (theme.success, false, false),
        StyleKey::Error => (theme.error, false, false),
        StyleKey::String => (theme.warning, false, false),
        StyleKey::SearchMatch => (theme.warning, true, false),
        StyleKey::Code => (theme.focus, false, false),
        StyleKey::CodeBlock => (theme.foreground, false, false),
        StyleKey::Bold => (theme.foreground, true, false),
        StyleKey::Italic => (theme.foreground, false, true),
    }
}

fn styled_row<'a>(app: &App, line: &'a StyledLine, theme: &Theme) -> Text {
    let mut spans: Vec<Span<'a>> = Vec::new();
    for span in &line.spans {
        let (color, bold, italic) = style_color(theme, span.style);
        let mut styled = span.text.as_str().fg(color);
        if bold {
            styled = styled.bold();
        }
        if italic {
            styled = styled.italic();
        }
        spans.push(styled);
    }
    if spans.is_empty() {
        spans.push(" ".fg(theme.foreground));
    }
    Text::new(app, spans)
}

fn transcript_entries(session: &Session) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for message in session.messages() {
        for block in message.content {
            match block {
                harmus_core::types::ContentBlock::Text { text } => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    let kind = if message.role == harmus_core::types::Role::User {
                        EntryKind::User
                    } else {
                        EntryKind::Assistant
                    };
                    entries.push(Entry::new(kind, "", text));
                }
                harmus_core::types::ContentBlock::ToolUse { name, input, .. } => {
                    let preview = harmus_core::tools::input_preview(&name, &input);
                    entries.push(Entry::tool(
                        name.clone(),
                        truncate_chars(&preview, 100),
                        "",
                        false,
                        false,
                    ));
                }
                harmus_core::types::ContentBlock::ToolResult {
                    name,
                    content,
                    is_error,
                    ..
                } => {
                    if let Some(entry) = entries.iter_mut().rev().find(|entry| {
                        matches!(&entry.kind, EntryKind::Tool { name: open, done: false, .. } if *open == name)
                    }) {
                        entry.text = content;
                        entry.kind = EntryKind::Tool {
                            name,
                            error: is_error.unwrap_or(false),
                            done: true,
                        };
                    }
                }
            }
        }
    }
    entries
}

fn collect_diff(session: &Session, only: Option<&str>) -> String {
    let mut out = String::new();
    let mut paths: Vec<(String, String)> = session
        .changes()
        .into_iter()
        .map(|change| (change.path, change.action))
        .collect();
    if let Some(only) = only {
        paths.retain(|(path, _)| path.ends_with(only));
        if paths.is_empty() {
            paths.push((only.to_string(), "modified".into()));
        }
    }
    for (path, action) in paths {
        let rel = std::path::Path::new(&path)
            .strip_prefix(&session.root)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| path.clone());
        let diff =
            harmus_core::git::diff(&session.cwd, false, Some(&rel), false).unwrap_or_default();
        if !diff.trim().is_empty() {
            out.push_str(&diff);
            if !out.ends_with('\n') {
                out.push('\n');
            }
        } else if action == "created" || action == "updated" {
            if let Ok(text) = std::fs::read_to_string(&path) {
                out.push_str(&format!("--- /dev/null\n+++ b/{rel}\n"));
                for line in text.lines().take(2000) {
                    out.push('+');
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
    }
    if out.trim().is_empty() {
        out = harmus_core::git::diff(&session.cwd, false, only, false).unwrap_or_default();
    }
    harmus_core::util::truncate_str(&out, 200 * 1024).to_string()
}

/// Coalesces token deltas so a fast provider cannot flood the UI channel.
struct Emitter {
    tx: mpsc::Sender<UiMsg>,
    buffer: String,
    last: Instant,
}

impl Emitter {
    fn new(tx: mpsc::Sender<UiMsg>) -> Emitter {
        Emitter {
            tx,
            buffer: String::new(),
            last: Instant::now(),
        }
    }

    fn emit(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::TextDelta { text } => {
                self.buffer.push_str(&text);
                if self.buffer.len() >= 8192 || self.last.elapsed() >= Duration::from_millis(16) {
                    self.flush();
                }
            }
            other => {
                self.flush();
                let _ = self.tx.send(UiMsg::Event(other));
            }
        }
    }

    fn flush(&mut self) {
        if self.buffer.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.buffer);
        self.last = Instant::now();
        let _ = self.tx.send(UiMsg::Event(AgentEvent::TextDelta { text }));
    }
}

fn spawn_turn(tx: mpsc::Sender<UiMsg>, session: Arc<Session>, config: Config, prompt: String) {
    std::thread::spawn(move || {
        let emitter = Arc::new(Mutex::new(Emitter::new(tx.clone())));
        let event_emitter = emitter.clone();
        let approval_tx = tx.clone();
        let result = (|| -> Result<harmus_core::agent::TurnOutcome, String> {
            let resolved = config.resolve_task_model(
                harmus_core::config::TaskKind::Implementation,
                Some(&session.model_id()),
            )?;
            session.set_context_window(config.context_window_for(&resolved));
            let provider = provider_for(&resolved);
            let tracer = harmus_core::trace::Tracer::start(
                &config.project_root,
                &session.id,
                &config.observability,
            );
            let mut hooks = AgentHooks {
                emit: Box::new(move |event: AgentEvent| {
                    if let Some(tracer) = &tracer {
                        tracer.record(&event);
                    }
                    event_emitter.lock().unwrap().emit(event);
                }),
                external: None,
                approve: Some(Box::new(move |request: &ApprovalRequest| {
                    let (reply_tx, reply_rx) = mpsc::channel();
                    if approval_tx
                        .send(UiMsg::Approval(request.clone(), reply_tx))
                        .is_err()
                    {
                        return false;
                    }
                    reply_rx
                        .recv_timeout(Duration::from_secs(120))
                        .unwrap_or(false)
                })),
            };
            run_turn(
                &session,
                provider.as_ref(),
                &config,
                &[],
                &prompt,
                &mut hooks,
            )
        })();
        emitter.lock().unwrap().flush();
        let _ = tx.send(UiMsg::Done(Box::new(result)));
    });
}

fn spawn_plan(tx: mpsc::Sender<UiMsg>, session: Arc<Session>, config: Config, goal: String) {
    std::thread::spawn(move || {
        let emitter = Arc::new(Mutex::new(Emitter::new(tx.clone())));
        let event_emitter = emitter.clone();
        let result = (|| -> Result<Plan, String> {
            let resolved = config.resolve_task_model(
                harmus_core::config::TaskKind::Planning,
                Some(&session.model_id()),
            )?;
            session.set_context_window(config.context_window_for(&resolved));
            let provider = provider_for(&resolved);
            let tracer = harmus_core::trace::Tracer::start(
                &config.project_root,
                &session.id,
                &config.observability,
            );
            let mut hooks = AgentHooks {
                emit: Box::new(move |event: AgentEvent| {
                    if let Some(tracer) = &tracer {
                        tracer.record(&event);
                    }
                    event_emitter.lock().unwrap().emit(event);
                }),
                external: None,
                approve: None,
            };
            run_planning_turn(&session, provider.as_ref(), &config, &goal, &mut hooks)
        })();
        emitter.lock().unwrap().flush();
        let _ = tx.send(UiMsg::PlanDone(result));
    });
}

fn spawn_verify(tx: mpsc::Sender<UiMsg>, session: Arc<Session>, config: Config) {
    std::thread::spawn(move || {
        let profile = harmus_core::verify::detect(&session.root, &config.verify);
        let changed: Vec<String> = session
            .changes()
            .into_iter()
            .map(|change| {
                std::path::Path::new(&change.path)
                    .strip_prefix(&session.root)
                    .map(|path| path.to_string_lossy().to_string())
                    .unwrap_or(change.path)
            })
            .collect();
        let plan = harmus_core::verify::checks_for_paths(&profile, &changed);
        let report = if plan.is_empty() {
            harmus_core::verify::run_verification(
                &profile,
                &session.cwd,
                &session.cancel,
                Duration::from_secs(config.verify.timeout_secs),
            )
        } else {
            harmus_core::verify::run_check_plan(
                &plan,
                &session.cwd,
                &session.cancel,
                Duration::from_secs(config.verify.timeout_secs),
            )
        };
        session.record_verification(&report);
        let attempt = session
            .latest_evidence()
            .map(|evidence| evidence.attempt + 1)
            .unwrap_or(1);
        let evidence = harmus_core::evidence::VerificationEvidence::from_report(
            &session.id,
            &report,
            if plan.is_empty() { None } else { Some(&plan) },
            &changed,
            attempt,
        );
        let evidence = match session.record_evidence(&evidence) {
            Ok(()) => Some(evidence),
            Err(error) => {
                let _ = tx.send(UiMsg::Notice(format!(
                    "verification evidence was not saved: {error}"
                )));
                None
            }
        };
        let _ = tx.send(UiMsg::Verification { report, evidence });
    });
}

fn spawn_compact(tx: mpsc::Sender<UiMsg>, session: Arc<Session>, config: Config) {
    std::thread::spawn(move || {
        let result = (|| -> Result<Option<harmus_core::compact::CompactionOutcome>, String> {
            let resolved = config.resolve_model(Some(&session.model_id()))?;
            session.set_context_window(config.context_window_for(&resolved));
            let provider = provider_for(&resolved);
            harmus_core::compact::compact(&session, provider.as_ref(), &config, &session.cancel)
        })();
        let _ = tx.send(UiMsg::Compacted(result));
    });
}

fn spawn_review(tx: mpsc::Sender<UiMsg>, config: Config, session: Arc<Session>) {
    std::thread::spawn(move || {
        session.cancel.store(false, Ordering::Relaxed);
        let result = (|| -> Result<harmus_core::review::ReviewReport, String> {
            let resolved =
                config.resolve_task_model(harmus_core::config::TaskKind::Review, None)?;
            let provider = provider_for(&resolved);
            harmus_core::review::review(
                &config.project_root,
                &config,
                provider.as_ref(),
                false,
                &[],
                "",
                &session.cancel,
            )
        })();
        let _ = tx.send(UiMsg::Review(result));
    });
}

fn spawn_workflow(
    tx: mpsc::Sender<UiMsg>,
    config: Config,
    session: Arc<Session>,
    workflow: harmus_core::workflow::Workflow,
    goal: String,
    approved: bool,
) {
    std::thread::spawn(move || {
        session.cancel.store(false, Ordering::Relaxed);
        let result = (|| -> Result<harmus_core::orchestrator::OrchestrationReport, String> {
            let resolved = config.resolve_task_model(
                harmus_core::config::TaskKind::Implementation,
                Some(&session.model_id()),
            )?;
            let provider = provider_for(&resolved);
            let events = tx.clone();
            let mut emit = move |event: harmus_core::orchestrator::TaskEvent| {
                let _ = events.send(UiMsg::Event(event.to_agent_event()));
            };
            let notices = tx.clone();
            let approve = move |request: &ApprovalRequest| -> bool {
                let _ = notices.send(UiMsg::Event(AgentEvent::Notice {
                    text: format!(
                        "workflow declined `{}`: {}",
                        request.command, request.detail
                    ),
                }));
                false
            };
            harmus_core::workflow::run(
                &session,
                &config,
                &workflow,
                &goal,
                provider.as_ref(),
                approved,
                Some(&approve),
                &mut emit,
            )
        })();
        let _ = tx.send(UiMsg::Workflow(result.map(Box::new)));
    });
}

fn spawn_report<F>(tx: mpsc::Sender<UiMsg>, work: F)
where
    F: FnOnce() -> Vec<Entry> + Send + 'static,
{
    std::thread::spawn(move || {
        let entries = work();
        let _ = tx.send(UiMsg::Entries(entries));
    });
}

/// Check for releases in a worker thread; the UI thread stays responsive.
fn spawn_update_check(tx: mpsc::Sender<UiMsg>, config: Config, force: bool, notice_only: bool) {
    std::thread::spawn(move || {
        let options = updater::CheckOptions {
            force,
            timeout: Some(std::time::Duration::from_secs(config.updates.timeout_secs)),
            ..Default::default()
        };
        let status = updater::check(&config.updates, &options);
        let message = if notice_only {
            UiMsg::UpdateNotice(Box::new(status))
        } else {
            UiMsg::UpdateCheck(Box::new(status))
        };
        let _ = tx.send(message);
    });
}

/// Run the planned update in a worker thread, reporting progress as it goes.
fn spawn_update_apply(tx: mpsc::Sender<UiMsg>, status: updater::UpdateStatus) {
    std::thread::spawn(move || {
        let progress_tx = tx.clone();
        let mut steps: Vec<String> = Vec::new();
        let mut progress = |step: &str| {
            steps.push(step.to_string());
            let _ = progress_tx.send(UiMsg::Progress(step.to_string()));
        };
        let result = updater::run(&status, true, &mut progress);
        let mut body = String::from("Harmus update\n\n");
        if !steps.is_empty() {
            for step in &steps {
                body.push_str(&format!("  {step}\n"));
            }
            body.push('\n');
        }
        let entry = match result {
            Ok(message) => {
                body.push_str(&message);
                Entry::new(EntryKind::Info, "", body)
            }
            Err(error) => {
                body.push_str(&format!(
                    "The update did not complete: {error}\n\
                     The installed version is unchanged. If Harmus reported a restored\n\
                     installation, run `harmus version` to confirm."
                ));
                Entry::new(EntryKind::Error, "", body)
            }
        };
        let _ = tx.send(UiMsg::Entries(vec![entry]));
    });
}

fn project_report(root: &std::path::Path, session: &Session) -> String {
    let overview = harmus_core::repo::overview(root);
    let diagnostics = harmus_core::index::diagnose(root);
    let memory = harmus_core::memory::load(root);
    let catalog = harmus_core::skills::discover(root);
    let mut out = format!("project: {}\n", root.display());
    out.push_str(&format!(
        "  files: {} ({} KB)\n",
        overview.file_count,
        overview.total_bytes / 1024
    ));
    if !overview.languages.is_empty() {
        let languages = overview
            .languages
            .iter()
            .take(6)
            .map(|language| format!("{} ({})", language.name, language.files))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!("  languages: {languages}\n"));
    }
    for (label, values) in [
        ("frameworks", &overview.frameworks),
        ("build", &overview.build_systems),
        ("packages", &overview.package_managers),
        ("tests", &overview.test_roots),
        ("api", &overview.api_surfaces),
        ("schema", &overview.schema_files),
    ] {
        if !values.is_empty() {
            out.push_str(&format!("  {label}: {}\n", values.join(", ")));
        }
    }
    if !overview.architecture.is_empty() {
        out.push_str(&format!(
            "  architecture: {}\n",
            overview.architecture.join(" · ")
        ));
    }
    out.push_str(&format!(
        "  index: {}\n",
        if diagnostics.present {
            format!(
                "v{} · {} file(s) · built {} · {}{}",
                diagnostics.version.unwrap_or(0),
                diagnostics.files,
                diagnostics.built_at,
                if diagnostics.partial {
                    "partial · "
                } else {
                    ""
                },
                if diagnostics.stale.is_empty() && diagnostics.issues.is_empty() {
                    "current".to_string()
                } else {
                    format!(
                        "{} stale, {} issue(s)",
                        diagnostics.stale.len(),
                        diagnostics.issues.len()
                    )
                }
            )
        } else {
            "not built (run harmus index)".to_string()
        }
    ));
    let issues = harmus_core::memory::diagnose(root, 90);
    out.push_str(&format!(
        "  memory: {} entr{} · {} issue(s)\n",
        memory.entries.len(),
        if memory.entries.len() == 1 {
            "y"
        } else {
            "ies"
        },
        issues.duplicates.len() + issues.contradictions.len() + issues.stale.len()
    ));
    out.push_str(&format!(
        "  skills: {} active · {} proposed · {} disabled\n",
        catalog.active().len(),
        catalog
            .skills
            .iter()
            .filter(|skill| skill.status == harmus_core::skills::SkillStatus::Proposed)
            .count(),
        catalog
            .skills
            .iter()
            .filter(|skill| skill.status == harmus_core::skills::SkillStatus::Disabled)
            .count(),
    ));
    out.push_str(&format!(
        "  session: {} · {} · {} change(s)\n",
        session.id,
        session.model_id(),
        session.changes().len()
    ));
    match session.latest_evidence() {
        Some(evidence) => out.push_str(&format!(
            "  verification: {} (attempt {}, {})\n",
            if evidence.unverified() {
                "NOT RUN"
            } else if evidence.ok {
                "passed"
            } else {
                "failed"
            },
            evidence.attempt,
            evidence.at
        )),
        None => out.push_str("  verification: no evidence yet\n"),
    }
    out
}

fn spawn_git(tx: mpsc::Sender<UiMsg>, cwd: PathBuf) {
    std::thread::spawn(move || {
        let entries = match harmus_core::git::summary(&cwd) {
            Some(summary) => vec![Entry::new(EntryKind::Info, "", summary)],
            None => vec![Entry::new(EntryKind::Info, "", "not a git repository")],
        };
        let _ = tx.send(UiMsg::Entries(entries));
    });
}

fn spawn_diff(tx: mpsc::Sender<UiMsg>, session: Arc<Session>, only: Option<String>) {
    std::thread::spawn(move || {
        let diff = collect_diff(&session, only.as_deref());
        let entries = if diff.trim().is_empty() {
            vec![Entry::new(EntryKind::Info, "", "no changes to show")]
        } else {
            vec![Entry::new(
                EntryKind::Diff,
                "",
                cap_lines(diff, 400, "diff truncated; /diff <path> for one file"),
            )]
        };
        let _ = tx.send(UiMsg::Entries(entries));
    });
}

fn spawn_sessions(tx: mpsc::Sender<UiMsg>, root: PathBuf) {
    std::thread::spawn(move || {
        let mut entries = Vec::new();
        let sessions = session::list_sessions(&root);
        if sessions.is_empty() {
            entries.push(Entry::new(EntryKind::Info, "", "no saved sessions"));
        } else {
            entries.push(Entry::new(
                EntryKind::Info,
                "",
                "recent sessions · /resume <id> to continue",
            ));
        }
        for summary in sessions.iter().take(12) {
            let name = summary
                .name
                .clone()
                .unwrap_or_else(|| summary.model.clone());
            let preview = truncate_chars(&one_line(&summary.preview), 50);
            let preview = if preview.is_empty() {
                String::new()
            } else {
                format!(" · {preview}")
            };
            entries.push(Entry::new(
                EntryKind::Info,
                "",
                format!(
                    "{} · {} · {}{}",
                    summary.id,
                    name,
                    plural(summary.message_count, "message"),
                    preview
                ),
            ));
        }
        if sessions.len() > 12 {
            entries.push(Entry::new(
                EntryKind::Info,
                "",
                format!("… {}", plural(sessions.len() - 12, "older session")),
            ));
        }
        let _ = tx.send(UiMsg::Entries(entries));
    });
}

fn spawn_checkpoint(tx: mpsc::Sender<UiMsg>, session: Arc<Session>, restore: bool) {
    std::thread::spawn(move || {
        let entries = if restore {
            match harmus_core::checkpoint::restore(&session.root, &session.id, false) {
                Ok(report) => {
                    let kind = if report.conflicts.is_empty() {
                        EntryKind::Info
                    } else {
                        EntryKind::Error
                    };
                    vec![Entry::new(kind, "", report.render())]
                }
                Err(error) => vec![Entry::new(
                    EntryKind::Error,
                    "",
                    format!("restore failed: {error}"),
                )],
            }
        } else {
            let entries = harmus_core::checkpoint::list(&session.root, &session.id);
            if entries.is_empty() {
                vec![Entry::new(
                    EntryKind::Info,
                    "",
                    "no checkpoints for this session",
                )]
            } else {
                entries
                    .into_iter()
                    .map(|entry| {
                        Entry::new(
                            EntryKind::Info,
                            "",
                            format!(
                                "[{}] {} ({}, {})",
                                entry.action, entry.relative, entry.tool, entry.at
                            ),
                        )
                    })
                    .collect()
            }
        };
        let _ = tx.send(UiMsg::Entries(entries));
    });
}

fn spawn_resume(tx: mpsc::Sender<UiMsg>, config: Config, cwd: PathBuf, id: String) {
    std::thread::spawn(move || {
        let result = (|| -> Result<Arc<Session>, String> {
            let summary = session::find_session(&config.project_root, &id)
                .ok_or_else(|| format!("no session matching `{id}`"))?;
            let context_files = load_context_files(&cwd);
            let ignore_patterns = harmus_core::ignore::harmusignore_patterns(&config.project_root);
            let system_prompt = build_system_prompt(&cwd, &context_files, &[], &ignore_patterns);
            let resumed = Session::resume(
                &summary.path,
                cwd.clone(),
                config.project_root.clone(),
                context_files,
                system_prompt,
                None,
            )?;
            if let Ok(resolved) = config.resolve_model(Some(&resumed.model_id())) {
                resumed.set_context_window(config.context_window_for(&resolved));
            }
            Ok(Arc::new(resumed))
        })();
        let _ = tx.send(UiMsg::Resumed(Box::new(result)));
    });
}

/// Places the cursor on the last row before the app starts. OpenTUI seeds the
/// split footer at the cursor row, so starting anywhere above the bottom
/// leaves the footer floating with dead rows below it.
fn pin_footer_to_bottom() {
    use std::io::{IsTerminal, Write};
    if !std::io::stdout().is_terminal() {
        return;
    }
    if let Ok((_, rows)) = opentui::term::size() {
        let mut out = std::io::stdout();
        let _ = write!(out, "\x1b[{rows};1H");
        let _ = out.flush();
    }
}

fn cap_lines(text: String, max: usize, note: &str) -> String {
    let mut lines = text.lines();
    let head: Vec<&str> = lines.by_ref().take(max).collect();
    if lines.next().is_some() {
        format!("{}\n… {note}", head.join("\n"))
    } else {
        text
    }
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("{count} {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

fn check(cx: &mut Cx<'_>, result: opentui::Result<()>) {
    if let Err(error) = result {
        cx.fail(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded_ui() -> Ui {
        let ui = Ui::new();
        {
            let mut transcript = ui.transcript.borrow_mut();
            transcript.push(Entry::new(EntryKind::Info, "", "banner"));
            transcript.mark_header();
            transcript.push(Entry::new(EntryKind::User, "", "hello"));
        }
        ui
    }

    #[test]
    fn project_report_summarises_the_workspace() {
        let dir = std::env::temp_dir().join(format!("harmus-tui-project-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        let session = Arc::new(Session::new(
            dir.clone(),
            dir.clone(),
            "mock/echo".into(),
            vec![],
            "sys".into(),
        ));
        let report = project_report(&dir, &session);
        assert!(report.contains("project:"), "{report}");
        assert!(report.contains("rust"), "{report}");
        assert!(report.contains("cargo"), "{report}");
        assert!(report.contains("index: not built"), "{report}");
        assert!(report.contains("verification: no evidence yet"), "{report}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn queue_prompt_keeps_the_first_message() {
        let ui = Ui::new();
        assert!(ui.queue_prompt("first".into()));
        assert!(!ui.queue_prompt("second".into()));
        assert_eq!(ui.take_queued().as_deref(), Some("first"));
    }

    #[test]
    fn taking_a_search_releases_the_borrow() {
        let ui = Ui::new();
        *ui.search.borrow_mut() = Some(SearchState {
            query: "term".into(),
            hits: Vec::new(),
            index: 0,
            truncated: false,
            saved_follow: true,
            saved_top: 0,
            revision: 0,
            width: 80,
        });
        assert_eq!(
            ui.take_search().map(|search| search.query),
            Some("term".into())
        );
        assert!(ui.search.try_borrow().is_ok());
        assert!(ui.take_search().is_none());
    }

    #[test]
    fn task_board_tracks_assignment_and_progress() {
        let mut board = TaskBoard::default();
        board.set_workflow("feature-development", "started");
        board.update("research", "Research", "research", "started", "");
        board.update("implement", "Implement", "coding", "pending", "");
        assert_eq!(board.counts(), (0, 0, 1));
        assert_eq!(board.current().unwrap().agent, "research");
        board.update("research", "Research", "research", "completed", "found it");
        board.update("implement", "Implement", "coding", "started", "");
        assert_eq!(board.counts(), (1, 0, 1));
        assert_eq!(board.current().unwrap().agent, "coding");
        let rendered = board.render();
        assert!(rendered.contains("feature-development"), "{rendered}");
        assert!(rendered.contains("✓ research"), "{rendered}");
        assert!(rendered.contains("● implement"), "{rendered}");
        assert!(rendered.contains("1 completed"), "{rendered}");
    }

    #[test]
    fn a_finished_workflow_board_does_not_report_running() {
        let mut board = TaskBoard::default();
        board.set_workflow("feature-development", "started");
        board.update("a", "A", "research", "completed", "");
        board.update("b", "B", "coding", "completed", "");
        let rendered = board.render();
        assert!(
            rendered.contains("Workflow: feature-development (finished)"),
            "{rendered}"
        );
        board.update("b", "B", "coding", "failed", "no diff");
        let rendered = board.render();
        assert!(
            rendered.contains("Workflow: feature-development (incomplete)"),
            "{rendered}"
        );
    }

    #[test]
    fn task_board_shows_live_agent_progress() {
        let mut board = TaskBoard::default();
        board.update("api", "Build the API", "backend", "started", "");
        board.progress("api", "backend", 4, 9, 12_500, 61_000);
        let rendered = board.render();
        assert!(
            rendered.contains("agents ▸ backend: Build the API (4t·9c·61s)"),
            "{rendered}"
        );
        assert!(rendered.contains("4t 9c 12500tok 61s"), "{rendered}");
        // Progress on an unknown task introduces it as running instead of
        // being dropped.
        board.progress("docs", "documentation", 1, 1, 10, 1_000);
        assert_eq!(board.current().unwrap().title, "Build the API");
        assert_eq!(board.items["docs"].status, "running");
        board.update("api", "Build the API", "backend", "completed", "done");
        assert!(board.items["api"].status == "completed");
        assert!(board.agents_line().unwrap().contains("documentation"));
    }

    #[test]
    fn task_board_records_integration_and_artifacts() {
        let mut board = TaskBoard::default();
        board.update("api", "Build the API", "backend", "completed", "");
        board.set_integration("api", "conflict");
        board.add_artifact("api", "research", "found the routes");
        board.add_artifact("api", "test_result", "cargo test passes");
        let rendered = board.render();
        assert!(rendered.contains("[integration: conflict]"), "{rendered}");
        assert_eq!(board.items["api"].artifacts.len(), 2);
        // Unknown tasks never invent entries.
        board.add_artifact("ghost", "research", "x");
        board.set_integration("ghost", "integrated");
        assert!(!board.items.contains_key("ghost"));
    }

    #[test]
    fn task_board_syncs_from_a_plan() {
        let mut plan = Plan::new(
            "goal",
            vec![
                harmus_core::plan::PlanStep::new("first"),
                harmus_core::plan::PlanStep::new("second"),
            ],
        );
        plan.steps[0].agent = "research".into();
        plan.steps[1].agent = "coding".into();
        plan.dependencies = vec![harmus_core::plan::PlanDependency { from: 1, to: 0 }];
        plan.workflow = "custom".into();
        let mut board = TaskBoard::default();
        board.sync_plan(&plan);
        assert_eq!(board.items.len(), 2);
        assert_eq!(board.workflow, "custom");
        // The dependent step is blocked while its dependency is pending.
        assert_eq!(board.items["t2"].status, "blocked");
        assert!(board.render().contains("⊘ t2"), "{}", board.render());
    }

    #[test]
    fn task_board_clears_when_a_new_workflow_starts() {
        let mut board = TaskBoard::default();
        board.update("t1", "one", "research", "completed", "");
        board.set_workflow("first", "finished");
        board.set_workflow("second", "started");
        assert!(board.items.is_empty());
        assert_eq!(board.workflow, "second");
    }

    #[test]
    fn taking_a_queued_prompt_releases_the_borrow() {
        let ui = Ui::new();
        *ui.queued.borrow_mut() = Some("next".into());
        assert_eq!(ui.take_queued().as_deref(), Some("next"));
        assert!(ui.queued.try_borrow().is_ok());
        assert_eq!(ui.take_queued(), None);
    }

    #[test]
    fn clearing_a_running_turn_discards_late_events() {
        let ui = seeded_ui();
        ui.running.set(true);
        assert!(ui.begin_clear());
        assert!(!ui.accepts_events());
        ui.finish_discard();
        assert!(!ui.running.get());
        assert!(ui.accepts_events());
        assert!(ui.activity.borrow().is_none());
    }

    #[test]
    fn terminal_failures_have_actionable_hints() {
        let eio = opentui::Error::Io(std::io::Error::from_raw_os_error(5));
        let hint = terminal_failure_hint(&eio).expect("EIO has a hint");
        assert!(hint.contains("EIO"));
        assert!(hint.contains("ssh -t"));

        let not_a_tty = opentui::Error::Io(std::io::Error::from_raw_os_error(25));
        let hint = terminal_failure_hint(&not_a_tty).expect("ENOTTY has a hint");
        assert!(hint.contains("TTY"));

        let other = opentui::Error::Io(std::io::Error::from_raw_os_error(2));
        assert!(terminal_failure_hint(&other).is_none());
    }

    #[test]
    fn prompt_row_limit_grows_with_the_terminal() {
        for height in [4, 8, 9, 12, 24, 40] {
            let limit = prompt_row_limit(height, footer_layout(height));
            assert!(limit >= footer_layout(height).prompt_height);
            assert!(limit <= 8);
            assert!(
                height.saturating_sub(limit) >= 8 || limit == footer_layout(height).prompt_height
            );
        }
    }

    #[test]
    fn prompt_rows_count_logical_lines() {
        assert_eq!(prompt_row_count(""), 1);
        assert_eq!(prompt_row_count("one"), 1);
        assert_eq!(prompt_row_count("one\ntwo"), 2);
        assert_eq!(prompt_row_count("one\n"), 2);
        assert_eq!(prompt_row_count("one\ntwo\nthree\nfour"), 4);
    }

    #[test]
    fn tiny_layouts_keep_a_transcript_row_where_possible() {
        for height in 4..=24 {
            let layout = footer_layout(height);
            assert!(
                layout.footer_height < height,
                "height {height} left no transcript row: {layout:?}"
            );
        }
        for height in 5..=24 {
            let layout = footer_layout(height);
            assert!(
                height - layout.footer_height >= 2,
                "height {height} left only one transcript row: {layout:?}"
            );
        }
        assert_eq!(
            footer_layout(8),
            FooterLayout {
                prompt_height: 2,
                footer_height: 6,
                show_status: true,
                show_detail: true,
            }
        );
        assert_eq!(
            footer_layout(7),
            FooterLayout {
                prompt_height: 1,
                footer_height: 5,
                show_status: true,
                show_detail: true,
            }
        );
        assert_eq!(
            footer_layout(6),
            FooterLayout {
                prompt_height: 1,
                footer_height: 4,
                show_status: true,
                show_detail: false,
            }
        );
        assert_eq!(
            footer_layout(5),
            FooterLayout {
                prompt_height: 1,
                footer_height: 3,
                show_status: false,
                show_detail: false,
            }
        );
        assert_eq!(
            footer_layout(4),
            FooterLayout {
                prompt_height: 1,
                footer_height: 3,
                show_status: false,
                show_detail: false,
            }
        );
        assert_eq!(footer_layout(3).footer_height, 3);
        assert_eq!(footer_layout(2).footer_height, 2);
        assert_eq!(footer_layout(1).footer_height, 1);
    }

    #[test]
    fn clear_during_a_turn_discards_late_events() {
        let ui = seeded_ui();
        ui.running.set(true);

        assert!(ui.begin_clear());
        assert!(ui.discard.get());
        assert!(!ui.accepts_events());
        assert_eq!(ui.transcript.borrow().len(), 1, "only the banner survives");

        ui.finish_discard();
        assert!(!ui.discard.get());
        assert!(!ui.running.get());
        assert!(ui.accepts_events());
    }

    #[test]
    fn clear_while_idle_keeps_live_events() {
        let ui = seeded_ui();

        assert!(!ui.begin_clear());
        assert!(!ui.discard.get());
        assert!(ui.accepts_events());
        assert_eq!(ui.transcript.borrow().len(), 1);
    }
}
