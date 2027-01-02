<p align="center">
  <a href="https://harmus.sh">
    <img src="./assets/logo.svg" width="80" height="80" alt="Harmus logo" />
  </a>
</p>

<h1 align="center">Harmus</h1>

<p align="center">A coding agent with a Rust engine. Run it in your terminal, or from your browser.</p>

<p align="center">
  <a href="https://harmus.sh">Website</a> ·
  <a href="https://app.harmus.sh">Web app</a> ·
  <a href="./docs/install.md">Install</a> ·
  <a href="./docs/cli-reference.md">CLI reference</a> ·
  <a href="./docs/connect.md">Web app and desktop</a> ·
  <a href="./CONTRIBUTING.md">Contributing</a>
</p>

Harmus reads, edits, and searches your code, runs shell commands, and keeps a
transcript of every session. Bring your own model: a hosted API (Anthropic,
OpenAI, Gemini, OpenRouter, and others) or a local runtime (Ollama, LM Studio,
llama.cpp). Free and open source.

## Install

### Command line

```sh
# Linux and macOS
curl -fsSL https://harmus.sh/install.sh | sh

# Windows, in PowerShell
irm https://harmus.sh/install.ps1 | iex

# package managers
npm install -g harmus
brew install fumaly/tap/harmus
nix run github:fumaly/harmus
```

The installer unpacks a prebuilt archive with the engine, the terminal UI, and
the CLI. No Rust or Bun needed. Details: [docs/install.md](docs/install.md).

### Web app and desktop

`harmus connect` serves the web app on this machine, prints a pairing link,
and opens it:

```sh
harmus connect            # https://app.harmus.sh, paired with this machine
harmus connect --lan      # a phone or another device on your network
```

Then open sessions, send tasks, and approve commands from the browser. In the
TUI, `/connect` does the same without leaving the session. The desktop app
([apps/desktop](apps/desktop)) does the same in a native window. See
[docs/connect.md](docs/connect.md).

## Quick start

```sh
harmus init                                   # harmus.md, .harmus/, .harmusignore
harmus models --set ollama/llama3.3           # or anthropic/claude-sonnet-4-5-20250929
harmus                                        # interactive TUI
harmus ask "summarize this repo"              # one-shot task
```

## Commands

| Command | What it does |
| --- | --- |
| `harmus` | Interactive TUI |
| `harmus ask\|run "task"` | One-shot request with tools and plugins; `--plan`, `--resume`, `--mode`, `--strategy`, `--json` |
| `harmus plan "task"` | Produce a plan without changing files |
| `harmus connect` | Pair with the web app at app.harmus.sh |
| `harmus answer "question"` | Answer about the code with file and line citations |
| `harmus sessions` | List, show, search, rename, branch, delete sessions |
| `harmus models` | Model catalog; `--set` to pick one |
| `harmus modes` | Development modes: `architect`, `coding`, `debug`, `review`, `research`, `refactor`, `test` |
| `harmus verify` | Run the project's checks; `--repair` fixes within a bounded loop |
| `harmus review` | Review the current changes without modifying files |
| `harmus deliver` | Prepare a commit proposal; commits only with `--commit --yes` |
| `harmus tasks\|workflows\|skills\|memory\|agents` | Task graph, workflows, skills, project memory, subagent roles |
| `harmus plugins` | List, validate, create, run plugins |
| `harmus config` | Settings in `~/.harmus/config.json` and `.harmus/settings.json` |
| `harmus doctor` | Environment report and offline self-test |
| `harmus update` | Check for, install, or roll back a release |

Full list: [docs/cli-reference.md](docs/cli-reference.md).

## How it works

| Layer | Language | Role |
| --- | --- | --- |
| [`crates/harmus-core`](crates/harmus-core) | Rust | Agent loop, tools, sessions, providers, JSON-RPC on stdio |
| [`crates/harmus-tui`](crates/harmus-tui) | Rust + OpenTUI | Interactive terminal interface |
| [`packages/harmus`](packages/harmus) | TypeScript + Bun | The `harmus` CLI, the connect server, plugin runtime |
| [`apps/web`](apps/web) | Jango | The web app served at app.harmus.sh and by `harmus connect` |
| [`apps/desktop`](apps/desktop) | Rust + Rune | The desktop app |

Each request runs under a development mode (what may be written, which tools
exist, what must pass before the task counts as complete) and an execution
strategy chosen from the request. A run reports whether the result was
verified by checks, and says so when it was not. Checkpoints snapshot files
before Harmus writes them. Harmus never commits or pushes on its own.

## Documentation

- [Install, update, build](docs/install.md)
- [CLI reference](docs/cli-reference.md) · [TUI commands](docs/cli-reference.md#terminal-ui)
- [Web app and desktop app](docs/connect.md)
- [Models](docs/models.md) · [Modes and strategies](docs/modes.md) · [Context files](docs/context-files.md)
- [Agents, workspaces, autonomy, MCP, skills, memory](docs/agents.md)
- [Sessions](docs/sessions.md) · [Plugins](docs/plugins.md) · [Architecture](docs/architecture.md)
- [Troubleshooting](docs/troubleshooting.md) · [Changelog](CHANGELOG.md) · [Security policy](SECURITY.md)

## Contributing

Small, focused fixes are the most likely to be merged.

- Read [CONTRIBUTING.md](CONTRIBUTING.md) before you report a bug or open a pull request.
- Build from source: `bun install`, `sh scripts/fetch-opentui-native.sh`, `cd crates && cargo build`.
- The TypeScript layer and the Rust core talk over JSON-RPC; when you change a
  message, change both sides. [docs/architecture.md](docs/architecture.md) explains it.
- Run the tests: `cd crates && cargo test` and `bun test`.

## License

[MIT](LICENSE), copyright 2026 Fumaly.

The OpenTUI native library brings its own licenses (MIT, plus LGPL-2.1-or-later
for its FFmpeg part). The notices ship inside `crates/opentui-native/` after
`scripts/fetch-opentui-native.sh` runs.
