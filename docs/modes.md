# Development modes and adaptive execution

A mode is a named working style with **enforced** behaviour, not a different
system prompt. Each mode resolves to a policy that the agent loop and the tools
check at run time: which tools exist, whether files may be written, whether
shell commands may change state, and what evidence a run must produce before it
can report success.

```sh
harmus ask "review the retry logic in the client" --mode review
harmus ask "fix the flaky session test" --mode debug
harmus plan "add rate limiting" --mode architect
```

In the TUI, `/mode` shows the active mode and `/mode <name>` switches it for the
rest of the session.

## The modes

| Mode | Writes | Tools | Required before success | Use it for |
| --- | --- | --- | --- | --- |
| `architect` | none | read-only set + `update_plan` | a recorded plan | understanding requirements and producing an implementation plan |
| `coding` (default) | all | full set | nothing extra (verification still runs when detected) | direct implementation |
| `debug` | all | full set | a command must run before the first write; checks must pass | reproducing a failure, finding the cause, fixing it |
| `review` | none | read-only set | nothing extra; findings are the deliverable | finding problems without changing files |
| `research` | none | read-only set | at least two files read before any conclusion | answering questions about code or technology |
| `refactor` | all | full set | checks must pass | restructuring code without changing behaviour |
| `test` | test files only | full set | checks must pass | writing, running, and diagnosing tests |

Details that matter in practice:

- **Read-only modes** (`architect`, `review`, `research`) do not offer `write`,
  `edit`, `apply_patch`, or `bash`, and they refuse plugin and MCP tools, whose
  side effects cannot be bounded. Shell access, if configured, is limited to
  read-only commands.
- **`test` mode** may only write files that look like tests (`tests/`,
  `test_*.py`, `*.test.ts`, `*_test.rs`, …). A write outside that set is refused
  with an error that names the mode.
- **`debug` mode** refuses the first write until a command has run, so the
  failure is observed rather than guessed. A fix without passing checks stays
  `unverified` in the completion audit.
- **`architect` mode** requires `update_plan`. A plan with unfinished steps is
  reported as an incomplete task.

Modes only ever *subtract* capability from the default policy. No mode relaxes
`confirmBash`, the workspace boundary, or `.harmusignore` handling.

## Configuration

```json
{
  "mode": "coding",
  "modes": {
    "review": {
      "tools": ["read", "grep", "git"],
      "instructions": "Report findings as a table with severity.",
      "requireVerification": false
    },
    "test": {
      "writeScope": "testsOnly",
      "requireVerification": true
    }
  }
}
```

| Key | Type | Meaning |
| --- | --- | --- |
| `mode` | string | default mode for `ask`, `run`, `plan`, and the TUI |
| `modes.<name>.tools` | string[] | replace the tool allowlist |
| `modes.<name>.denyTools` | string[] | remove tools from the allowlist |
| `modes.<name>.writeScope` | `none` \| `testsOnly` \| `all` | file-write scope |
| `modes.<name>.requirePlan` | bool | a plan is required before success |
| `modes.<name>.requireVerification` | bool | passing checks are required before success |
| `modes.<name>.readBeforeWrite` | number | files to read before the first write |
| `modes.<name>.requireCommandBeforeWrite` | bool | a command must run before the first write |
| `modes.<name>.shellReadOnly` | bool | refuse shell commands that change state |
| `modes.<name>.allowExternalTools` | bool | offer plugin and MCP tools |
| `modes.<name>.instructions` | string | extra guidance appended to the system prompt |

Overrides are recorded on the resolved policy and printed by `harmus modes`, so
a relaxed mode is always visible:

```sh
harmus modes            # human-readable
harmus modes --json     # {"active": "coding", "modes": [...], "strategy": "adaptive"}
```

An unknown mode name is an error, not a silent fallback to `coding`.

## Adaptive execution

Independently of the mode, each request gets an execution **strategy**:

| Strategy | What changes |
| --- | --- |
| `direct` | go straight to the work; no planning phase |
| `planned` | record a plan first and keep it current |
| `orchestrated` | plan, then run the task graph with specialized agents |
| `research-first` | read the relevant code before the first write |
| `verify-first` | establish a baseline, then prove the change with checks |

The default is `strategy.auto = true`, which chooses from observable signals:

- the mode (`architect` → planned, `debug`/`refactor`/`test` → verify-first,
  `review`/`research` → research-first);
- whether the request is a question;
- risky words (auth, billing, migration, release, delete, …);
- repository size, from the index;
- how many distinct work items the request describes;
- whether orchestration is allowed *and* subagents are enabled.

The decision and the signals behind it are recorded, so the choice can be
explained:

```sh
harmus ask "explain how retries work" --json | jq .strategy
```

Force a strategy when you know better:

```sh
harmus ask "…" --strategy verify-first
HARMUS_STRATEGY=research-first harmus ask "…"
```

```json
{ "strategy": { "auto": true, "force": null, "allowOrchestration": false, "researchReads": 2, "maxEscalations": 2 } }
```

### Changing approach after a failure

A run may escalate, up to `maxEscalations` (default 2):

| From | Trigger | To |
| --- | --- | --- |
| any | plan left incomplete | `planned` |
| `direct` | repeated tool failure | `research-first` |
| `direct` | verification failed | `verify-first` |
| `planned` | repeated tool failure | `research-first` |
| `research-first` | repeated tool failure | `verify-first` |
| `verify-first` | repeated tool failure | `research-first` |
| `orchestrated` | repeated tool failure | `research-first` |

Escalation is visible: the TUI status line and `AgentEvent::Strategy` report the
new strategy, and the final report keeps the reason.

## Completion is evidence-based

A run is not complete because the model says so. `FinalReport.audit` builds a
verdict from what actually happened:

| Verdict | Meaning |
| --- | --- |
| `verified` | the work succeeded and the detected checks passed |
| `unverified` | files changed but no checks passed (not run, failed, or skipped) |
| `reported` | nothing was changed; the answer is the deliverable |
| `incomplete` | verification failed, a plan step is unfinished, or a command failed |

The audit also records each piece of evidence (`changes`, `commands`,
`verification`, `plan`) and the remaining work. `harmus ask --json` exposes it
as `report.audit` in the final `done` event, and the TUI shows the verdict in
the final summary. A partial
result is reported as partial, with the reason, instead of being presented as
success.

## Inspecting a mode

```sh
harmus modes
```

```
mode: coding
  description: Implement the request. Full tool set; verification runs after changes.
  writes: all
  verification required: no
  tools: read, write, edit, apply_patch, bash, glob, grep, ls, git, ...
  strategy: adaptive (direct, planned, orchestrated, research-first, verify-first)
```

`harmus doctor` reports the active mode and strategy alongside the rest of the
environment, and `harmus agents` lists the sub-agent roles that orchestration
can use.
