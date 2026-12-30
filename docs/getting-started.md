# Getting started

This takes about five minutes.

## 1. Install

Linux and macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/fumaly/harmus/main/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/fumaly/harmus/main/install.ps1 | iex
```

The installer downloads the prebuilt archive for your platform, checks its
SHA-256, and unpacks it into `~/.harmus` (`%LOCALAPPDATA%\Harmus` on Windows).
It does not install Rust or Bun. If you pass `--source`, it builds from a
checkout instead and needs both toolchains.

The archive contains `harmus`, `harmus-core`, `harmus-tui` on Linux and macOS,
the bundled CLI, and the Bun runtime the CLI uses. Existing configuration in
`~/.harmus/config.json` is left alone.

To build from a local checkout:

```sh
git clone https://github.com/fumaly/harmus
cd harmus && sh install.sh --source "$(pwd)"
```

## 2. Pick a model

```sh
harmus models                          # everything reachable
export ANTHROPIC_API_KEY=sk-ant-...    # or OPENAI_API_KEY, GEMINI_API_KEY, ...
harmus models --set anthropic/claude-sonnet-4-5-20250929
```

For a local model, start the server first:

```sh
ollama serve                           # or LM Studio / llama.cpp server
harmus models                          # shows ollama/* models, marked local
harmus models --set ollama/llama3.3
```

## 3. Initialize the project

```sh
cd my-project
harmus init
```

This creates `harmus.md` for project instructions, `.harmus/` for settings,
sessions, plugins, and skills, and `.harmusignore` for paths the search tools
should skip.

## 4. Run

Interactive:

```sh
harmus
harmus tui --model ollama/llama3.3
```

One-shot:

```sh
harmus ask "find the failing test and fix it"
harmus ask "summarize the build" --model openai/gpt-5.1
```

## 5. Review and restore changes

```sh
harmus review                 # read-only review of the working tree
harmus review --staged        # review staged changes
harmus checkpoint             # files snapshotted before Harmus wrote them
harmus checkpoint restore     # restore, unless later edits conflict
```

Harmus never resets your Git repository. Checkpoints cover only the files the
agent recorded, and restoring refuses to overwrite a file that changed after
the agent wrote it.

## 6. Verify the installation

```sh
harmus doctor
```

`harmus doctor` runs the full tool-calling loop against the offline mock
provider, so a clean result means the model stream, tool execution, and event
flow all work. It does not spend tokens.

## What next

- [Context files](context-files.md): `harmus.md`, `AGENTS.md`, skills, agents
- [Models](models.md): providers and model resolution
- [Plugins](plugins.md): the plugin SDK
- [CLI reference](cli-reference.md): every command and flag
- [Architecture](architecture.md): how the layers fit together
