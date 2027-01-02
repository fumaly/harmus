# Architecture

How Harmus is put together: three layers, the JSON-RPC wire between
the TypeScript CLI and the Rust engine, where state lives on disk, and
how to build the TUI.

## Layers

| Layer | Path | Holds |
| --- | --- | --- |
| CLI | `packages/harmus` (TypeScript on Bun) | command routing, settings commands, model catalog, plugin runtime |
| TUI | `crates/harmus-tui` (Rust on OpenTUI) | the interactive interface; links `harmus-core` as a library |
| Engine | `crates/harmus-core` (Rust) | agent loop, tools, sessions, context files, ignore rules, providers |

The TUI links the engine directly and runs agent turns on worker
threads. The CLI spawns `harmus-core rpc` and talks to it over stdio.

## JSON-RPC boundary

The CLI starts one `harmus-core rpc` process per command and sends
JSON-RPC 2.0, one JSON object per line. Requests the CLI sends:

| Method | Params | Purpose |
| --- | --- | --- |
| `initialize` | `{cwd}` | versions, agent dir, capabilities |
| `shutdown` | | clean exit |
| `models.list` | `{provider?, query?}` | provider catalogs and local models |
| `model.info` | `{model}` | one model's capabilities |
| `provider.test` | `{model}` | one short request to a provider |
| `modes.list` | `{cwd}` | every mode's resolved policy |
| `context.load` | `{cwd}` | loaded context files and omitted files |
| `config.get` | `{cwd}` | merged settings |
| `tools.list` | | built-in tool specs |
| `repo.answer` | `{cwd, question}` | repository answer with citations |
| `git.summary` | `{cwd}` | working-tree summary |
| `session.create` / `session.resume` | `{cwd, id?, model?, tools?}` | start or reopen a session; `tools` registers plugin tools |
| `session.send` | `{sessionId, text, cwd, verify?, maxTurns?, mode?, strategy?}` | run one request through the loop |
| `session.plan` | `{sessionId, text, cwd}` | produce a plan, no tools |
| `session.stats` | `{sessionId}` | usage counters |
| `session.list` / `session.load` | `{cwd}` / `{path}` | saved sessions and transcripts |
| `session.search` / `rename` / `delete` / `branch` | `{cwd, id, ...}` | session management |

`rpc.rs` accepts more methods (tasks, workflows, skills, memory, MCP,
checkpoints, evidence, review). The CLI reaches those through the
standalone `harmus-core` commands instead of the bridge.

Core to client:

- `harmus/event` notification, params `{sessionId, event}`: the agent
  stream. `event.type` is one of `turn_start`, `text_delta`,
  `tool_start`, `tool_end`, `turn_end`, `usage`, `plan`, `compaction`,
  `verification`, `subagent`, `task`, `task_progress`, `workflow`,
  `artifact`, `integration`, `mode`, `strategy`, `notice`.
- `harmus/externalTool` request, params `{sessionId, name, input}`:
  a plugin tool call. The client replies `{output, error}`. The loop
  blocks until then, at most 300 s.
- `harmus/approval` request, params `{sessionId, command, reason,
  detail}`: a destructive command needs consent. The client replies
  `{approved}`; no reply within 120 s counts as a denial.

Each request runs on its own thread (`serve` in `rpc.rs`), so replies
arrive in any order and two requests in one batch may run at the same
time. Do not rely on the order of independent calls: wait for one
reply before sending one that depends on it. Notifications (a
message with a method and no id) are ignored.

## Plugins

Plugins are TypeScript, so they run in the CLI process. For every
`harmus ask`, `run` or `plan` the CLI:

1. scans `.harmus/plugins`, `~/.harmus/plugins` and `node_modules`
   (packages whose `package.json` has the `harmus-plugin` keyword);
2. validates each plugin (`plugins/loader.ts`) and skips invalid or
   disabled ones, printing the reason on stderr;
3. sends the enabled plugins' tool specs in `tools` on
   `session.create` or `session.resume`;
4. registers one executor per tool on the bridge (`bindToBridge`).

When the core sends `harmus/externalTool`, the bridge runs the
executor and returns `{output, error}`. Plugin `onEvent` hooks
receive every `harmus/event`. See [plugins.md](plugins.md).

## State on disk

Harmus writes under `.harmus/` in the project root. The CLI, the TUI
and `harmus connect` use the same store.

| Path | Contents |
| --- | --- |
| `settings.json` | project settings, merged over `~/.harmus/config.json` |
| `sessions/<id>.jsonl` | one transcript per session |
| `checkpoints/<session>/` | file copies taken before a tool writes |
| `verification/<session>.jsonl` | verification records |
| `traces/<session>.jsonl` | one record per agent event; rotates at `observability.maxBytes` |
| `index/repo-index.json` | the repository index |
| `worktrees/<task-id>` | isolated git worktrees |
| `plugins/`, `plugins.json` | project plugins and their enabled state |
| `skills/`, `memory.jsonl` | project skills and memory |

A transcript is named `<compact date>-<short id>.jsonl`. It starts
with a header record `{type: "session", id, createdAt, cwd, model,
version, product}` and is append-only after that. Record types:
`message`, `usage`, `plan`, `compact`, `meta` (rename), `summary`,
`task`, `change`, `notice`, `verification`, `resumed`,
`orchestration`, `orchestration_pause`, `orchestration_resume`,
`branch`. See [sessions.md](sessions.md).

`session.branch` writes a new transcript: a fresh header with its own
id plus `parent` and `branchedFrom`, the source's records in order,
and a trailing `branch` record. The source file is only read.

## Building the TUI

`harmus-tui` depends on the `opentui` crate (0.9.18), which links
OpenTUI's native renderer. The native library is not in the repo, and
`opentui-sys` fails to build unless `OPENTUI_LIB_DIR` points at it:

```sh
eval "$(sh scripts/fetch-opentui-native.sh)"   # exports OPENTUI_LIB_DIR
cd crates && cargo build
```

The script downloads the build for your platform from OpenTUI's
GitHub release into `crates/opentui-native/`.

Before OpenTUI starts, `harmus-tui` checks that stdin and stdout are
TTYs and exits with code 2 when they are not. `harmus-tui version`
and `--help` need no TTY.

## Related pages

- [agents.md](agents.md): task graph, delegation, workflows, MCP,
  skills, memory, approvals
- [context-files.md](context-files.md): which markdown files load
- [connect.md](connect.md): pairing a running session with the web app
- [install.md](install.md): install channels and updates
