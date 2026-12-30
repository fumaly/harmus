# Contributing to Harmus

This guide covers how to set up the project, make changes, and get them merged.

## Ways to contribute

- Report bugs with clear reproduction steps.
- Suggest features by describing the problem you want solved.
- Improve the docs in `docs/` or the README.
- Write plugins with the Plugin Development SDK and share them as examples.
- Fix issues and open pull requests.

For security vulnerabilities, do not open a public issue. See
[SECURITY.md](SECURITY.md).

## Project layout

| Path | What lives there |
| --- | --- |
| `crates/harmus-core` | Rust agent engine: agent loop, tools, sessions, context loading, providers |
| `crates/harmus-tui` | Rust + OpenTUI interactive interface |
| `packages/harmus` | TypeScript + Bun CLI: routing, config, plugin runtime, model catalog |
| `packages/harmus-plugin-sdk` | Plugin Development SDK |
| `examples/plugins/` | Example plugins |
| `docs/` | Guides and reference |
| `scripts/` | Tooling, including the OpenTUI native library fetcher |

Read [docs/architecture.md](docs/architecture.md) first if you are touching the
boundary between Rust and TypeScript.

## Development setup

You need [Bun](https://bun.sh), the [Rust toolchain](https://rustup.rs), and
Git.

```sh
git clone https://github.com/fumaly/harmus && cd harmus
bun install                                  # TypeScript dependencies
sh scripts/fetch-opentui-native.sh           # OpenTUI native library
cd crates && cargo build && cargo test       # Rust core
cd .. && bun test                            # TypeScript tests
```

Run from the checkout without installing, using the offline mock model:

```sh
bun packages/harmus/src/bin.ts ask "read package.json and summarize" --model mock/echo
```

Check your environment with `harmus doctor`.

## Making changes

1. Fork the repository and create a branch from `main`:

   ```sh
   git checkout -b fix/short-description
   ```

2. Make your change. Keep pull requests focused on one logical change.
3. Add or update tests. Rust changes need `cargo test` coverage; TypeScript
   changes need `bun test` coverage.
4. Update the docs in `docs/` or the README if behaviour changes.
5. Add an entry under `[Unreleased]` in [CHANGELOG.md](CHANGELOG.md).
6. Run the checks below before pushing.

### Checks

```sh
# Rust
cd crates
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test

# TypeScript
cd ..
bun test
```

## Code style

Rust:

- Format with `cargo fmt` and keep `cargo clippy` clean.
- Return `Result` instead of panicking in library code.
- Keep provider-specific logic out of the tool implementations.

TypeScript:

- Use strict typing and avoid `any`.
- Keep the JSON-RPC types in sync with the Rust side when messages change.
- Keep the plugin SDK's public surface small and stable.

In general:

- Use clear names, and reserve comments for the reasons behind non-obvious
  code.
- Do not commit secrets, session transcripts (`.harmus/sessions/`), or local
  overrides (`harmus.local.md`).

## Commit messages

Use short, imperative subjects. [Conventional Commits](https://www.conventionalcommits.org)
are welcome but not required.

```
fix(core): respect .harmusignore in grep results
feat(cli): add --render flag to harmus context
docs: clarify model resolution order
```

## Pull requests

In the description, include:

- what changed and why
- how you tested it (commands, models, platforms)
- linked issues, for example `Fixes #123`
- screenshots or recordings for TUI changes

A maintainer will review the PR. Keep it up to date with `main` and respond to
review comments.

## Contributing a plugin

1. Scaffold with `harmus plugins create my-plugin`.
2. Build on `@fumaly/harmus-plugin-sdk`; see [docs/plugins.md](docs/plugins.md).
3. To include an example in this repo, put it under
   `examples/plugins/<name>/` with its own README.

## Reporting bugs

Include:

- `harmus version` and `harmus doctor` output, with secrets removed
- OS and architecture
- the model and provider you used
- steps to reproduce, the expected result, and the actual result
- relevant logs or session excerpts, with secrets removed

## Licensing

Harmus is released under the [MIT License](LICENSE). By submitting a
contribution, you agree that it will be licensed under the same terms.

## Code of conduct

Be respectful and constructive. Harassment and personal attacks are not
tolerated. Maintainers may remove comments, close issues, or ban participants
who do not follow this standard.
