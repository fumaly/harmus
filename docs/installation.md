# Installing Harmus

Harmus v1.0.0 is distributed as one verified build per platform. Every channel
below installs the same archive:

```
bin/harmus          launcher: starts the CLI with the bundled Bun runtime
bin/harmus-core     the Rust agent engine
bin/harmus-tui      the OpenTUI terminal interface
lib/harmus.js       the bundled TypeScript CLI
lib/bun             the Bun runtime the CLI runs on
lib/sdk/            the plugin SDK sources
share/completions/  bash, zsh, and fish completions
share/licenses/     license notices (Harmus, OpenTUI and its dependencies)
VERSION             the release version
harmus-manifest.json  version, commit, target, tools, provenance
README.md CHANGELOG.md LICENSE
```

You do **not** need Rust or Bun installed. The release carries its own runtime.

## Supported platforms

| Target | Archive | Notes |
| --- | --- | --- |
| `linux-x64` | `harmus-v1.0.0-linux-x64.tar.gz` | glibc 2.31 or newer |
| `linux-arm64` | `harmus-v1.0.0-linux-arm64.tar.gz` | glibc 2.31 or newer |
| `macos-x64` | `harmus-v1.0.0-macos-x64.tar.gz` | Intel Macs, macOS 12+ |
| `macos-arm64` | `harmus-v1.0.0-macos-arm64.tar.gz` | Apple Silicon, macOS 12+ |
| `windows-x64` | `harmus-v1.0.0-windows-x64.zip` | CLI; the TUI is not built for Windows |

musl (Alpine) builds are **not** published. On Alpine, use the Docker image or
build from source.

## npm, Bun, pnpm, and Yarn

```sh
npm install -g @fumaly/harmus
bun add -g @fumaly/harmus
pnpm add -g @fumaly/harmus
yarn global add @fumaly/harmus      # Yarn Classic (1.x)
```

The main package is a small shim. The binaries for your platform arrive as an
optional dependency — `@fumaly/harmus-linux-x64`, `-linux-arm64`, `-macos-x64`,
`-macos-arm64`, `-windows-x64` — which the package manager installs only when
the operating system and CPU match. Nothing is downloaded by a postinstall
script, and no package manager compiles anything.

Installing inside a project (`npm install @fumaly/harmus`) also works; run it
with `npx harmus` or `./node_modules/.bin/harmus`.

Optional dependencies must be enabled. With `npm --no-optional` or
`pnpm --no-optional`, install the platform package yourself:

```sh
npm install -g @fumaly/harmus-linux-x64 @fumaly/harmus
```

Yarn notes:

- Yarn Classic (1.22) supports `yarn global add @fumaly/harmus`. It resolves the
  optional platform packages at install time, so the registry must be reachable.
- Modern Yarn (2+) has no global install. Use it in a project
  (`yarn add @fumaly/harmus`, then `yarn harmus`) or run it without installing
  with `yarn dlx @fumaly/harmus`.

Uninstall: `npm uninstall -g @fumaly/harmus` (or the matching Bun, pnpm, or Yarn
command). Configuration in `~/.harmus` is left in place.

## Homebrew

Homebrew formulae are maintained in a separate tap,
[`fumaly/homebrew-tap`](https://github.com/fumaly/homebrew-tap), which covers
every fumaly project. They are not part of this repository's release pipeline.

```sh
brew tap fumaly/tap
brew install harmus
# or in one line:
brew install fumaly/tap/harmus
```

The formula installs the same release archive as every other channel, so there
is no build step and no Bun dependency. `harmus update` recognises a Homebrew
prefix, refuses to touch it, and prints `brew upgrade harmus`.

If `brew install` reports that the formula cannot be found, the tap has not
published a formula for the current release yet. Use npm, the installer, or
Docker in the meantime; `harmus update --check` still works.

## Docker

```sh
docker run --rm -it \
  -v "$PWD:/workspace" \
  -v harmus-data:/home/harmus/.harmus \
  -w /workspace \
  ghcr.io/fumaly/harmus:latest
```

See [docker.md](docker.md) for headless use, credentials, and upgrades.

## Nix

```sh
nix run github:fumaly/harmus
nix profile install github:fumaly/harmus
```

See [nix.md](nix.md), including NixOS and declarative update notes.

## Official installer

Linux and macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/fumaly/harmus/main/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/fumaly/harmus/main/install.ps1 | iex
```

The installer downloads `SHA256SUMS` and the archive for your platform, verifies
the checksum, unpacks into `~/.harmus` (Windows: `%LOCALAPPDATA%\Harmus`), moves
the previous `bin/`, `lib/`, and `share/` aside, and then requires the new
`harmus` to report the expected version before it reports success. If anything
fails, the previous installation is restored.

```sh
sh install.sh --version 1.0.0     # pin a release
sh install.sh --home /opt/harmus  # choose the prefix
sh install.sh --source .          # build from a checkout instead
```

Installs made by the installer are marked in `~/.harmus/install.json`, which is
how `harmus update` knows it may replace them.

## Manual archive install

```sh
curl -fsSLO https://github.com/fumaly/harmus/releases/download/v1.0.0/harmus-v1.0.0-linux-x64.tar.gz
curl -fsSLO https://github.com/fumaly/harmus/releases/download/v1.0.0/SHA256SUMS
sha256sum -c SHA256SUMS --ignore-missing
mkdir -p ~/.local/opt/harmus && tar -xzf harmus-v1.0.0-linux-x64.tar.gz -C ~/.local/opt/harmus
ln -s ~/.local/opt/harmus/bin/harmus ~/.local/bin/harmus
```

The launcher finds `lib/` beside its own `bin/` directory, so keep the archive
layout intact. An unmarked layout is treated as a manual installation:
`harmus update --yes` can replace it in place, and `harmus update` always says
what it will do first.

## First run

```sh
harmus doctor                  # environment, install source, update channel
harmus models                  # pick a model (API or local runtime)
harmus models --set ollama/llama3.3
harmus init                    # scaffold harmus.md, .harmus/, .harmusignore
harmus                         # the interactive TUI
harmus ask "summarize this repo"
```

`harmus doctor` is the right first command: it checks the runtime, the engine,
the TUI, the terminal, the workspace, the agent directory, the model, and the
update channel, and it tells you what to fix.

## Requirements and configuration

- Configuration: `~/.harmus/` (`config.json`, sessions, cache, skills usage).
  Override with `HARMUS_HOME` or `HARMUS_AGENT_DIR`.
- Credentials: provider keys come from the environment (`ANTHROPIC_API_KEY`,
  `OPENAI_API_KEY`, `GEMINI_API_KEY`, …) or `harmus models --set`. Harmus does
  not need to write them anywhere.
- Network: an update check and the model provider are the only outbound calls.
  `HARMUS_UPDATE_OFFLINE=1` disables the first; `updates.enabled=false` does the
  same through configuration.

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| `harmus: no binaries are published for linux/riscv64` | Your platform has no build; use the Docker image or build from source |
| `libc.so.6: version 'GLIBC_2.39' not found` | Your distribution is older than the archive's glibc floor (2.31). Use a newer distribution, the Docker image, or a source build |
| `the optional package @fumaly/harmus-linux-x64 is missing` | Optional dependencies were skipped: install the platform package explicitly |
| `harmus-tui` refuses to start | The TUI needs an interactive terminal; `ask`, `review`, and `verify` work without one |
| Update says "managed outside the updater" | The tree is a source checkout or packager build; update it the way it was installed |

More: [troubleshooting.md](troubleshooting.md) · [updates.md](updates.md) ·
[cli-reference.md](cli-reference.md)
