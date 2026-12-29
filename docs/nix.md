# Nix

Harmus ships a flake with `packages`, `apps`, a `devShell`, and a formatter.

```sh
nix run github:fumaly/harmus                       # run the TUI
nix run github:fumaly/harmus -- ask "summarize"    # one-shot
nix profile install github:fumaly/harmus           # install into your profile
```

```nix
# as a flake input
inputs.harmus.url = "github:fumaly/harmus";
```

## Outputs

| Output | Contents |
| --- | --- |
| `packages.default`, `packages.harmus` | launcher, engine, TUI, CLI bundle, plugin SDK, completions |
| `apps.default`, `apps.harmus` | `harmus` |
| `devShells.default` | cargo, rustc, rustfmt, clippy, bun, curl, unzip, jq |
| `formatter` | `nixfmt-rfc-style` |

Exposed systems: `x86_64-linux`, `aarch64-linux`, `x86_64-darwin`,
`aarch64-darwin`. Each one has an OpenTUI native library with a pinned hash; any
other system fails evaluation with a clear message instead of silently building
something unsupported.

The flake pins nixpkgs 26.05 and commits `flake.lock`. 26.05 supports
`x86_64-darwin` and still ships an Intel Bun build; `nixos-unstable` dropped
both, so evaluating the Intel macOS output there fails before the package is
reached.

## How the package is built

`nix/package.nix` builds Harmus **from source at the commit the flake points
at**, using `rustPlatform.buildRustPackage`:

- Rust dependencies come from `crates/Cargo.lock` (`cargoLock.lockFile`), so the
  build is reproducible and offline.
- The OpenTUI native library (`opentui-native` 0.9.18) is a fixed-output
  derivation, `fetchzip` with a real per-platform SHA-256. `OPENTUI_LIB_DIR`
  points the Rust build at it, which is how `harmus-tui` links.
- The CLI bundle is produced during the build with `bun build --target=bun`, and
  the plugin SDK is copied beside it into `$out/lib/harmus/`.
- `harmus` is wrapped with `makeWrapper` so it finds the CLI bundle
  (`HARMUS_CLI`) and a Bun runtime (`HARMUS_BUN`, from the nixpkgs `bun`
  package). You do not install Bun yourself, and nothing is downloaded when you
  run it.
- Completions are installed with `installShellFiles` (`--bash`, `--zsh`,
  `--fish`), so `share/bash-completion` and `share/zsh/site-functions` are
  populated.

Because the package compiles the tagged source, it produces its own binary
rather than the release archive that npm, Homebrew, and Docker install. The
version and commit are the same, and the derivation is hash-verified, but the
artifact is not byte-identical to the archive. That trade is deliberate: a
source derivation from a fixed input is what Nix can cache and audit, and it
needs no download of a foreign prebuilt binary.

```sh
nix develop github:fumaly/harmus
cd crates && cargo build
```

## Updating

Nix owns the store, so Harmus never writes there. `harmus update` recognises a
`/nix/store` path, prints the correct procedure, and changes nothing.

Profile installs:

```sh
nix profile upgrade '.*harmus.*'
```

Flake input in your own configuration:

```sh
nix flake update harmus
sudo nixos-rebuild switch --flake .#hostname
```

Pinned to one release, with no surprise upgrades:

```nix
inputs.harmus.url = "github:fumaly/harmus/v1.0.0";
```

`nix flake update` moves the input to the newest tag; the derivation hash
changes with it, so a rollback is `git checkout` of your lock file.

## Removing

```sh
nix profile remove harmus
```

Configuration in `~/.harmus` is not touched by Nix.

## NixOS notes

- `programs.git.enable = true;` is expected; Harmus shells out to `git`.
- System-wide install:
  `environment.systemPackages = [ inputs.harmus.packages.${pkgs.system}.default ];`
- Harmus works headless (`ask`, `verify`, `doctor`) in a systemd unit; the TUI
  needs a terminal.
- If your machine has no builder for `aarch64-darwin`, use
  `nix build --system aarch64-darwin` with a remote builder, or install the
  Homebrew formula on macOS instead.

## Verifying what you get

```sh
nix build github:fumaly/harmus --print-out-paths
$(nix build github:fumaly/harmus --print-out-paths)/bin/harmus version
```

CI evaluates the flake and builds `packages.default` on `x86_64-linux`, so a
broken hash or a missing platform fails before a tag is published.
