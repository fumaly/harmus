# Context files

Which Markdown files Harmus loads into the system prompt, in what order,
and how to inspect the result.

## harmus.md

The project context file. `harmus init` writes one, or create it yourself:

```markdown
# Project context

## Conventions
- bun run build / bun test
- never edit files under src/generated/

## Review checklist
- run tests before declaring a task done
```

## What loads

Later entries are more specific to the working directory. Every file is
deduplicated by canonical path.

| Source | Files |
| --- | --- |
| `~/.harmus/harmus.md` | personal global instructions |
| each directory from the root to the cwd | first of `harmus.override.md`, `harmus.md`, `AGENTS.md`, `CLAUDE.md` |
| project root and cwd | `AGENTS.md`, `SKILLS.md`, `PLUGINS.md`, `TEAM.md`, `TOOLS.md`, `REVIEW.md`, `TESTING.md`, `SECURITY.md`, `README.md` (case-insensitive) |
| project root | `harmus.local.md` (personal; add it to `.gitignore`) |
| `.harmus/context/*.md`, `.harmus/agents/*.md`, `.harmus/skills/*.md` | all |
| `.harmus/plugins/<name>/*.md` | up to 2 per plugin |

`harmus.override.md` beats `harmus.md` in the same directory. Context is
inherited from ancestor directories, never from siblings.

## Inspect what loaded

```sh
harmus context            # roles, bytes, estimated tokens, omissions
harmus context --render    # print the rendered system-prompt section
harmus context --json      # machine-readable report
```

The token figure is an estimate (`characters / 4`, rounded up). A file
that was skipped is listed with a reason: `ignored by .harmusignore`,
`empty`, or `cannot read: ...`.

## .harmusignore

Gitignore syntax, layered with `.gitignore`. It applies to the search tools
(`glob`, `grep`, `ls`) and to context loading: an ignored file is never
injected into the system prompt. Explicit `read`, `edit`, and `write`
calls on that path still work.

```
dist/
build/
target/
.env
*.log
secrets/
```

## Skills, memory, and the index

| Store | Path | In the prompt |
| --- | --- | --- |
| Skills | `.harmus/skills/`, `~/.harmus/skills/` | index only; full text on activation |
| Memory | `.harmus/memory.jsonl`, `~/.harmus/memory.jsonl` | bounded index |
| Index | `.harmus/index/` | on demand for impact analysis and the `project` tool |

Markdown under `.harmus/skills/` is also ordinary context, so a skill's
text can appear twice. Keep skill bodies short and procedural. See
[agents.md](agents.md).

Context files load at session creation. Editing `harmus.md` mid-session
affects the next session.
