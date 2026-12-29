# Docker

The official image is `ghcr.io/fumaly/harmus`, built for `linux/amd64` and
`linux/arm64` from the same verified release archive every other channel uses.

```sh
docker pull ghcr.io/fumaly/harmus:latest
```

## Run it

Interactive TUI in the current directory:

```sh
docker run --rm -it \
  -v "$PWD:/workspace" \
  -v harmus-data:/home/harmus/.harmus \
  -w /workspace \
  ghcr.io/fumaly/harmus:latest
```

Headless one-shot:

```sh
docker run --rm \
  -v "$PWD:/workspace" -w /workspace \
  -e ANTHROPIC_API_KEY \
  ghcr.io/fumaly/harmus:latest ask "summarize this repository"
```

Other commands work the same way (`doctor`, `models`, `update --check`,
`harmus-core …`); with no argument the container starts the TUI.

## What is in the image

- `debian:bookworm-slim` (glibc 2.36), a superset of the archive's glibc 2.31
  baseline. `--build-arg BASE_IMAGE=ubuntu:24.04` is available if you need a
  newer userland.
- Harmus in `/opt/harmus` with `bin/harmus` on `PATH`.
- A non-root `harmus` user (uid/gid 1000 when free, otherwise the next free id).
- `git`, `ca-certificates`, and the terminal tools Harmus shells out to.
- `/workspace` as the working directory, and `/home/harmus/.harmus` declared as
  the configuration volume.

No API key, token, or user data is baked into a layer. Credentials arrive at run
time from the environment or a mounted file.

## Mounting and persistence

| Mount | Purpose |
| --- | --- |
| `-v "$PWD:/workspace"` | the project Harmus works on |
| `-v harmus-data:/home/harmus/.harmus` | config, sessions, cache, skills usage |
| `-v ~/.gitconfig:/home/harmus/.gitconfig:ro` | optional: your git identity |

File ownership: the container user is uid 1000 by default. If your host user has
a different id, pass `--user "$(id -u):$(id -g)"` and make sure the mounted
`.harmus` volume is writable by it.

## Credentials

```sh
docker run --rm -it -e ANTHROPIC_API_KEY -v "$PWD:/workspace" -w /workspace \
  ghcr.io/fumaly/harmus:latest
```

`-e NAME` forwards the variable from your shell without writing it into the
command history of the image. For CI, use your runner's secret mechanism. For
local files, mount a `.env` you own and pass `--env-file` — never `COPY` it into
an image.

## Terminal support

- Interactive TUI: needs `-it` and a real TTY. On Windows use Windows Terminal or
  WSL; `winpty docker run -it …` also works.
- Truecolor and mouse reporting come from the host terminal; the image sets
  `TERM=xterm-256color` if `TERM` is unset.
- Signals: the entrypoint `exec`s Harmus, so `Ctrl-C` reaches the process and
  the container stops with the exit code Harmus returns.

## Version tags

| Tag | Meaning |
| --- | --- |
| `1.0.0` | exactly this release |
| `1.0`, `1` | the newest release in that series |
| `latest` | the newest stable release |

Pin a version in production; `latest` moves.

## Upgrading

Images are immutable. Do not run `harmus update --yes` inside a container: it
detects Docker, refuses to replace anything, and prints the host-side command.

```sh
docker pull ghcr.io/fumaly/harmus:latest
docker compose up -d --force-recreate
```

Your `harmus-data` volume survives the upgrade; configuration and sessions are
untouched.

## Docker Compose

`docker-compose.yaml` in the repository is a working example:

```sh
docker compose run --rm harmus          # interactive
docker compose run --rm harmus doctor   # diagnostics
```

It mounts the current directory at `/workspace`, keeps `harmus-data` for
`~/.harmus`, forwards `ANTHROPIC_API_KEY` and `OPENAI_API_KEY` from your shell,
and runs as a non-root user.

## Building the image yourself

```sh
docker build -t harmus:local .
```

The build downloads the release archive named by `HARMUS_VERSION`, verifies it
against the release `SHA256SUMS`, and installs it. To build from a local release
directory, serve it and point the build at the mirror:

```sh
python3 -m http.server 8765 --directory dist &
docker build --build-arg HARMUS_RELEASE_BASE=http://host.docker.internal:8765 \
             --build-arg HARMUS_VERSION=1.0.0 -t harmus:local .
```

`--build-arg BASE_IMAGE=ubuntu:24.04` overrides the base image.

Docker caches the install layer by build argument, not by the bytes behind the
URL. When the archive at `HARMUS_RELEASE_BASE` changes while the arguments stay
the same, rebuild with `--no-cache`, or the image keeps the earlier download.

## Verification and scanning

Release images are published with OCI labels, an SBOM, and build provenance, and
the pipeline runs Trivy and fails on fixable CRITICAL/HIGH findings.

```sh
docker buildx imagetools inspect ghcr.io/fumaly/harmus:1.0.0
trivy image ghcr.io/fumaly/harmus:1.0.0
```

## Limitations

- `linux/386`, `linux/arm/v7`, and `linux/riscv64` are not built.
- Nested Docker (Docker-in-Docker) is not configured; mount the host socket only
  if you accept it.
- The TUI inside a container needs a host terminal that reports a window size;
  some CI terminals do not.
