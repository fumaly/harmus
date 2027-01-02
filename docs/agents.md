# Agents, workspaces, MCP, skills and memory

This page covers agent roles and task graphs, isolated worktrees,
autonomy levels, MCP servers, skills and project memory. Settings
go in `~/.harmus/config.json` or `.harmus/settings.json`; see
[cli-reference.md](cli-reference.md) for commands.

## Agents and task graphs

A role is a tool set, a write policy, and optional model and budget
overrides for one subagent run. `harmus agents` lists every role
with its mode, model and limits; `/agents` does the same in the TUI.

| Role | Mode | Tools |
| --- | --- | --- |
| `research`, `planning`, `architecture`, `review`, `security` | read-only | `read`, `glob`, `grep`, `ls`, `find_symbol`, `git`, `project` |
| `coding`, `frontend`, `backend`, `testing`, `debugging` | writes | read-only set plus `write`, `edit`, `apply_patch`, `bash`, `diagnostics`, `test`, `verify` |
| `documentation` | writes | `read`, `write`, `edit`, `apply_patch`, `glob`, `grep`, `ls`, `git`, `project`; no shell |

### Per-role configuration

```json
{ "agents": {
  "coding": { "model": "openai/gpt-5.1", "maxSteps": 24,
    "fallbacks": ["openrouter/anthropic/claude-sonnet-4-5"] },
  "review": { "tools": ["read", "grep", "git"] }
} }
```

| Key | Effect |
| --- | --- |
| `agents.<role>.model` | Model for the role; else `routing.*`, else the session model |
| `agents.<role>.fallbacks` | Models tried in order when the primary fails |
| `agents.<role>.maxSteps` | Model turns per task (1-200) |
| `agents.<role>.maxToolCalls` | Tool calls per task (1-1000) |
| `agents.<role>.tokenBudget` | Tokens per task (1000-50000000) |
| `agents.<role>.timeoutSecs` | Wall clock per task (10-86400) |
| `agents.<role>.tools` | Keeps only the named tools from the role's set |

An unknown role name is ignored. In an orchestrated run the
effective cap is the smaller of the role value and the `subagents.*`
value, so a role override can only lower a limit.

### Delegation

Delegation is opt-in. `subagents.enabled` offers the `delegate`
tool to the model; `subagents.allowImplementation` lets write
roles run.

```json
{ "role": "research", "task": "Find where the plan is" }
```

`role` is `research`, `planning`, `coding`, `testing`, `review` or
`debugging`; `task` is self-contained text. The subagent runs the
role's loop with the parent's configuration and approval hook. It
cannot delegate again, gets no plugin or MCP tools, and
`agents.<role>.tools` does not narrow it. Cancelling the parent turn
cancels the subagent.

| Setting | Default | Effect |
| --- | --- | --- |
| `subagents.enabled` | `false` | Offers `delegate`; enables orchestration |
| `subagents.allowImplementation` | `false` | Lets write roles run |
| `subagents.maxDelegations` | `2` | Delegations per turn and tasks per run (0-20) |
| `subagents.maxSteps` | `12` | Model turns per subagent (1-100) |
| `subagents.maxToolCalls` | `40` | Tool calls per subagent (1-500) |
| `subagents.maxParallel` | `2` | Read-only subagents at once (1-8) |
| `subagents.timeoutSecs` | `300` | Wall clock per subagent (10-86400) |
| `subagents.tokenBudget` | `200000` | Tokens per subagent and per run (1000-10000000) |

### Workflows

A workflow is a named step list that converts into a task graph.
Custom workflows are JSON files in `.harmus/workflows/` or
`~/.harmus/workflows/`; `harmus workflows list` shows them all.

```sh
harmus workflows list
harmus workflows show <name>     # definition and validation issues
harmus workflows run feature-development "add a --dry-run flag" --yes
```

A step has `id`, `title`, `agent` and optional `objective`,
`dependsOn`, `files`, `verification`. `run` needs `workflows.enabled`
(default `true`). A workflow whose steps write files also needs
`subagents.enabled` and `subagents.allowImplementation`. It starts only
after approval: `--yes`, or `workflows.requireApproval: false` (default
`true`). `/workflow` does the same in the TUI.

### Task graphs

A plan step has `id` (`t1`, `t2`, ...), `title`, `description`,
`agent`, `priority` (1 high to 3 low), `files`, `verification` and
a status. `update_plan` replaces the plan with the full step list
each time (`title`, `status`, `note`, `depends_on` as 1-based).

Statuses: `pending`, `ready`, `in_progress`, `blocked`,
`awaiting_approval`, `completed`, `failed`, `cancelled`. A step is
ready when every dependency completed, and blocked when a
dependency failed or was cancelled.

- Read-only steps share a batch up to `subagents.maxParallel`
  when their declared files do not overlap.
- Write steps run one at a time unless worktrees and
  `workspaces.parallelWrites` are both in effect.
- A batch runs in parallel only when no approval hook is present.
- A failed step is retried while `attempts < max_attempts`
  (default 2), then fails.

A result is rejected when the agent reported a `blocker`, a write
step with declared `verification` ran no `test`, `verify` or check
command, the output is empty or repeats one tool call
`maxRepeatedCalls` times, a file outside `files` changed, or a
budget ran out. Rejections are listed under `validation` in the report.

On resume, steps that were `in_progress` or `awaiting_approval`
return to `pending`; completed and failed steps keep their results.

```sh
harmus tasks [--session <id>]   # latest session that has a plan
harmus tasks cancel t1          # no id: the whole graph
harmus tasks retry t1
```

## Isolated workspaces

A write step can run in its own git worktree, so the user's
checkout is not touched until the change is integrated.

| `workspaces.isolation` | Behavior |
| --- | --- |
| `off` | Write steps run in the shared tree |
| `auto` (default) | Use a worktree when one is available, else the shared tree |
| `worktree` | Require a worktree; write steps are refused when none is available |

A worktree is available when the project root is the root of a git
repository with at least one commit. `harmus workspaces` says
whether one is.

| Key | Default | Effect |
| --- | --- | --- |
| `workspaces.parallelWrites` | `false` | Several write steps at once; needs an available worktree |
| `workspaces.maxParallelWrites` | `3` | Write steps in one batch (1-8) |
| `workspaces.keep` | `false` | Leave worktrees in place after the run |

The worktree lives at `.harmus/worktrees/<task-id>`, detached at `HEAD`.
After the step, the change is collected as a patch and integrated
unless `keep` is true. Integration reports `user_change` and applies
nothing when the path has uncommitted user edits, `conflict` when the
change overlaps another step's, `out_of_scope` when the path is outside
the step's `files`, `invalid` when the patch does not apply, and
`skipped` when the step did not complete.

```sh
harmus workspaces [list] [--json]   # mode, availability, dirty files
harmus workspaces clean
```

Warning: `clean` removes every directory under `.harmus/worktrees/`,
including live worktrees whose changes were not integrated.

## Autonomy levels

`autonomy` sets how much runs without a prompt. The key is top level
(`"autonomy": "supervised"`) or `security.autonomy`.

| Level | Behavior |
| --- | --- |
| `assisted` | Every `write`, `edit`, `apply_patch` and `bash` call needs approval |
| `supervised` (default) | Normal work runs; publishing and destructive commands need approval |
| `trusted` | Same checks as `supervised`; the level is shown in the prompt and `harmus autonomy` |

Always need approval: `git commit`, `git push`, `git tag`, `git merge`,
`git rebase`, `git cherry-pick`, `git revert`, `gh pr create`,
`gh release create`. Destructive commands (`rm -rf`, `git reset --hard`,
`git clean -f`, force pushes, `sudo`, `curl ... | sh`, `npm publish`,
`cargo publish` and the other patterns in `security.rs`) need approval
unless `security.allowDestructive` is `true`.

`confirmBash` (top level) asks before every shell command. When stdin
is not a terminal, an unapproved command is refused with a message
that names `--yes`; `--yes` approves everything for that one run.
`harmus autonomy [--json]` prints the level, `allowDestructive`,
`confirmBash` and the publishing rule.

## MCP servers

MCP is off by default. Only servers named under `mcp.servers` are
started, as child processes speaking MCP `2025-06-18` over stdio.

```json
{ "mcp": { "enabled": true, "servers": { "notes": {
  "command": "/usr/local/bin/notes-mcp",
  "env": { "NOTES_DB": "/home/me/notes.db" },
  "allowTools": ["search", "read_note"] } } } }
```

| Key | Default | Effect |
| --- | --- | --- |
| `mcp.enabled` | `false` | Master switch |
| `mcp.servers.<name>.command` | none | Required; a server without it is ignored |
| `.args` | `[]` | Arguments for the command |
| `.env` | `{}` | Extra environment for the child process |
| `.cwd` | project root | Working directory; relative paths resolve against the project root |
| `.enabled` | `true` | `false` keeps the definition but skips it |
| `.allowTools` | `[]` | When non-empty, only these tools may be called |
| `.denyTools` | `[]` | Never called; wins over `allowTools` |
| `.requireApproval` | `true` | Ask before every call |
| `.timeoutSecs` | `30` | Per-request timeout (1-3600) |

Tools are offered as `mcp__<server>__<tool>`. Arguments are checked
against the tool's schema before the call; output is redacted. A
denied tool is never offered. Child processes stop with the session.

Only sessions started over JSON-RPC (the TUI) get MCP tools; `harmus
ask`, orchestrated steps and `delegate` subagents do not. Discovery
runs once per session. `harmus mcp [list] [--json]` shows each server
and its tools, with `[denied]` marks.

## Skills

A skill is a Markdown procedure under `.harmus/skills/` (project) or
`~/.harmus/skills/` (global): `<name>.md`, `<name>/SKILL.md`, or a
`.md` file one level inside a subdirectory such as `proposed/`. A
project skill shadows a global skill with the same name.

Frontmatter is optional: the name defaults to the file stem, the
description to the first non-heading line, and `status` to `active`.

```markdown
---
name: rust-development
description: Build and test a Rust crate the way this repo does
requires: cargo
tools: bash, test, verify
permissions: read, bash
---
```

| Field | Meaning |
| --- | --- |
| `name` | Lowercase letters, digits, `-`, `_` |
| `description` | One line, shown in the prompt index |
| `status` | `active` (default), `proposed` or `disabled` |
| `version`, `min_harmus` | Skill version; minimum Harmus version |
| `applies_to`, `tags` | Languages or path patterns; free-form labels |
| `requires`, `dependencies` | Commands the procedure expects; skills it builds on |
| `tools` | Built-in tools it uses |
| `permissions` | `read`, `write`, `bash`, `network`, `git`, `delegate`; informational only |

Validation errors block activation: a bad name, no description, an
unknown `permissions` value or built-in tool, a newer `min_harmus`,
an empty body, merge conflict markers, or credential-shaped text.
`harmus skills validate` exits 1 on errors; warnings do not block.

The `skill` tool has four actions: `list`, `show`, `activate` and
`propose`. `propose` needs `skills.allowProposal`; it writes
`.harmus/skills/proposed/<name>.md` with `status: proposed`, redacts
secrets, refuses to overwrite an existing skill, and is inert until
someone runs `approve`.

```sh
harmus skills [list] [--json]
harmus skills validate
harmus skills recommend "fix a flaky test"
harmus skills show <name>
harmus skills approve <name>   # enable/disable: rewrites `status:` only
```

| Setting | Default | Effect |
| --- | --- | --- |
| `skills.enabled` | `true` | Load skills |
| `skills.injectIndex` | `true` | List active skills in the system prompt |
| `skills.allowProposal` | `true` | Allow the `propose` action |

## Memory

Memory holds durable facts about a repository. The project store is
`.harmus/memory.jsonl`, the global one `~/.harmus/memory.jsonl`.
Both are append-only JSONL (`memory` and `delete` records).

An entry has `id` (`m-<id>`; commands accept a unique prefix), `kind`
(`architecture`, `module`, `dependency`, `convention`, `command`,
`decision`, `issue`, `solution`, `note`), `text`, `source`, `files`,
`tags`, `pinned`, optional `confidence`, timestamps and `expires_at`.

`add` refuses credential-shaped text, merge conflict markers, empty
text and text over 2000 characters; a store holds at most 2000
entries. Text that matches an existing entry in the same scope
updates it.

With `memory.inject`, the system prompt gets up to `memory.maxInjected`
pinned and recent entries. The `memory` tool has `add`, `search`,
`list` and `forget`; global writes need `memory.allowGlobal`.

```sh
harmus memory [list] [--json]
harmus memory add <text> --kind <kind> --scope <project|global>
harmus memory correct <id> <text> [--confidence low|medium|high]
harmus memory verify <id>
harmus memory diagnose [--stale-days 90]
harmus memory forget <id>
harmus memory prune
```

`correct` keeps the id and marks the entry verified. `prune`
deletes only entries whose `expires_at` has passed; the `memory`
tool never sets one. `diagnose` reports duplicates, contradictions,
stale, expired and unsourced entries, and exits 1 on
credential-shaped text. `/memory` lists recent entries;
`/memory diagnose` runs the quality checks.

| Setting | Default | Effect |
| --- | --- | --- |
| `memory.enabled` | `true` | Read and write the stores |
| `memory.inject` | `true` | Add an entry index to the system prompt |
| `memory.maxInjected` | `12` | Entries in the index (0-100) |
| `memory.allowGlobal` | `true` | Allow writes to the global store |
