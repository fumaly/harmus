# Install

How to install Harmus, pick a model, and update it. The installers, npm, and
Homebrew all install the same release archive; Nix builds the tagged source.

## Installers

Linux and macOS:

```sh
curl -fsSL https://harmus.sh/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://harmus.sh/install.ps1 | iex
```

The installer downloads the archive and `SHA256SUMS`, checks the checksum,
and unpacks into `~/.harmus` (Windows: `%LOCALAPPDATA%\Harmus`). The old
`bin/`, `lib/`, and `share/` are kept as `.backup-install-<version>` and
restored if the new `harmus` does not report the expected version. The
`bin` directory is added to your PATH and `install.json` is written for
`harmus update`. No Rust or Bun toolchain is needed.

```sh
sh install.sh --version <x.y.z>   # pin a release
sh install.sh --home /opt/harmus  # install root
sh install.sh --source <dir>      # build from a checkout; see below
```

`--repo <owner/name>` selects another release repository; every flag also
exists as a `HARMUS_`-prefixed environment variable (`HARMUS_VERSION`,
`HARMUS_HOME`). On a platform with no archive, such as an Intel Mac,
`install.sh` builds from source. The PowerShell installer takes `-Version`,
`-Home`, and `-Repo`; Windows has no source build.

## npm, Bun, pnpm, and Yarn

```sh
npm install -g harmus
bun add -g harmus
pnpm add -g harmus
yarn global add harmus      # Yarn Classic; Yarn 2+ has no global install
```

`harmus` is a Node shim (Node 16 or newer). The binaries come from an
optional platform package: `harmus-linux-x64`, `harmus-linux-arm64`,
`harmus-macos-arm64`, or `harmus-windows-x64`. No postinstall script
downloads anything and nothing is compiled. If your package manager was run
with `--no-optional`, also install the platform package:
`npm install -g harmus-linux-x64 harmus`.

## Homebrew

```sh
brew install fumaly/tap/harmus
```

## Nix

```sh
nix run github:fumaly/harmus               # run without installing
nix profile install github:fumaly/harmus   # install into your profile
```

As a flake input:

```nix
inputs.harmus.url = "github:fumaly/harmus";            # newest release
inputs.harmus.url = "github:fumaly/harmus/v<version>"; # pinned
```

Systems: `x86_64-linux`, `aarch64-linux`, `aarch64-darwin`. The package
compiles the tagged source, so the binary differs from the archive but
reports the same version.

## Build from source

```sh
git clone https://github.com/fumaly/harmus
cd harmus && sh install.sh --source "$(pwd)"
```

Needs `git`, Bun, and cargo. The script runs `bun install`, builds
`harmus-core` and `harmus-tui` in release mode, and writes a launcher that
runs the CLI from the checkout. `--skip-tui` leaves out the TUI. A source
checkout is read-only for `harmus update`; run `git pull` and rebuild.
Development builds: [CONTRIBUTING.md](../CONTRIBUTING.md).

## Archive contents and targets

```
bin/harmus            launcher; finds lib/ beside bin/ and runs the CLI on the bundled Bun
bin/harmus-core       the Rust agent engine
bin/harmus-tui        the OpenTUI terminal interface (Unix only)
lib/harmus.js         the bundled TypeScript CLI
lib/bun               the Bun runtime the CLI runs on
lib/sdk/              the plugin SDK sources
share/completions/    bash, zsh, and fish completions
share/licenses/       license notices
VERSION               the release version
harmus-manifest.json  build metadata for the release
```

| Target | Archive | Notes |
| --- | --- | --- |
| `linux-x64` | `harmus-v<version>-linux-x64.tar.gz` | glibc 2.31 or newer |
| `linux-arm64` | `harmus-v<version>-linux-arm64.tar.gz` | glibc 2.31 or newer |
| `macos-arm64` | `harmus-v<version>-macos-arm64.tar.gz` | Apple Silicon |
| `windows-x64` | `harmus-v<version>-windows-x64.zip` | CLI only; no TUI |

There are no musl (Alpine) or Intel macOS builds. Archives and `SHA256SUMS`
are at https://github.com/fumaly/harmus/releases; keep `lib/` and `share/`
beside `bin/`.

## Pick a model

```sh
harmus models                        # every model you can reach
export ANTHROPIC_API_KEY=sk-ant-... # or OPENAI_API_KEY, GEMINI_API_KEY, ...
harmus models --set anthropic/claude-sonnet-4-5-20250929
```

Keys are read from the environment. `--set` writes `"model"` to the
project's `.harmus/settings.json`; `--set-global` writes
`~/.harmus/config.json`. For a local model, start the runtime first
(`ollama serve`, or LM Studio), then `harmus models --set ollama/llama3.3`.
Details: [models.md](models.md).

```sh
harmus init                         # harmus.md, .harmus/, .harmusignore
harmus                              # the interactive TUI
harmus doctor                       # offline self-check; spends no tokens
```

## Update

`harmus update` with no flag only checks. Nothing is installed without
`--yes`.

| Flag | Effect |
| --- | --- |
| `--yes` | install the newest release in the channel |
| `--version <x.y.z>` | target one release |
| `--channel <name>` | `stable` (default) or `preview` for this check |
| `--status` | report from the local cache, no network |
| `--json` | machine-readable report |
| `--rollback` | restore the binaries kept by the last update |

In the TUI, `/update` checks, `/update yes` installs, and `/update rollback`
restores.

The report names the detected installation and the command that updates
it. Detection checks `HARMUS_INSTALL_METHOD` or `HARMUS_LAUNCHER`,
`install.json`, the executable path (`/nix/store`, `node_modules`, a
Homebrew prefix), and `lib/harmus.js` beside `bin/`; else manual.

| Source | `harmus update --yes` |
| --- | --- |
| Installer (`~/.harmus`) | downloads, verifies the SHA-256, and replaces `bin/`, `lib/`, `share/`; the old tree stays as `.backup-<old>-to-<new>` |
| npm, Bun, pnpm, Yarn | runs the manager's upgrade command (`npm install -g harmus@latest`, `bun add -g harmus@latest`, `pnpm add -g harmus@latest`, `yarn global add harmus@latest`) |
| Homebrew | runs `brew upgrade harmus` |
| Nix | prints `nix profile upgrade '.*harmus.*'` or `nix flake update harmus`; never writes to the store |
| Source checkout | prints `git pull` and a rebuild; the tree is read-only |
| Manual | prints the releases page; nothing is replaced |

Channel and notice settings live under `updates` in `~/.harmus/config.json`
(`channel`, `enabled`, `notify`, `startupCheck`, `checkIntervalHours`,
`timeoutSecs`). Environment: `HARMUS_UPDATE=off` disables checks,
`HARMUS_UPDATE_OFFLINE=1` never touches the network,
`HARMUS_UPDATE_CHANNEL` overrides the channel, and `HARMUS_UPDATE_CACHE_DIR`
moves the release cache (default `~/.harmus/update/`).

## Uninstall and file locations

Use the command that matches the install: `npm uninstall -g harmus` (or
the equivalent for Bun, pnpm, or Yarn), `brew uninstall harmus`,
`nix profile remove harmus`. For the installer, delete `~/.harmus`
(`%LOCALAPPDATA%\Harmus` on Windows) and the PATH lines it added to your
shell profile.

Every uninstall leaves `~/.harmus` (config, release cache, global plugins
and skills) and the project files (`.harmus/`, `harmus.md`, `.harmusignore`)
in place; see [context-files.md](context-files.md).

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| `harmus: no binaries are published for <os>/<arch>` | no build for that platform; build from source |
| `libc.so.6: version 'GLIBC_...' not found` | the distribution is older than glibc 2.31; build from source |
| `the optional package harmus-<target> is missing` | optional dependencies were skipped; `npm install -g harmus-<target>` |
| `harmus-tui` refuses to start | stdin and stdout must be a TTY (`ssh -t` over SSH); `ask`, `review`, and `verify` work without one |
| `... is managed outside the updater` | a source checkout; `git pull` and rebuild |

More in [troubleshooting.md](troubleshooting.md); every command in
[cli-reference.md](cli-reference.md).
