# Harmus context

This repository is Harmus: a coding agent with a Rust core, an OpenTUI
terminal UI, a TypeScript + Bun CLI, a web app, and a desktop app.

## Layout

- `crates/harmus-core/`: agent loop, tools, sessions, context loading, model
  providers, JSON-RPC on stdio
- `crates/harmus-tui/`: the interactive terminal UI (OpenTUI)
- `packages/harmus/`: the `harmus` CLI, the plugin runtime, the connect server
- `packages/harmus-plugin-sdk/`: the public plugin API
- `apps/web/`: the web app served at app.harmus.sh and by `harmus connect`
- `apps/desktop/`: the desktop app
- `docs/`: the documentation

The TypeScript layer drives the Rust core over JSON-RPC on stdio; the core
calls back into TypeScript for plugin tools and approvals. When a message
changes, change both sides, and the web app's client.

## Build

```sh
bun install
sh scripts/fetch-opentui-native.sh   # downloads crates/opentui-native/; never edit it
cd crates && cargo build
cd apps/web && bun install && bun run build   # dist/deploy/static, shipped as share/web
```

## Verify changes

```sh
cd crates && cargo fmt --all && cargo clippy --all-targets -- -D warnings && cargo test
bun test && bun run build
cd apps/web && bun run build   # static output
```

Use `--model mock/echo` for offline runs. Never require an API key or network
access in tests.
