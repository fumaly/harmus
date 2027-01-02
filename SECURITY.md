# Security policy

Harmus reads files, edits code, and runs shell commands on your machine. Security
reports are welcome and handled privately.

## Supported versions

Fixes go to the latest release. Reproduce an issue on the most recent version
before reporting it.

## Reporting a vulnerability

Do not open a public issue. Use GitHub's private vulnerability reporting:

1. Open the [Security tab](https://github.com/fumaly/harmus/security).
2. Select "Report a vulnerability".
3. Include the affected version (`harmus version`), OS, steps to reproduce or a
   proof of concept, `harmus doctor` output with secrets removed, and any
   suggested fix.

We aim to acknowledge within 3 business days and to assess within 7. We credit
reporters in the release notes if they wish, and ask for time to ship a fix
before disclosure.

## Scope

Especially welcome:

- Command execution or file access that bypasses `confirmBash`,
  `.harmusignore`, `workspace.allowOutside`, or the development-mode write scopes
- Path traversal or symlink escapes in the built-in tools
- Flaws in the JSON-RPC boundary (core ↔ TypeScript host, plugin tool
  callbacks, the connect server's WebSocket relay)
- The connect server (`harmus connect`): pairing token or origin/Host checks
  that can be bypassed, or files served outside `share/web`
- Leakage of API keys or credentials through logs, transcripts, traces, or
  the diagnostic report
- Installer issues (`install.sh`, `install.ps1`) that could lead to tampered
  installs
- Supply-chain issues in the build or release process

Out of scope: third-party providers and local runtimes, third-party plugins
not shipped here, prompt injection that does not bypass a Harmus safeguard,
and findings that need an attacker who already controls your account.

## For users

- Approvals matter. Keep `confirmBash` on in untrusted repositories. Autonomy
  levels (`assisted`, `supervised`, `trusted`) only ever ask less for
  non-publishing actions; `git commit`, `git push`, and PR creation always ask.
- The connect server binds to loopback unless you pass `--lan`. The pairing
  link is a credential: anyone with it can use that Harmus until it stops.
  `--lan` is plain HTTP; use it only on a network you trust. See
  [docs/connect.md](docs/connect.md).
- Plugins run with your permissions. Install only plugins you have read.
  Declared `filesystem`, `shell`, and `network` permissions are enforced at
  runtime, but that is a guard rail, not a sandbox.
- Markdown loaded into the system prompt (`harmus.md`, `AGENTS.md`, and the
  other [context files](docs/context-files.md)) influences the agent. Review
  them in repositories you did not write, with `harmus context`.
- `.harmus/sessions/`, `.harmus/traces/`, and `.harmus/verification/` record
  what the agent did. Keep them out of commits and shared archives.
- You can read [`install.sh`](install.sh) and [`install.ps1`](install.ps1)
  before piping them to a shell.

## Third-party components

The OpenTUI native library ships with its own licenses and security posture.
Report issues in it to its upstream maintainers, and tell us if Harmus is
affected.
