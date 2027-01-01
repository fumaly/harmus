# CLI reference

`harmus` is TypeScript on Bun. The engine it drives is the Rust
`harmus-core` (also a standalone CLI, see below).

```
harmus [command] [flags] [args]
```

## Top-level

| Command | What it does |
| --- | --- |
| *(none)* | launches the OpenTUI interactive interface |
| `tui [args…]` | same, args passed to `harmus-tui` (`--model`, `--cwd`, initial prompt) |
| `ask <prompt>` | one-shot agent request: full loop, tools, context, plugins |
| `run <prompt>` | alias of `ask` |
| `plan <prompt>` | structured plan without modifying files |
| `models [filter]` | model catalog grouped by provider; `local` subcommand filters local |
| `init` | scaffold `harmus.md`, `.harmus/`, `.harmusignore` |
| `context` | explain loaded markdown: roles, bytes, tokens, budget, omissions (`--render`, `--json`) |
| `sessions` | `list`, `show <id>`, `search <query>`, `resume <id>`, `rename <id> <name>`, `branch <id> [--name <name>]`, `delete <id>`, `stats <id>` |
| `plugins` | `list`, `info <name>`, `enable/disable <name>`, `validate [name]`, `config <name> [json]`, `create <name>`, `run <cmd> -- [args]` |
| `config` | show merged config; `get <key>`; `set <key> <value> [--global]` |
| `verify [paths…] [--repair] [--max-attempts n] [--json]` | run detected checks and tests; `--repair` runs a bounded fix loop; exits 1 on failure |
| `evidence [--session id] [--json]` | latest structured verification evidence |
| `deliver [paths…] [--commit --yes] [--review] [--json]` | prepare a commit proposal; commits only with explicit approval |
| `trace [--session id] [--json]` | structured execution timeline for a session |
| `review [--staged] [--focus text] [paths…]` | review changes without modifying files; exits 1 on high-severity findings |
| `checkpoint [list\|restore] [--session id] [--force]` | inspect or restore agent-generated changes |
| `map [--json]` | repository overview: languages, build, tests, entry points |
| `index [--refresh] [--inspect] [--diagnose] [--json]` | build, inspect, or diagnose the incremental repository index |
| `tasks [list\|show\|cancel\|retry] [--session id]` | inspect or change a session's task graph |
| `workflows [list\|show\|run]` | reusable engineering workflows |
| `skills [list\|show\|validate\|recommend\|usage\|approve\|disable\|enable]` | project and global skills |
| `memory [list\|search\|add\|correct\|verify\|diagnose\|forget\|prune]` | durable project memory |
| `agents [--json]` | agent roles with mode, model, budgets, and limits |
| `workspaces [list\|clean] [--json]` | isolated git worktrees per task and cleanup |
| `artifacts [--session id] [--json]` | structured facts the agents reported |
| `mcp [list] [--json]` | configured MCP servers, status, and discovered tools |
| `autonomy [--json]` | the active autonomy level and approval policy |
| `modes [--json]` | the development modes, their write scopes and tools, and the active strategy |
| `answer <question>` | grounded repository answer with file and line citations (`--json`) |
| `doctor` | environment report + offline self-test; `--report [path]` writes a redacted report |
| `version`, `help` | the obvious |

## Shared flags

| Flag | Meaning |
| --- | --- |
| `--model <id>` / `-m` | model for this invocation, any command |
| `--cwd <dir>` | working directory |
| `--quiet` | suppress event rendering (`ask`) |
| `--global` | operate on `~/.harmus/config.json` (`models --set`, `config set`) |

## Ask and plan flags

| Flag | Meaning |
| --- | --- |
| `--plan` | ask for a structured plan, then execute it |
| `--plan-only` | produce a plan without running tools |
| `--resume <id>` | continue an existing session |
| `--no-verify` | skip automatic verification after file changes |
| `--yes` / `-y` | approve shell commands without prompting |
| `--max-turns <n>` | cap model turns for this run |
| `--mode <name>` | development mode: `architect`, `coding`, `debug`, `review`, `research`, `refactor`, `test` |
| `--strategy <name>` | force an execution strategy: `direct`, `planned`, `orchestrated`, `research-first`, `verify-first` |
| `--json` | emit JSONL events plus a final result object |

Verification is reported separately from model claims. A turn that changed
files but failed its checks reports `verified: false`; a turn with no changes
reports `verified: null`. The final result also includes a `report` object
with the goal, changed files, commands, failed tool calls, verification, plan,
and remaining issues, plus a `report.audit` object whose `verdict` is `verified`,
`unverified`, `reported`, or `incomplete`. `harmus ask` exits 1 when that report
is unsuccessful. The chosen mode and strategy are reported in the run output;
see [modes.md](modes.md).

## Verify, evidence, and repair

```sh
harmus verify                      # detect and run the project's checks
harmus verify src/agent.rs         # note which paths changed (coverage)
harmus verify --repair             # fix failures within the bounded loop
harmus verify --repair --max-attempts 1
harmus verify --json               # report plus evidence record
```

Verification writes one structured record per attempt to
`.harmus/verification/<session>.jsonl`: the session, attempt, timestamp, duration,
the check plan, every command with its exit code, duration, kind, and a
redacted output excerpt, the files covered and changed, and `unverified` when
no check ran. The record is the source of truth for coverage; a record from a
different file set does not make the current tree verified.

`--repair` is opt-in. It reads the failure, extracts file:line locations and
the first meaningful error, and asks the agent, in the existing loop, for a
root-cause fix. It stops when:

- the same failure signature repeats (no identical retry),
- the wall-clock budget (`repair.timeBudgetSecs`) is spent,
- `repair.maxAttempts` is reached,
- no check ran (there is nothing to repair against).

After each attempt the working-tree diff is inspected; a repair that removed
tests or assertions, or added skip markers, is escalated instead of accepted.
Exit code is 1 while checks still fail.

```sh
harmus evidence                    # latest record, human readable
harmus evidence --session 20261227-abc --json
```

The RPC method `evidence` returns the same record; `evidence` is listed in the
capabilities reply.

## Delivery

```sh
harmus deliver                     # inspect the working tree and print a proposal
harmus deliver src/agent.rs        # name the files this session changed
harmus deliver --review            # include a model review before proposing
harmus deliver --commit --yes      # stage the proposed files and commit
```

`deliver` reports the branch, detached-HEAD/merge state, every changed file and
its status code, the diffstat, whether verification covers those files, and the
high-severity review findings. It builds a deterministic commit message (summary,
files, verification result) and never invents a claim.

The gate is conservative: it exits 1 when the tree is not ready,
refuses to commit unverified changes, never stages a file that was not named,
reports already-staged files instead of folding them in silently, and never
pushes, tags, or publishes. Pre-existing user edits are left alone.

## Trace

```sh
harmus trace                       # latest session
harmus trace --session 20261227-abc
harmus trace --json                # events plus a summary object
```

Tracing writes `.harmus/traces/<session>.jsonl`, one record per agent event:
turns, tool start/end with duration and success, token usage, tasks, subagents,
workflows, verification, compaction, artifacts, and notices. Fields are
truncated and every string is passed through secret redaction. The file rotates
at `observability.maxBytes` (default 8 MiB). Disable with
`"observability": { "enabled": false }`.

## Review

`harmus review` is read-only. It inspects the working-tree diff (or `--staged`),
runs deterministic checks, then one model pass using the review-routed model.
Findings include severity, file, location, category, reasoning, and a suggested
fix. A provider failure is reported in `note` and never discards deterministic
findings.

```
harmus review
harmus review --staged
harmus review src/agent.rs --focus "failure handling"
harmus review --json
```

## Checkpoints and restoration

Harmus snapshots a file before changing it. Checkpoints live in
`.harmus/checkpoints/<session>/`.

```
harmus checkpoint                       # list the latest session's checkpoints
harmus checkpoint list --session <id>
harmus checkpoint restore --session <id>  # refuses files changed after Harmus wrote them
harmus checkpoint restore --force         # only after inspecting conflicts
```

Restoration never runs destructive Git commands and never touches a file
Harmus did not record. User changes are left untouched when they conflict.
Checkpoints can be disabled with `"checkpoints": false`.

## Tasks

`harmus tasks` reads the task graph persisted in a session transcript. With no
`--session`, it uses the most recent session that has one. The listing shows
per-task status, role, attempts, isolated workspace, integration result, and
any validation rejection.

```sh
harmus tasks                          # steps, status, assignments, summary
harmus tasks show t2 --session 20261224-abc
harmus tasks cancel t2                # cancel one task
harmus tasks cancel                   # cancel the whole graph
harmus tasks retry t2                 # reset a failed task and grant an attempt
```

`cancel` and `retry` append the updated plan to the transcript, so the next
resume and the TUI see the same state. `--json` emits the plan object.
Cancelling a task blocks its dependents and leaves unrelated tasks alone.

## Workflows

```sh
harmus workflows                      # name, step count, description
harmus workflows show bug-investigation
harmus workflows run feature-development "add --dry-run" --yes
```

`run` requires approval unless `workflows.requireApproval` is false; `--yes`
grants it for one run. A workflow that writes files also needs
`subagents.enabled` and `subagents.allowImplementation`. The exit code is 1
when a task failed or a conflict was detected. `--json` emits task and
workflow events plus the final report. See [orchestration.md](orchestration.md).

## Skills

```sh
harmus skills                     # name, status, scope, description
harmus skills validate            # catalog diagnostics; exit 1 on errors
harmus skills recommend "fix a flaky test"
harmus skills usage               # uses and success rate per skill
harmus skills show rust-development
harmus skills approve my-skill    # activate a proposed skill
harmus skills disable my-skill
```

`validate` checks each skill and then the catalog: a dependency on a missing
skill, a dependency cycle, and a duplicate name across scopes are errors. A
skill that is not active cannot be executed, so a proposed skill cannot run
before approval. `recommend` ranks active skills by name, description, tags,
and `applies_to`; `usage` reads `.harmus/skills/usage.jsonl`. See
[skills.md](skills.md).

## Memory

```sh
harmus memory                              # all entries with ids and sources
harmus memory search "cargo test"          # scored matches
harmus memory add "..." --kind convention --scope project
harmus memory correct m-18f42d6604d9 "use cargo nextest"   # keeps the id
harmus memory verify m-18f42d6604d9        # refresh the verification time
harmus memory diagnose                     # duplicates, contradictions, stale, provenance, secrets
harmus memory forget m-18f42d6604d9
harmus memory prune                        # drop expired, unpinned entries
```

Kinds: `architecture`, `module`, `dependency`, `convention`, `command`,
`decision`, `issue`, `solution`, `note`. Scopes: `project`, `global`.
Credential-shaped text is refused on write and flagged by `diagnose` for older
records. `correct` records the new text and a correction time without changing
the id, so references stay valid. See [memory.md](memory.md).

## Agents and autonomy

```sh
harmus agents          # roles, modes, effective model, budgets, limits
harmus autonomy        # level, destructive policy, publishing rule
```

`harmus agents` also reports the delegation settings, the isolation and
parallel-write policy, the review gate, and configured MCP servers, so one
command answers "what is enabled right now". `--json` emits the same data.

Delegation is off by default. `subagents.enabled` turns it on;
`subagents.allowImplementation` additionally allows the roles that write;
`workspaces.parallelWrites` (with isolation) allows concurrent writes. See
[orchestration.md](orchestration.md), [workspaces.md](workspaces.md), and
[autonomy.md](autonomy.md).

## Workspaces and artifacts

```sh
harmus workspaces            # isolation mode, availability, tracked worktrees
harmus workspaces list       # same, explicit
harmus workspaces clean      # remove live worktrees and stale directories
harmus artifacts             # recent sessions with what the agents reported
harmus artifacts --session 20261226-abc --json
```

A workspace is a git worktree under `.harmus/worktrees/<task-id>`. Write tasks
use one when `workspaces.isolation` allows it; the change is integrated through
the checks described in [workspaces.md](workspaces.md). See
[orchestration.md](orchestration.md#agent-communication) for artifact kinds.

## MCP servers

```sh
harmus mcp                   # enabled state, servers, tool count, errors
harmus mcp list
harmus mcp --json
```

MCP is off until `mcp.enabled` is true and at least one server is configured.
A server that fails to start is reported without stopping the others. See
[mcp.md](mcp.md).

## Index

```sh
harmus index                 # incremental refresh, summary
harmus index --refresh       # rebuild from scratch
harmus index --inspect       # modules and symbols
harmus index --diagnose      # state, version, stale entries, partial marker
harmus index --json          # stats, files, edges, entry points, modules
```

The index is cached under `.harmus/index/repo-index.json` and reused by impact
analysis and the `project` tool. Unchanged files are reused, changed files are
re-parsed, and removed files are dropped. A file-budget hit marks the index
`partial`. A corrupt or version-mismatched index is reported and rebuilt
instead of breaking the command. Deleting the file is always safe; the next
run rebuilds it.

## Modes

```
harmus modes                 # every mode: write scope, tools, requirements
harmus modes --json          # {"active": "...", "modes": [...], "strategy": "..."}
harmus ask "..." --mode debug
```

Modes enforce behaviour, they do not just change the prompt: `architect`,
`review`, and `research` cannot write files, `test` may only write test files,
`debug` must run a command before its first edit, and `debug`, `refactor`, and
`test` must pass their checks before the task counts as complete. See
[modes.md](modes.md).

## Answer

```
harmus answer "where is authentication implemented?"
harmus answer "which tests cover branch_session?"
harmus answer "what could break if ModePolicy changes?" --json
```

Answers cite files and lines taken from the index and the source text, and say
so when nothing matches. See [repository-answers.md](repository-answers.md).

## Doctor

```
harmus doctor
harmus doctor --network
harmus doctor --report                 # writes .harmus/doctor-report.txt
harmus doctor --report ~/harmus.txt --redact-paths
```

`doctor` checks Bun and both Rust binaries (including their versions), whether
stdin and stdout are TTYs, `TERM`, workspace and agent-directory writability,
the resolved model and provider key presence, detected verification commands,
Git status, context files, skills, memory, the repository index, the autonomy
level, tools, plugins, and an offline mock agent and planning run. It never prints secret values. `--network` sends one short
request to the active model and reports latency or the provider's error.

The exit code is 1 when a required check fails. A missing TUI or a non-TTY
shell is a warning, because `ask`, `verify`, `review`, and `doctor` work
without a terminal.

`doctor` also reports the active mode and strategy, index health (stale,
missing, or partial entries, interrupted builds, quarantined files), and session
storage. `--report` writes a plain-text report to the given path (default
`.harmus/doctor-report.txt`); secrets are redacted with the same rules the trace
writer uses, and `--redact-paths` replaces the home and project paths with
placeholders. The report is written locally and never uploaded.

## Models

```
harmus models                        # full catalog, grouped
harmus models ollama                 # one provider
harmus models --set ollama/llama3.3          # project default (.harmus/settings.json)
harmus models --set-global anthropic/claude-sonnet-4-5-20250929
harmus models local                  # local runtimes only
```

## Config

Files, in merge order (later wins):

1. `~/.harmus/config.json` (global)
2. `.harmus/settings.json` (project)
3. env: `HARMUS_MODEL`, `HARMUS_PROVIDER`, `HARMUS_MAX_TURNS`,
   `HARMUS_BIN_DIR`, `HARMUS_REPO_DIR`, `HARMUS_HOME`, and
   `HARMUS_<PROVIDER>_API_KEY` aliases

Fields:

```json
{
	"model": "anthropic/claude-sonnet-4-5-20250929",
	"defaultProvider": null,
	"confirmBash": false,
	"maxTurns": 48,
	"turnTimeout": 1800,
	"checkpoints": true,
	"verify": {
		"auto": true,
		"commands": [],
		"testCommands": [],
		"timeoutSecs": 900
	},
	"routing": {
		"planning": null,
		"implementation": null,
		"review": null,
		"summarization": null
	},
	"subagents": {
		"enabled": false,
		"maxDelegations": 2,
		"maxSteps": 12,
		"allowImplementation": false
	},
	"providers": {
		"my-host": { "baseUrl": "https://…/v1", "apiKey": "…", "kind": "openai" }
	}
}
```

`harmus config set confirmBash true` makes `bash` tool calls wait for
approval in hosts that support it.

`routing` is optional. Any unset role uses the session or default model, so a
single-model configuration stays valid. `turnTimeout` is per turn; `0` disables
the deadline.

`autonomy` is `assisted`, `supervised` (default), or `trusted`;
`security.autonomy` is accepted as well and takes precedence. Subagents and
workflows that write files are disabled by default. See
[autonomy.md](autonomy.md), [skills.md](skills.md), and [memory.md](memory.md).

## harmus-core (the Rust engine, standalone)

```
harmus-core rpc                    # stdio JSON-RPC server (used by the TS CLI)
harmus-core ask <prompt> [--model id] [--cwd dir] [--json] [--max-turns n] [--resume id] [--verify]
harmus-core plan <goal> [--model id] [--cwd dir] [--json]
harmus-core verify [paths...] [--repair] [--max-attempts n] [--cwd dir] [--json]
harmus-core evidence [--session id] [--cwd dir] [--json]
harmus-core deliver [paths...] [--commit --yes] [--review] [--cwd dir] [--json]
harmus-core trace [--session id] [--cwd dir] [--json]
harmus-core review [--staged] [--focus text] [paths...]
harmus-core checkpoint [list|restore] [--session id] [--force]
harmus-core map [--json]
harmus-core index [--refresh] [--inspect] [--diagnose] [--json] [--cwd dir]
harmus-core tasks [list|show|cancel|retry] [--session id] [--cwd dir]
harmus-core workflows [list|show|run <name> <goal>] [--yes] [--json]
harmus-core skills [list|show|validate|recommend|usage|approve|disable|enable] [--json]
harmus-core memory [list|search|add|correct|verify|diagnose|forget|prune] [--json]
harmus-core agents [--json]
harmus-core autonomy [--json]
harmus-core git [status|diff|summary] [--cwd dir]
harmus-core models [--provider id]
harmus-core tools
harmus-core context [--cwd dir] [--render] [--json]
harmus-core sessions [list|show|search|rename|branch|delete] [--cwd dir]
harmus-core modes [--json]
harmus-core answer "<question>" [--json]
harmus-core doctor-report [path] [--redact-paths]
harmus-core doctor
harmus-core version
```

`harmus-core ask --json` emits JSONL events, handy for scripting and
testing the engine without the TS layer.

## harmus-tui (the OpenTUI interface, standalone)

```
harmus-tui [--model provider/model] [--cwd dir] [--resume id | --continue] [initial prompt]
harmus-tui version
```

Inside the TUI:

| Key / command | Action |
| --- | --- |
| `Esc` / `Ctrl+C` | cancels a running turn; clears a draft or an active search; quits when idle. A second Esc quits immediately once cancellation starts |
| `Enter` / `Shift+Enter` | send / insert a newline |
| `Ctrl+P` / `Ctrl+N` | previous / next input history entry |
| `PageUp` / `PageDown` | scroll the transcript one page; typing keeps the current position |
| `Home` / `End` | jump to the top or bottom when the prompt is empty |
| Mouse wheel | scroll the transcript when the pointer is above the prompt |
| `Ctrl+O` | expand or collapse tool output |
| `Ctrl+L` | repaint the transcript |
| `/help` | command list |
| `/model <id>` | switch model mid-session |
| `/mode [name]` | show or switch the development mode for this session |
| `/answer <question>` | grounded repository answer with file:line citations |
| `/context` | list loaded context files |
| `/status` | session, model, token usage, context percentage |
| `/compact` | compact the conversation now |
| `/sessions` | list saved sessions |
| `/resume <id>` | resume a saved session |
| `/branch [name]` | fork the current session and continue on the branch |
| `/summary` | show the last task report |
| `/git` | working-tree summary |
| `/diff [path]` | show the current diff with added/removed coloring |
| `/review` | run a read-only review and show findings |
| `/checkpoint [restore]` | inspect checkpoints or restore agent changes |
| `/verify` | run the project's checks and record evidence |
| `/evidence` | latest verification record with commands and exit codes |
| `/trace` | structured timeline of this session's events |
| `/deliver` | prepare a commit proposal; committing stays in the CLI |
| `/project` | languages, tooling, index state, memory and skill counts, verification state |
| `/skills [task]` | list skills and usage, or recommend one for a task |
| `/memory [diagnose]` | inspect project memory or its quality checks |
| `/find <text>` | search user and assistant messages, jump to the first match, and highlight matches; `/find next` and `/find prev` step through matches, and `/find clear` ends the search and restores the previous position. Quote the query to search for a reserved word |
| `/clear` | clear the transcript view; cancels a running turn first |

The TUI stays interactive while a turn runs. The status line reports the
current state (planning, generating, running a tool, waiting for approval,
verifying, cancelling, ready, cancelled, failed), the model, the context
percentage, the active mode, the execution strategy, token usage, and plan
progress, and the prompt keeps accepting input. Responses stream into a transcript viewport that follows new
output until you scroll up; while scrolled, the status line shows the visible
row range and streaming output does not move the view. Sending a message or
pressing End returns to the bottom. `/find` jumps to the first match, highlights
matching text, and `/find clear` restores the previous scroll position.
Resizing the terminal reflows the layout and re-renders the transcript.
Terminal raw mode and the cursor are restored after a normal exit, a
cancellation, and errors.
| `/quit` | leave |

## Terminal troubleshooting

The TUI needs an interactive terminal on both stdin and stdout. Harmus checks
this before initializing OpenTUI and exits with code 2 plus an explanation
when it is not available.

- `stdin and stdout must both be an interactive terminal (TTY)`: input or
  output is a pipe, a supervisor started the process without a PTY, or an SSH
  session did not allocate one. Use `ssh -t`, run from a normal shell, or use
  `harmus ask`.
- `terminal session failed ... output transport failed (EIO, errno 5)`:
  the terminal or SSH connection closed while the TUI was running. The
  session is saved; reconnect and run `harmus tui --continue`. The PTY
  disappeared; this is not a rendering bug.
- `ENOTTY (errno 25)`: stdin or stdout is a pipe, or a PTY whose master has
  closed. Allocate a PTY and retry.
- Garbled output after an abnormal kill: run `stty sane` and `reset`. Harmus
  restores raw mode and the cursor after a normal exit, a cancellation, and
  errors.
- `TERM=dumb`: set `TERM=xterm-256color` (or the value your terminal reports).
- `harmus doctor` reports the terminal size and whether both streams are TTYs.

Compatibility is tested with an allocated PTY. A headless container without
`/dev/ptmx` cannot run the full-screen TUI; `harmus ask` remains available.

## Environment variables (full list)

| Var | Purpose |
| --- | --- |
| `HARMUS_MODEL` | default model |
| `HARMUS_PROVIDER` | default provider for bare model names |
| `HARMUS_MAX_TURNS` | agent loop cap |
| `HARMUS_TURN_TIMEOUT` | per-turn deadline in seconds (`0` disables) |
| `HARMUS_PLANNING_MODEL` | routed model for planning |
| `HARMUS_IMPLEMENTATION_MODEL` | routed model for implementation |
| `HARMUS_REVIEW_MODEL` | routed model for review |
| `HARMUS_SUMMARIZATION_MODEL` | routed model for compaction |
| `HARMUS_SUBAGENTS` | `1` enables experimental subagents |
| `HARMUS_SUBAGENTS_ALLOW_IMPLEMENTATION` | `1` allows implementation subagents |
| `HARMUS_BIN_DIR` | where the harmus binaries live |
| `HARMUS_REPO_DIR` | source checkout (for the launcher) |
| `HARMUS_HOME` | override `~` for the global dir |
| `HARMUS_QUIET` | silence the TUI launcher banner |
| `OLLAMA_HOST` | local runtime address (also `HARMUS_OLLAMA_HOST`) |
| `HARMUS_LOCAL_BASE_URL` | LM Studio / llama.cpp server base |
| provider keys | see docs/models.md |

Inside `bash` tool calls, the model can see: `HARMUS_SESSION_ID`,
`HARMUS_MODEL`, `HARMUS_CWD`.
