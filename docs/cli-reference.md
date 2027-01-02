# CLI reference

Every `harmus` command and flag, the standalone Rust binaries, the
settings keys and the environment variables. Install channels and
updates are in [install.md](install.md).

```
harmus [command] [flags] [args]
```

## Commands

| Command | What it does |
| --- | --- |
| *(none)*, `tui [args…]` | launch the interactive TUI; args pass to `harmus-tui` |
| `ask <prompt>`, `run <prompt>` | one-shot agent request with tools, context and plugins |
| `plan <prompt>` | `ask --plan-only` |
| `connect [--port <n>] [--lan] [--no-open] [--json] [--cwd <dir>]` | serve the web app locally and pair it with this agent; prints a one-time URL for https://app.harmus.sh. See [connect.md](connect.md) |
| `models [filter]` | catalog grouped by provider; `info <id>`, `test <id>`, `--set <id>`, `--set-global <id>`, `local` |
| `init` | scaffold `harmus.md`, `.harmus/`, `.harmusignore` |
| `context` | loaded markdown: roles, bytes, tokens, omissions (`--render`, `--json`) |
| `sessions` | `list`, `show <id>`, `search <query>`, `resume <id> [prompt]`, `rename <id> <name>`, `branch <id> [--name <name>]`, `delete <id>`, `stats <id>` |
| `plugins` | `list`, `info <name>`, `enable`/`disable <name>`, `validate [name]`, `config <name> [json]`, `create <name>`, `run <cmd> -- [args]` |
| `config` | show merged settings; `get <key>`; `set <key> <value> [--global]` |
| `modes` | the modes and their rules; `--json` prints `{active, modes, strategy}`. See [modes.md](modes.md) |
| `answer <question>` | repository answer with file:line citations; `--json`. See below |
| `verify [paths…]` | run detected checks; `--repair`, `--max-attempts <n>`, `--json` |
| `evidence` | latest verification record; `--session <id>`, `--json` |
| `deliver [paths…]` | commit proposal; `--commit --yes`, `--review`, `--message`, `--json` |
| `trace` | event timeline for a session; `--session <id>`, `--json` |
| `review [paths…]` | read-only review; `--staged`, `--focus <text>`, `--json` |
| `checkpoint` | `list` (default) or `restore`; `--session <id>`, `--force` |
| `map` | repository overview; `--json` |
| `index` | build the index; `--refresh`, `--inspect`, `--diagnose`, `--json` |
| `tasks` | `list`, `show <id>`, `cancel [id]`, `retry <id>`; `--session <id>` |
| `workflows` | `list`, `show <name>`, `run <name> <goal>`; `--yes`, `--json`. See [agents.md](agents.md) |
| `agents` | agent roles, models, limits; `--json` |
| `workspaces` | `list` (default), `clean`; `--json` |
| `artifacts` | what the agents reported; `--session <id>`, `--json` |
| `mcp` | `list` (default): servers, status, tools; `--json`. See [agents.md](agents.md) |
| `skills` | `list`, `show`, `validate`, `recommend`, `usage`, `approve`, `disable`, `enable`. See [agents.md](agents.md) |
| `memory` | `list`, `search`, `add`, `correct`, `verify`, `diagnose`, `forget`, `prune`; `--kind`, `--scope`. See [agents.md](agents.md) |
| `autonomy` | active autonomy level and approval policy; `--json` |
| `doctor` | environment report; `--network`, `--report [path]`, `--redact-paths` |
| `update` | `--check` (default), `--yes`, `--version x.y.z`, `--channel stable\|preview`, `--rollback`, `--status`, `--json`. See [install.md](install.md) |
| `version`, `help` | print the version; print the command list |

## Flags

| Flag | Applies to | Meaning |
| --- | --- | --- |
| `--model <id>` / `-m` | `ask`, `run`, `plan`, `verify`, `review`, `tui`, `doctor` | model for this invocation |
| `--cwd <dir>` | most commands | working directory |
| `--quiet` / `-q` | `ask`, `run`, `plan` | suppress event rendering |
| `--json` | see the table above | machine-readable output |
| `--plan` | `ask`, `run` | plan first, then execute the plan |
| `--plan-only` | `ask`, `run` | produce a plan, run no tools |
| `--resume <id>` / `-r` | `ask`, `run`, `plan` | continue a saved session |
| `--no-verify` | `ask`, `run`, `plan` | skip automatic verification |
| `--yes` / `-y` | `ask`, `run`, `plan`, `workflows run`, `deliver` | approve commands without prompting |
| `--max-turns <n>` | `ask`, `run`, `plan` | cap model turns |
| `--mode <name>` | `ask`, `run`, `plan` | `architect`, `coding`, `debug`, `review`, `research`, `refactor`, `test` |
| `--strategy <name>` | `ask`, `run`, `plan` | `direct`, `planned`, `orchestrated`, `research-first`, `verify-first` |
| `--global` | `config set` | write `~/.harmus/config.json` instead of `.harmus/settings.json` |

A non-TTY `ask` refuses commands that need approval; rerun with `--yes`.

## `ask` output and exit code

`--json` prints one JSON object per event, then a `done` object with
`turns`, `toolCalls`, `usage`, `verified`, `verification`, `changes`,
`plan`, `report`, `git`, `session`. `report.audit.verdict` is
`verified`, `unverified`, `reported` or `incomplete` (see
[modes.md](modes.md#completion-verdict)). Exit code is 1 when
`verified` is false or `report.success` is false, 130 when cancelled.

## Verify, evidence, deliver

```sh
harmus verify src/agent.rs         # run the checks for those paths
harmus verify --repair --max-attempts 1
harmus deliver src/agent.rs         # proposal only
harmus deliver --commit --yes      # stage the named files and commit
```

`verify` writes a record per attempt to
`.harmus/verification/<session>.jsonl`. A record from a different file
set leaves the current tree `unverified`. `--repair` asks the agent
for a root-cause fix and stops on a repeated failure,
`repair.timeBudgetSecs`, `repair.maxAttempts`, or when no check ran.
`deliver` stages only the paths you name, never pushes, and exits 1
when the tree is not ready.

## Trace, review, checkpoints

```sh
harmus trace --session <id>        # .harmus/traces/<session>.jsonl
harmus review --staged --focus "failure handling"
harmus checkpoint list --session <id>
harmus checkpoint restore --session <id> [--force]
```

Tracing rotates at `observability.maxBytes` (default 8 MiB) and is off
with `"observability": { "enabled": false }`. `"checkpoints": false`
disables checkpoints. `review` exits 1 on high-severity findings.

## Models

`harmus models` lists the catalog grouped by provider; `info <id>`,
`test <id>`, `--set <id>` (project), `--set-global <id>` (global),
and `local` (Ollama, LM Studio). See [models.md](models.md).

## Doctor

```sh
harmus doctor
harmus doctor --network             # one real request to the active model
harmus doctor --report [path]       # redacted text report, default .harmus/doctor-report.txt
```

Exit code is 1 when a required check fails; a missing TUI or a
non-TTY shell is a warning.

## Repository answers

`harmus answer "<question>"` and TUI `/answer <question>` read the
repository index and source text locally, with no model call.

| Question shape | Kind |
| --- | --- |
| "where is X implemented/defined?" | `where` |
| "which modules depend on X?" | `dependents` |
| "which tests cover X?" | `tests` |
| "what could break if X changes?" | `impact` |
| "what happens when X is called?" | `call-flow` |

Anything else is treated as `where`. Citations are ranked: a
declaration from the index, then a code reference, then a mention in
a comment or doc string. When no declaration exists the source is
scanned for whole-word references, at most 4,000 files per question.
Every line number comes from reading the file; when nothing matches
the answer says so (`Sources: none found` and a note) instead of
guessing. `--json` prints `question`, `kind`, `subjects`, `citations`
(`path`, `line`, `snippet`, `reason`), `related`, `notes`; the exit
code is 1 when nothing is found.

## Settings

Merged in this order, later wins: `~/.harmus/config.json`, then
`.harmus/settings.json`, then environment variables.

```json
{
	"model": "anthropic/claude-sonnet-4-5-20250929",
	"confirmBash": false,
	"maxTurns": 48,
	"turnTimeout": 3600,
	"checkpoints": true,
	"autonomy": "supervised",
	"mode": "coding",
	"verify": { "auto": true, "commands": [], "testCommands": [], "timeoutSecs": 300 },
	"repair": { "enabled": false, "maxAttempts": 2, "timeBudgetSecs": 900 },
	"observability": { "enabled": true, "maxBytes": 8388608 },
	"routing": { "planning": null, "implementation": null, "review": null, "summarization": null },
	"subagents": { "enabled": false, "allowImplementation": false },
	"workflows": { "enabled": true, "requireApproval": true },
	"mcp": { "enabled": false, "servers": [] },
	"providers": {
		"my-host": { "baseUrl": "https://…/v1", "apiKey": "…", "kind": "openai" }
	}
}
```

`harmus config set confirmBash true` makes `bash` calls wait for
approval. `routing` roles fall back to the session model when null.
`turnTimeout` is per turn in seconds; `0` disables the deadline.
`autonomy` is `assisted`, `supervised` (default) or `trusted`;
`security.autonomy` also works and wins. Subagents and parallel
writes are off by default; see [agents.md](agents.md).

## `harmus-core` (standalone engine)

```
harmus-core rpc                    # stdio JSON-RPC server
harmus-core ask <prompt> [--model id] [--cwd dir] [--json] [--max-turns n] [--plan] [--resume id] [--yes] [--no-verify]
harmus-core plan <goal> [--model id]
harmus-core verify [paths...] [--repair] [--max-attempts n] [--json]
harmus-core evidence [--session id] [--json]
harmus-core deliver [paths...] [--commit --yes] [--review] [--json]
harmus-core trace [--session id] [--json]
harmus-core review [--staged] [--focus text] [paths...]
harmus-core checkpoint [list|restore] [--session id] [--force]
harmus-core map [--json]
harmus-core index [--refresh] [--inspect] [--diagnose] [--json]
harmus-core tasks [list|show|cancel|retry] [--session id]
harmus-core workflows [list|show|run <name> <goal>] [--yes] [--json]
harmus-core skills [list|show|validate|recommend|usage|approve|disable|enable] [--json]
harmus-core memory [list|search|add|correct|verify|diagnose|forget|prune] [--json]
harmus-core agents [--json]
harmus-core workspaces [list|clean] [--json]
harmus-core artifacts [--session id] [--json]
harmus-core mcp [list] [--json]
harmus-core autonomy [--json]
harmus-core modes [--json]
harmus-core answer "<question>" [--json]
harmus-core git [status|diff|summary] [--cwd dir]
harmus-core models [--provider id]
harmus-core tools
harmus-core context [--cwd dir] [--render] [--json]
harmus-core sessions [list|show|search|rename|branch|delete|stats] [--cwd dir]
harmus-core version
```

`harmus-core ask --json` emits JSONL events. `harmus-core update`
takes the same flags as `harmus update`.

## `harmus-tui` (standalone TUI)

```
harmus-tui [--model provider/model] [--cwd dir] [--resume id | --continue] [initial prompt]
harmus-tui version
```

| Key / command | Action |
| --- | --- |
| `Enter` | send; `Shift+Enter` or `Ctrl+J` inserts a newline |
| `Ctrl+P` / `Ctrl+N` | previous / next input history entry |
| `PageUp` / `PageDown` | scroll the transcript one page |
| `Home` / `End` | top or bottom when the prompt is empty |
| `Ctrl+O` / `/expand` | expand or collapse tool output |
| `Ctrl+L` | repaint the transcript |
| `Ctrl+G` / `/git` | working-tree summary |
| `Esc` / `Ctrl+C` | cancel a running turn; clear a draft or search; quit when idle |
| `/quit` | leave |
| `/help` | command list |
| `/model [id]` | show or switch the model |
| `/mode [name]` | show or switch the development mode |
| `/connect` | start the local server and show the pairing link for app.harmus.sh; `/connect stop` stops it. See [connect.md](connect.md) |
| `/plan [goal]` | show the plan, or produce one without tools |
| `/tasks`, `/pause`, `/continue`, `/cancel <task>` | task board; hold or continue scheduling; cancel one task |
| `/agents`, `/workspaces`, `/artifacts` | roles, isolated worktrees, agent reports |
| `/workflow [list\|show\|run]` | inspect or run a workflow |
| `/verify`, `/evidence`, `/trace` | run checks; latest record; event timeline |
| `/deliver` | commit proposal; committing stays in the CLI |
| `/update [yes\|rollback]` | check for, install, or revert a release |
| `/project` | languages, tooling, index, memory and session overview |
| `/skills [task]`, `/memory [diagnose]` | skills; project memory |
| `/answer <question>` | repository answer with file:line citations |
| `/compact` | compact the conversation now |
| `/context`, `/status` | loaded context files; session, model, usage |
| `/sessions`, `/resume <id>` | list saved sessions; resume one |
| `/branch [name]` | fork the session and continue on the branch |
| `/summary <text>` | set or show the persistent task summary |
| `/diff [path]` | changes made this session |
| `/review` | read-only review of current changes |
| `/checkpoint [restore]` | list or restore agent changes |
| `/find <text>`, `/find next`, `/find prev`, `/find clear` | search the conversation; quote the text to search for a reserved word |
| `/clear` | clear the transcript view; cancels a running turn first |

## Terminal troubleshooting

The TUI needs an interactive terminal on both stdin and stdout and
exits with code 2 before starting OpenTUI when it has none.

- Not a TTY: run `harmus tui` from a shell, use `ssh -t`, or use
  `harmus ask`.
- `terminal session failed ... (EIO, errno 5)`: the terminal or SSH
  connection closed. The session is saved; run `harmus tui
  --continue`.
- `ENOTTY (errno 25)`: stdin or stdout is a pipe. Allocate a PTY.
- Garbled output after a kill: run `stty sane` and `reset`.
- `TERM=dumb`: set `TERM=xterm-256color`.

## Environment variables

| Var | Purpose |
| --- | --- |
| `HARMUS_MODEL` | default model |
| `HARMUS_PROVIDER` | provider for bare model names |
| `HARMUS_MODE`, `HARMUS_STRATEGY` | default mode; forced strategy |
| `HARMUS_MAX_TURNS` | agent loop cap |
| `HARMUS_TURN_TIMEOUT` | per-turn deadline in seconds (`0` disables) |
| `HARMUS_CONTEXT_WINDOW` | context window override |
| `HARMUS_PLANNING_MODEL` ... `HARMUS_SUMMARIZATION_MODEL` | `routing` roles: also `HARMUS_IMPLEMENTATION_MODEL`, `HARMUS_REVIEW_MODEL` |
| `HARMUS_SUBAGENTS`, `HARMUS_SUBAGENTS_ALLOW_IMPLEMENTATION` | `1` enables subagents; implementation roles |
| `HARMUS_MCP`, `HARMUS_PARALLEL_WRITES` | `1` enables MCP; concurrent writes |
| `HARMUS_ALLOW_OUTSIDE_WORKSPACE`, `HARMUS_ALLOW_DESTRUCTIVE` | `1` lifts the workspace path boundary; destructive approval |
| `HARMUS_BIN_DIR`, `HARMUS_REPO_DIR` | where to find the Rust binaries; source checkout |
| `HARMUS_HOME` | overrides `~` for the global directory |
| `HARMUS_QUIET` | silences the TUI launcher banner |
| `HARMUS_UPDATE` | `0` or `off` disables update checks |
| `OLLAMA_HOST`, `HARMUS_OLLAMA_HOST` | local runtime address |
| `HARMUS_LOCAL_BASE_URL` | LM Studio / llama.cpp server base |
| `HARMUS_ANTHROPIC_BASE_URL`, `HARMUS_OPENAI_BASE_URL` | override the provider endpoint |
| provider keys | `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `GEMINI_API_KEY`, `OPENROUTER_API_KEY`, `GROQ_API_KEY`, `DEEPSEEK_API_KEY`, `MISTRAL_API_KEY`, `XAI_API_KEY`, `TOGETHER_API_KEY`, `FIREWORKS_API_KEY`; see [models.md](models.md) |

Provider variables are read as `HARMUS_<NAME>` first, then `<NAME>`.
Inside `bash` tool calls the model sees `HARMUS_SESSION_ID`,
`HARMUS_MODEL`, `HARMUS_CWD`, `HARMUS_TASK_ID`.
