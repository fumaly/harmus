# Homebrew

Harmus is distributed through a tap: `fumaly/tap`.

```sh
brew tap fumaly/tap
brew install harmus
# or in one line
brew install fumaly/tap/harmus
```

The formula installs the release archive, so there is no build step, no Rust
toolchain, and no `bun` formula dependency: the archive carries the Bun runtime
the CLI uses.

## Supported platforms

| Platform | Archive |
| --- | --- |
| macOS Apple Silicon | `harmus-v1.0.0-macos-arm64.tar.gz` |
| macOS Intel | `harmus-v1.0.0-macos-x64.tar.gz` |
| Linux x86_64 | `harmus-v1.0.0-linux-x64.tar.gz` |
| Linux ARM64 | `harmus-v1.0.0-linux-arm64.tar.gz` |

Each URL has its own SHA-256 in the formula; Homebrew verifies the download
before it installs anything.

## What gets installed

- `libexec/` — the archive layout: `bin/`, `lib/`, `share/`.
- `bin/harmus`, `bin/harmus-core`, `bin/harmus-tui` — symlinks into `libexec`,
  so the launcher still resolves `lib/` beside its own `bin/`.
- `share/bash-completion/completions/harmus`, `share/zsh/site-functions/_harmus`,
  `share/fish/vendor_completions.d/harmus.fish`.

Configuration and sessions live in `~/.harmus`, outside the Cellar.

## Updating

```sh
brew upgrade harmus
```

`harmus update` detects a Homebrew prefix and prints exactly that command; it
never replaces files inside the Cellar. After an upgrade, `brew cleanup` removes
the old version. An update to a new major version is just a normal `brew
upgrade` — Homebrew never auto-upgrades for you.

## Uninstalling

```sh
brew uninstall harmus
brew untap fumaly/tap        # optional
rm -rf ~/.harmus             # optional: removes config and sessions
```

## Verifying the formula

```sh
brew audit --strict fumaly/tap/harmus
brew info fumaly/tap/harmus
brew test harmus
```

The `test` block runs `harmus version`, `harmus-core version`, and
`harmus update --status`, and requires the update engine to identify the
installation as Homebrew.

## The tap repository

`homebrew-tap/` in this repository is the exact content of
[`fumaly/homebrew-tap`](https://github.com/fumaly/homebrew-tap):

```
homebrew-tap/
├── Formula/
│   └── harmus.rb
└── README.md
```

Copy both into the tap repository (the directory name must be `homebrew-tap`,
which is what makes `brew tap fumaly/tap` work). The formula in this repository
is regenerated from the real release checksums:

```sh
curl -fsSLO https://github.com/fumaly/harmus/releases/download/v1.0.0/SHA256SUMS
sh scripts/gen-formula.sh SHA256SUMS
```

Until every archive exists, `homebrew-tap/Formula/harmus.rb` carries a
`PRE-RELEASE TEMPLATE` header and all-zero checksums for the platforms that have
not been built; `brew install` refuses those on purpose. Run the command above
after the release and the header disappears.

## Troubleshooting

| Symptom | Fix |
| --- | --- |
| `SHA256 mismatch` | The formula and the release disagree; re-run `scripts/gen-formula.sh` with the published `SHA256SUMS` |
| `Error: harmus: undefined method 'on_arm'` | Homebrew is too old; `brew update` first |
| `harmus: command not found` | `brew doctor` and check that `$(brew --prefix)/bin` is on `PATH` |
| Update says "manual installation" | The Cellar path was not recognised; set `HARMUS_INSTALL_METHOD=homebrew` |
