# Distribution

This page describes how a release is built, what it contains, and how each
channel gets it.

## One build per platform

Everything comes from the release archives built by
`.github/workflows/release.yml` and `scripts/build-dist.sh`. The npm packages,
the Homebrew formula in
[`fumaly/homebrew-tap`](https://github.com/fumaly/homebrew-tap), the Docker
image, and the official installers all install that same archive. Nothing is
rebuilt per channel, so a Homebrew user and an npm user run the same binaries.
The Nix package builds the tagged source with its own toolchain.

## Targets

| Target | Runner | Archive |
| --- | --- | --- |
| `linux-x64` | `ubuntu-24.04`, inside an `ubuntu:20.04` container (glibc 2.31) | `harmus-v1.0.0-linux-x64.tar.gz` |
| `linux-arm64` | `ubuntu-24.04-arm`, same container | `harmus-v1.0.0-linux-arm64.tar.gz` |
| `macos-arm64` | `macos-latest` | `harmus-v1.0.0-macos-arm64.tar.gz` |
| `windows-x64` | `windows-2022` | `harmus-v1.0.0-windows-x64.zip` |

Only targets that build and pass their own smoke test are published. The
pipeline cannot ship a partial set, because the `release` job needs every
`verify-archive` job.

There is no musl build. Alpine users run the Docker image or build from source.

Linux binaries link against the glibc of the machine that builds them, so run
`scripts/build-dist.sh --target linux-x64` inside `ubuntu:20.04` when the
archive has to run on older distributions, as the release pipeline does. A
build on a current host produces an archive that only runs on that generation
of glibc. `scripts/check-linux-glibc.sh` prints the floor of whatever you
built. Set `CARGO_TARGET_DIR` to keep such a build out of the host's
`crates/target`.

## Archive layout

```
bin/harmus                  launcher (finds lib/ beside bin/)
bin/harmus-core             Rust engine
bin/harmus-tui              OpenTUI interface
lib/harmus.js               bundled CLI (single file, bun build)
lib/bun                     Bun runtime the CLI runs on
lib/sdk/                    plugin SDK sources (package.json + src)
share/completions/          harmus.bash, harmus.zsh, harmus.fish
share/licenses/             Harmus, OpenTUI, FFmpeg, and dependency notices
VERSION                     "1.0.0"
harmus-manifest.json        version, commit, target, os, arch, tool versions, provenance
README.md CHANGELOG.md LICENSE
```

Every channel depends on this layout. The launcher resolves `lib/` from its own
location, the npm platform packages copy the tree verbatim, the Homebrew
formula installs it into `libexec` and links `bin/*`, and the update engine
replaces `bin/`, `lib/`, and `share/` as a unit.

## Release assets

| Asset | Purpose |
| --- | --- |
| `harmus-v1.0.0-<target>.tar.gz` / `.zip` | the archive for one platform |
| `SHA256SUMS` | one line per archive, compatible with `sha256sum -c` |
| `release-manifest.json` | version, per-asset SHA-256 and size, target metadata, provenance |
| `SBOM.spdx.json` | SPDX SBOM for the release assets |

Build provenance attestations are attached to every archive with
`actions/attest-build-provenance`, so `gh attestation verify` can check that an
archive came from this repository's workflow.

```sh
gh attestation verify harmus-v1.0.0-linux-x64.tar.gz --repo fumaly/harmus
sha256sum -c SHA256SUMS --ignore-missing
```

## Build reproducibility

- `SOURCE_DATE_EPOCH` comes from the commit time. The tar and zip writers add
  entries in sorted order with fixed ownership and timestamps.
- The JavaScript bundle is built once per platform with `bun build
  --target=bun`. `lib/bun` is the upstream runtime pinned in
  `scripts/bun-runtime.json` and checked by SHA-256 during the build.
- Dependencies are locked in `crates/Cargo.lock` and `bun.lock`.
- `scripts/check-version.sh` fails when `VERSION`, the Cargo workspace, and the
  TypeScript packages disagree.

Reproducibility is per-platform, not bit-for-bit across machines. Cargo and Bun
do not promise identical binaries across hosts. What is guaranteed is that
the archive channels ship the artefacts of one CI run with the same checksums.

## Local builds

```sh
bash scripts/build-dist.sh                        # host target
bash scripts/build-dist.sh --target linux-x64
bash scripts/build-dist.sh --no-archive --no-npm  # binaries only
```

Output goes to `dist/` (gitignored): the archive, its `.sha256` file,
`SHA256SUMS`, `manifest-<target>.json`, the unpacked `stage-<target>/`, and
`npm/` with the main package and the platform packages.

To exercise a channel locally, serve `dist/` over HTTP and point the tools at
it:

```sh
python3 -m http.server 8765 --directory dist &
HARMUS_RELEASE_BASE=http://127.0.0.1:8765 HARMUS_HOME=/tmp/harmus sh install.sh
docker build --build-arg HARMUS_RELEASE_BASE=http://host.docker.internal:8765 .
```

## Publishing

1. `bash scripts/check-version.sh` and the full test suite pass.
2. Tag `v1.0.0` and push the tag. That starts `release.yml`.
3. `verify-sources` runs formatting, clippy, and the Rust and TypeScript tests.
4. `build` produces archives, npm packages, and manifests per target.
5. `verify-archive` downloads each artifact on its own platform, verifies
   `SHA256SUMS`, runs the binaries, and starts the TUI under a PTY.
6. `release` assembles `SHA256SUMS`, `release-manifest.json`, the SBOM, and the
   attestations, writes the release notes from `CHANGELOG.md`, and publishes the
   GitHub release.
7. `npm` publishes the platform packages, then `harmus`, with `--provenance`.
8. `docker` builds and pushes `ghcr.io/fumaly/harmus` for `linux/amd64` and
   `linux/arm64` with tags `1.0.0`, `1.0`, `1`, and `latest`, then scans the
   image and fails on fixable CRITICAL or HIGH findings.

Homebrew is not a job in this pipeline. The tap repository
[`fumaly/homebrew-tap`](https://github.com/fumaly/homebrew-tap) owns its
formulae and generation workflow. It reads `SHA256SUMS` from the published
release, so a Harmus release never has to write to a second repository.

CI permissions are least-privilege: `contents: read` at the top level, and
write access only in the jobs that need it (`contents: write` for the release,
`packages: write` for GHCR, `id-token: write` for provenance and npm).

## Release metadata in the product

- `VERSION` is the single source of truth. `crates/harmus-core/build.rs`
  exposes it to Rust, `packages/harmus/src/version.ts` (generated at build
  time) exposes it to TypeScript, and `scripts/build-npm.sh` writes it into
  every `package.json`.
- `harmus --version`, `harmus version`, `harmus-core version`, `harmus-tui
  version`, the TUI header, and the Docker OCI labels report the same string.
- `harmus-manifest.json` inside each archive records what produced it.
