# fumaly/homebrew-tap

Homebrew formulae for [Harmus](https://github.com/fumaly/harmus), a terminal
coding agent with a Rust engine and an OpenTUI interface.

## Install

```sh
brew tap fumaly/tap
brew install harmus
```

Or in one command, without tapping first:

```sh
brew install fumaly/tap/harmus
```

This installs the official prebuilt release for your platform. Nothing is
compiled, and you do not need Rust or Bun: the archive carries the Bun runtime
the CLI uses.

## Supported platforms

| Platform | Archive |
| --- | --- |
| macOS Apple Silicon | `harmus-v<version>-macos-arm64.tar.gz` |
| macOS Intel | `harmus-v<version>-macos-x64.tar.gz` |
| Linux x86_64 | `harmus-v<version>-linux-x64.tar.gz` |
| Linux ARM64 | `harmus-v<version>-linux-arm64.tar.gz` |

Every download is verified against the SHA-256 in the formula.

## Update

```sh
brew update
brew upgrade harmus
```

`harmus update` recognises a Homebrew installation and tells you to run
`brew upgrade harmus`; it never edits files inside the Cellar.

## Uninstall

```sh
brew uninstall harmus
brew untap fumaly/tap          # optional
rm -rf ~/.harmus               # optional: configuration and sessions
```

## Where releases come from

Formulae install archives from the GitHub releases of
[fumaly/harmus](https://github.com/fumaly/harmus/releases). The formula is
generated from that release's `SHA256SUMS` by
`scripts/gen-formula.sh` in the Harmus repository, so the version, the URLs, and
the checksums always come from the same source.

## First run

```sh
harmus doctor        # environment, install source, update channel
harmus models        # choose a model
harmus               # the interactive TUI
```

Documentation: [installation](https://github.com/fumaly/harmus/blob/main/docs/installation.md) ·
[updates](https://github.com/fumaly/harmus/blob/main/docs/updates.md) ·
[homebrew notes](https://github.com/fumaly/harmus/blob/main/docs/homebrew.md)

## Adding a formula

```sh
cp Formula/harmus.rb /path/to/homebrew-tap/Formula/harmus.rb
cd /path/to/homebrew-tap && git add Formula/harmus.rb && git commit -m "harmus 1.0.0"
```
