# Security Policy

Harmus is a coding agent that reads files, edits code, and runs shell commands
on your machine. Security reports are welcome and handled privately.

## Supported versions

Security fixes go to the latest release on `main`. Please reproduce an issue
against the most recent version before reporting it.

| Version | Supported |
| --- | --- |
| Latest release | Yes |
| Older releases | No |

## Reporting a vulnerability

Do not open a public issue for a security vulnerability.

Report it privately through GitHub's private vulnerability reporting:

1. Open the [Security tab](https://github.com/fumaly/harmus/security).
2. Select "Report a vulnerability".
3. Include as much detail as you can (see below).

If you cannot use GitHub's reporting flow, open a minimal public issue asking
for a private contact channel, without describing the vulnerability.

### What to include

- a description of the issue and its impact
- steps to reproduce, or a proof of concept
- the affected version (`harmus version`), OS, and model provider
- `harmus doctor` output, with secrets removed
- any suggested fix or mitigation

## What to expect

| Stage | Target |
| --- | --- |
| Acknowledgement | within 3 business days |
| Initial assessment | within 7 days |
| Fix or mitigation plan | communicated after assessment, based on severity |

We will keep you informed and credit you in the release notes if you wish.
Please give us reasonable time to ship a fix before public disclosure.

## Scope

Reports we are especially interested in:

- command execution or file access that bypasses `confirmBash`,
  `.harmusignore`, or other configured safeguards
- path traversal or sandbox escapes in the built-in tools (`read`, `write`,
  `edit`, `bash`, `glob`, `grep`, `ls`)
- flaws in the JSON-RPC boundary between the Rust core and the TypeScript
  layer, including plugin tool callbacks
- leakage of API keys or other credentials through logs, session transcripts
  (`.harmus/sessions/`), or configuration files
- installer issues (`install.sh`, `install.ps1`) that could lead to tampered or
  unintended installs
- supply-chain issues in the build or release process

### Out of scope

- vulnerabilities in third-party model providers or local runtimes (Ollama,
  LM Studio, llama.cpp)
- vulnerabilities in third-party plugins that are not shipped in this
  repository
- prompt injection that makes a model produce undesirable output where no
  Harmus safeguard is bypassed
- issues that require an attacker who already controls your user account or
  shell
- findings from automated scanners without a demonstrated impact

## Security considerations for users

- Review commands. Keep `confirmBash` enabled in `.harmus/settings.json` when
  working with untrusted repositories or models.
- Protect secrets. Add sensitive paths to `.harmusignore` so they stay out of
  search tools and automatically loaded context. Do not commit
  `.harmus/sessions/`, which contains full transcripts.
- Trust your plugins. Plugins run as TypeScript on Bun with your user's
  permissions. Only install plugins you have reviewed. Harmus enforces declared
  `filesystem`, `shell`, and `network` permissions at runtime
  (`ctx.resolvePath`, `ctx.exec`, `ctx.fetch`) and rejects an entry module that
  uses those capabilities without declaring them, but this is a static guard
  rail, not a sandbox: code reached through dynamic imports or evaluation is
  not inspected.
- Stay inside the workspace. Tool paths are resolved and canonicalized, and a
  path that escapes the workspace through a symlink is refused, including a
  dangling symlink whose target does not exist yet. Set
  `workspace.allowOutside` only when you intend to let the agent work outside
  the project.
- Inspect before piping to a shell. You can read [`install.sh`](install.sh) and
  [`install.ps1`](install.ps1) before running them.
- Mind context files. Markdown files loaded into the system prompt (`harmus.md`,
  `AGENTS.md`, and others) influence the agent. Review them in repositories you
  did not write, using `harmus context`.
- Keep autonomy conservative. `supervised` is the default: it asks before
  destructive commands and always before publishing. `assisted` asks before
  every change; `trusted` still asks before publishing. Check the active policy
  with `harmus autonomy`, and see [docs/autonomy.md](docs/autonomy.md).
- Review delegated work. Subagents inherit your approval policy and cannot
  raise it, but they act on model output. Leave `subagents.enabled` and
  `subagents.allowImplementation` off until you trust the plans being produced.
- Treat skills and memory as input, not authority. A skill cannot grant
  permissions, and proposed skills stay inert until activated. Memory refuses
  credential-shaped text, but review entries with `harmus memory` before
  sharing a repository.
- Audit what ran. `harmus tasks`, `harmus sessions show <id>`, and the
  checkpoint list reconstruct every task, tool call, and file change after the
  fact. `harmus evidence` shows what was actually checked, with exit codes, and
  `harmus trace` shows tool calls and durations.
- Verification is evidence, not a claim. Delivery refuses an unverified tree. A
  check record that covers a different file set does not count. Review
  `harmus evidence` before accepting a delivery proposal.
- Watch new on-disk state. `.harmus/verification/` and `.harmus/traces/` redact
  secret-shaped strings and cap their size, but they still describe what the
  agent did. Treat them like the session transcript: keep them out of commits
  and shared archives.
- Repair is bounded. `verify --repair` cannot delete tests or assertions
  without escalation, cannot exceed its attempt and time budgets, and cannot
  run a tool the normal loop would refuse.
- Commits are explicit. `harmus deliver --commit --yes` stages only the paths
  you named and never pushes. Without `--yes` nothing is written. Check the
  proposal first.

## Third-party components

The OpenTUI native library ships with its own licenses and security posture.
Report issues in that component to its upstream maintainers, and tell us if
Harmus is affected.
