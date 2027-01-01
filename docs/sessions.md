# Sessions

A session is a JSONL transcript under `.harmus/sessions/`. It records the model,
the working directory, every message, the plan, and the token usage, so a run can
be inspected, resumed, and forked.

```sh
harmus sessions list
harmus sessions show <id>
harmus sessions search <query>
harmus sessions resume <id>
harmus sessions rename <id> "explore the cache layer"
harmus sessions branch <id> --name "alternative approach"
harmus sessions delete <id>
```

The TUI exposes the same data through `/sessions` (list), `/resume <id>`, and
`/branch [name]` for the current session.

## Branching

Branching copies a transcript into a new session and leaves the original
untouched. Use it when you want to try a second approach without losing the
first:

```sh
$ harmus sessions branch 20260101-093012-4f2a --name "cache-first"
branched 20260101-093012-4f2a → 20260101-094501-a13c
resume it with: harmus resume 20260101-094501-a13c
```

What the branch contains:

- a new session header with a new id, the current timestamp, the same model and
  working directory, the branch name, and `parent` / `branchedFrom` pointing at
  the source;
- the source's messages, unchanged and in order;
- a trailing `{"type": "branch", "from": "<source id>", "at": "…"}` record, so a
  later reader can see where the transcript came from.

What it does not do:

- it does not modify, move, or truncate the source file (a test compares the
  original bytes before and after branching);
- it does not rewrite history: the branch keeps the messages that existed at the
  moment of the fork, including any failed attempts;
- it does not share state: appending to the branch never writes to the source.

`harmus sessions list` shows both sessions; the branch carries the name you
gave it.

## Compatibility

Branching reads and writes the format that v1.0.0 already used. An older build
can still read a branched session: the extra `parent`, `branchedFrom`, and
`branch` records are ignored by readers that do not know them, and no existing
field changes meaning. No migration is required, and no session is deleted
during an upgrade.

## Storage

| Path | Contents |
| --- | --- |
| `.harmus/sessions/<id>.jsonl` | one session; first line is the header, then messages, then meta records |
| `.harmus/sessions/` | all sessions for the project |

Session files are project-local and git-ignorable (`.harmus/` is ignored by
`harmus init`). They may contain prompts and tool output, including paths and
code; treat them like shell history. `harmus doctor` reports how many sessions
exist and how much space they use, and suggests cleanup when the count grows
past 200.
