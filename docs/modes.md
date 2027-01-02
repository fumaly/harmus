# Development modes

A mode is a named working style whose rules the agent loop and the
tools enforce at run time: which tools exist, where files may be
written, and what a run must produce before it counts as complete.

Set it with `--mode <name>` on `ask`, `run` or `plan`, or in the TUI,
where `/mode` shows the active mode and `/mode <name>` switches it.
An unknown mode name is an error.

## The modes

| Mode | Writes | Tools | Required before success |
| --- | --- | --- | --- |
| `architect` | none | read-only set + `update_plan` | a recorded plan |
| `coding` (default) | all | full set | nothing extra |
| `debug` | all | full set | a command run before the first write; checks pass |
| `review` | none | read-only set | nothing extra |
| `research` | none | read-only set | nothing extra |
| `refactor` | all | full set | checks pass |
| `test` | test files only | full set | checks pass |

The read-only set is `read`, `glob`, `grep`, `ls`, `git`,
`find_symbol`, `project`, `diagnostics`, `memory`, `skill`. The full
set adds `write`, `edit`, `apply_patch`, `bash`, `test`, `verify`,
`update_plan`, `delegate`. Read-only modes also refuse state-changing
shell commands and do not offer plugin or MCP tools. A mode only
removes capability; no mode relaxes `confirmBash`, the workspace
boundary, or `.harmusignore` handling.

## Overrides

Settings under `modes.<name>` change one mode:

```json
{
  "mode": "coding",
  "modes": {
    "review": { "denyTools": ["git"], "instructions": "Report findings as a table." },
    "test": { "writeScope": "tests-only", "requireVerification": true }
  }
}
```

| Key | Type | Meaning |
| --- | --- | --- |
| `mode` | string | default mode for `ask`, `run`, `plan`, and the TUI |
| `modes.<name>.writeScope` | `none` \| `tests-only` \| `all` | file-write scope |
| `modes.<name>.requireVerification` | bool | passing checks are required |
| `modes.<name>.requirePlan` | bool | a plan is required |
| `modes.<name>.readBeforeWrite` | number | files to read before the first write |
| `modes.<name>.tools` | string[] | extra tools the mode may use |
| `modes.<name>.denyTools` | string[] | tools removed from the mode |
| `modes.<name>.allowExternalTools` | bool | offer plugin and MCP tools (read-only modes default to no) |
| `modes.<name>.instructions` | string | extra guidance appended to the system prompt |

`harmus modes` prints every mode's writes, tools and rules; `--json`
prints `{active, modes, strategy}`, and the `overrides` field lists the
overrides that took effect, so a relaxed mode is visible.

## Execution strategies

Each request also gets a strategy: `direct` (straight to the work),
`planned` (record a plan first), `orchestrated` (run the task graph
with specialized agents), `research-first` (read the code first),
`verify-first` (baseline, then prove the change with checks).

`strategy.auto` (default `true`) picks one from the mode
(`architect` → planned, `debug` → verify-first, `review` and
`research` → research-first), whether the request is a question,
risky words (auth, billing, migration, release, ...), repository size
from the index, and the number of work items. `orchestrated` needs
`strategy.allowOrchestration` and `subagents.enabled`. The decision
and its signals are reported as a `strategy` event (`harmus ask "…"
--json | jq 'select(.type == "strategy")'` shows it). Force one with
`--strategy <name>` or `HARMUS_STRATEGY=<name>`.

```json
{ "strategy": { "auto": true, "force": null, "allowOrchestration": false, "researchReads": 2, "maxEscalations": 2 } }
```

## Escalation

A stalled run moves to a stronger strategy, at most
`strategy.maxEscalations` (default 2) times:

| From | Trigger | To |
| --- | --- | --- |
| any | plan left incomplete | `planned` |
| `direct` | verification failed | `verify-first` |
| `direct`, `planned`, `orchestrated` | repeated tool failure | `research-first` |
| `research-first`, `verify-first` | repeated tool failure | each other |

The switch is reported as a `strategy` event with `escalated: true`.

## Completion verdict

`report.audit.verdict` in the final `done` object of `harmus ask
--json` comes from what the run did:

| Verdict | Meaning |
| --- | --- |
| `verified` | the work succeeded and the detected checks passed |
| `unverified` | files changed but no checks passed |
| `reported` | nothing changed; the answer is the deliverable |
| `incomplete` | checks failed, a plan step is unfinished, or a mode requirement is unmet |

`harmus ask` exits 1 on `incomplete` and on `verified: false`.
