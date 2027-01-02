# Changelog

Notable changes to Harmus. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- CI builds the desktop app on Linux, macOS, and Windows, runs its tests, and
  renders one headless frame on Linux, so a Rune API change fails on the pull
  request. The crate's transcript parsing and streaming now have unit tests.
- `apps/web/vercel.json` deploys the web app to Vercel with `jango build
  --target vercel`; CI runs the same command.

### Fixed

- `skills::tests::project_skill_shadows_global_skill` set `HARMUS_HOME` while
  other tests were running. The test binary is parallel and the variable is
  process-wide, so a neighbouring test could discover that temporary home's
  global skill and count three skills instead of two. `discover` now takes the
  global directory as an argument, and the tests pass a temporary one instead
  of changing the environment.
- The release workflow failed at `build windows-x64`: every build job ran the
  web app's `jango build`, and jango-web 0.4.2 validates its own output with
  `path.includes("/client/")`, which never matches a Windows path. The web app
  is now built once in `verify sources` and unpacked by each build job, and the
  archive build fails if it is missing instead of warning.
- `cargo test --locked` failed on a stale `crates/Cargo.lock`, and `cargo fmt
  --check` and clippy failed on `harmus-tui`. `scripts/sync-version.mjs` now
  also propagates `VERSION` to `harmus-launcher`, `apps/web`, and
  `apps/desktop`, and `scripts/check-version.sh` reads both lock files and both
  apps, so that drift fails with a clear message instead.
- The desktop app compiles against its pinned Rune revision again: theme
  tokens come from `tok::Theme`, `TextEdit.text` is a field, press handlers
  take only the state, and a row field no longer shadows the `text` builder.

## [1.1.2] - 2027-01-02

The web app, the desktop app, and `harmus connect`.

### Added

- `harmus connect` starts a local server that pairs the web app at
  https://app.harmus.sh with this machine. It prints a pairing link, opens the
  browser, and runs until Ctrl+C. `--lan` lets another device on the network
  connect, `--local` opens the copy served from this machine, `--json` prints
  one JSON object for other programs.
- The web app ([apps/web](apps/web), built with Jango): sessions, transcripts,
  a composer, and approval prompts from the browser. It is served by
  `harmus connect` from `share/web/` in the archive, and from app.harmus.sh.
- The desktop app ([apps/desktop](apps/desktop), built with Rune): sessions,
  transcript, composer, and approvals in a native window, with `harmus
  connect` started for the selected folder.
- `/connect` and `/connect stop` in the TUI.
- `connect` in the bash, zsh, and fish completions.
- Install URLs moved to `https://harmus.sh/install.sh` and
  `https://harmus.sh/install.ps1`.

### Changed

- The documentation was rewritten to be shorter: install, updates,
  distribution, and Nix are one page; the six agent-feature pages are one page;
  release audits and per-release note files are gone. Facts that the old pages
  got wrong are corrected where they were checked.

## [1.1.1] - 2027-01-01

1.1.1 supersedes the withdrawn 1.1.0.

### Fixed

- The npm publish job restores executable bits on `bin/*` and `lib/bun` after
  downloading release artifacts, so `harmus` starts after `npm install -g`.
- Short ids keep their counter when the clock is coarse, so parallel test
  runs no longer share temporary directories.

### Removed

- Docker distribution. The supported channels are the archive installers, npm,
  Homebrew, and Nix.

## [1.1.0] - 2027-01-01

> Withdrawn: the npm packages were published without executable bits. Use
> 1.1.1 or later.

### Added

- Development modes (`architect`, `coding`, `debug`, `review`, `research`,
  `refactor`, `test`) with enforced write scopes, tool sets, and completion
  requirements: `--mode`, `HARMUS_MODE`, `/mode`, `harmus modes`.
- Execution strategies (`direct`, `planned`, `orchestrated`,
  `research-first`, `verify-first`) with bounded escalation: `--strategy`,
  `HARMUS_STRATEGY`.
- A completion verdict on every run (`verified`, `unverified`, `reported`,
  `incomplete`), exposed as `report.audit` in `harmus ask --json`.
- `harmus answer` and `/answer`: repository answers with file and line
  citations.
- `harmus sessions branch` and `/branch`: fork a transcript into a new session.
- `harmus doctor --report`: a local diagnostic report with secrets redacted.

## [1.0.0] - 2026

First release: the Rust core, the OpenTUI TUI, the Bun CLI, plugins, sessions,
MCP client, the updater, and the archive, npm, Homebrew, and Nix channels.

Earlier tags: [v0.1.0](https://github.com/Fumaly/harmus/releases/tag/v0.1.0),
[v0.9.0](https://github.com/Fumaly/harmus/releases/tag/v0.9.0).
