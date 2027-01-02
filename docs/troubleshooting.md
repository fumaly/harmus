# Troubleshooting

Start with `harmus doctor`. It checks runtimes, binaries, the
terminal, the workspace, provider keys and plugins, runs an offline
mock turn, and never prints secret values. Add `--network` for one
real request to the model. If you report a bug, include the
`harmus version` output, the OS, the model id and the transcript
excerpt, with key-shaped text removed.

## The TUI does not start

- Not a TTY (`stdin and stdout must both be an interactive
  terminal`): run `harmus tui` from an interactive shell, use
  `ssh -t`, or use `harmus ask`.
- `TERM=dumb cannot address the screen`: set `TERM=xterm-256color`.
- Missing native library, from a source checkout: run
  `eval "$(sh scripts/fetch-opentui-native.sh)"` before `cargo build`.
  See [architecture.md](architecture.md#building-the-tui).
- `the terminal closed while Harmus was running` (EIO): the SSH or
  terminal session dropped. The session is saved; run `harmus tui
  --continue`.

## The model stops mid-answer

The response hit the output token limit and was cut off. Harmus asks
the model to continue; repeated truncation ends the turn with an
error naming the limit. Raise `maxOutputTokens`, narrow the request,
or switch model. See [models.md](models.md#truncated-responses).

## Provider errors

| Symptom | Check |
| --- | --- |
| authentication failed | the provider's key (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, ...) or its config key |
| endpoint not found | `providers.<name>.baseUrl`; it should end at the API root |
| rate limited | wait or switch models; Harmus retries rate limits with backoff |
| stream ended early | a transient drop, retried; if it persists check a proxy or VPN |
| Gemini safety stop | the prompt was blocked (`SAFETY`, `RECITATION`); revise it |

## A plugin is rejected

`harmus plugins validate <name>` prints the reason. Common cases: an
undeclared capability (`fetch`, `node:child_process`, or file writes
without `network: true`, `shell: true`, or a filesystem permission),
a tool name that collides with a built-in or another plugin, missing
`name`, semver `version`, or `apiVersion: "1"`, or a disabled plugin
(`harmus plugins enable <name>`). See [plugins.md](plugins.md).

## A path is refused

Tools resolve paths against the workspace and refuse one that
escapes it, including through a symlink. Move the file inside, or set
`workspace.allowOutside` when you mean to. `.harmusignore` and
`.gitignore` hide files from `glob`, `grep`, `ls` and automatic
context loading only; an explicit `read`, `edit` or `write` still
works. See [context-files.md](context-files.md#harmusignore).

## A context file is not loaded

Run `harmus context`. It lists loaded files with roles, sizes and
token estimates, and omitted files with a reason (`ignored by
.harmusignore`, `empty`, `cannot read: ...`). Context loads when the
session starts; start a new session or `/resume` after editing
`harmus.md`. See [context-files.md](context-files.md).

## Verification

- `harmus verify` reports when a check could not run (missing
  toolchain, no test command). That is not a pass; fix the
  environment first.
- `harmus evidence` says `unverified`: no check ran, or the record
  covers a different file set. Run `harmus verify <paths...>` on the
  files you changed; `harmus deliver` refuses an unverified tree.
- `harmus verify --repair` stops on a repeated failure,
  `repair.timeBudgetSecs`, `repair.maxAttempts`, or when no check
  ran. The message names the reason.

## Index, trace, checkpoints

- Stale index: `harmus index --diagnose`, then `harmus index
  --refresh`. Deleting `.harmus/index/repo-index.json` is safe.
- Odd turn: `harmus trace --session <id> --json` lists turns, tool
  calls, usage, task transitions and verification, redacted. No
  trace when `"observability": { "enabled": false }`.
  `harmus sessions show <id>` reconstructs the turn.
- Undo: `harmus checkpoint list`, then `harmus checkpoint restore
  --session <id>`; it refuses a file changed since. `--force` only
  after inspecting the conflicts.
