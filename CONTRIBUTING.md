# Contributing to Harmus

Small, focused fixes are the most likely to be merged. Read this before you
report a bug or open a pull request. Security issues go through
[SECURITY.md](SECURITY.md), not a public issue.

## Set up

You need [Bun](https://bun.sh) and the [Rust toolchain](https://rustup.rs).

```sh
git clone https://github.com/fumaly/harmus && cd harmus
bun install
sh scripts/fetch-opentui-native.sh
cd crates && cargo build && cargo test
cd .. && bun test
```

Run from the checkout without installing, with the offline mock model:

```sh
bun packages/harmus/src/bin.ts ask "read package.json and summarize" --model mock/echo
```

## Make a change

1. Branch from `main`. Keep each pull request to one logical change.
2. Add or update tests: `cargo test` for Rust, `bun test` for TypeScript.
3. Update the docs in `docs/` and `README.md` when behaviour or flags change.
4. Add an entry under `[Unreleased]` in [CHANGELOG.md](CHANGELOG.md).
5. Run the checks below before pushing.

```sh
cd crates
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cd .. && bun test && bun run build
```

Tests must not need an API key or network access; use `--model mock/echo`.

## Style

- Use clear names. Comment on the reasons behind non-obvious code, not on what
  it does.
- Rust: return `Result` instead of panicking in library code; keep provider
  logic out of the tools.
- TypeScript: strict types, no `any`; keep the plugin SDK's public surface small.
- When a JSON-RPC message changes, update the Rust and TypeScript sides (and
  the web app's client) together.
- Do not commit secrets, session transcripts (`.harmus/sessions/`), or
  `harmus.local.md`.

Commit subjects are short and imperative. Conventional Commits are welcome:

```
fix(core): respect .harmusignore in grep results
feat(cli): add --render flag to harmus context
```

## Pull requests

Include what changed and why, how you tested it (commands, models, platforms),
linked issues, and screenshots or recordings for TUI or web app changes.
Keep the PR up to date with `main`.

## Reporting bugs

Include `harmus version` and `harmus doctor` output with secrets removed, your
OS and architecture, the model and provider, steps to reproduce, and relevant
logs with secrets removed.

## Plugins

Scaffold with `harmus plugins create <name>`, build on
`@fumaly/harmus-plugin-sdk` ([docs/plugins.md](docs/plugins.md)), and put an
example under `examples/plugins/<name>/` with its own README.

## Licence

Harmus is released under the [MIT License](LICENSE). By submitting a
contribution, you agree it is licensed the same way. Be respectful and
constructive; maintainers may remove comments or close issues that are not.
