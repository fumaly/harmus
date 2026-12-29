# syntax=docker/dockerfile:1
#
# Official Harmus image. The image is built from the same verified release
# archive that Homebrew, Nix, the installer, and the npm packages use, so a
# container, a Homebrew install, and an archive install are the same build.
#
#   docker build -t ghcr.io/fumaly/harmus:1.0.0 .
#   docker run --rm -it -v "$PWD:/workspace" -v harmus-data:/home/harmus/.harmus \
#       ghcr.io/fumaly/harmus:1.0.0
#
# Build arguments:
#   HARMUS_VERSION   release to install (default: 1.0.0)
#   HARMUS_RELEASE_BASE  where the archive and SHA256SUMS live (default: the release)

# The base image must provide a glibc at least as new as the one the release
# binaries were built against. The published image uses debian:bookworm-slim
# (glibc 2.36) with binaries built on ubuntu-22.04; override with
# --build-arg BASE_IMAGE=… when testing artifacts built on a newer host.
ARG BASE_IMAGE=debian:bookworm-slim
FROM ${BASE_IMAGE} AS runtime

ARG TARGETARCH
ARG HARMUS_VERSION=1.0.0
ARG HARMUS_RELEASE_BASE=https://github.com/fumaly/harmus/releases/download/v${HARMUS_VERSION}

LABEL org.opencontainers.image.title="Harmus" \
      org.opencontainers.image.description="Harmus: a terminal coding agent" \
      org.opencontainers.image.source="https://github.com/fumaly/harmus" \
      org.opencontainers.image.url="https://github.com/fumaly/harmus" \
      org.opencontainers.image.documentation="https://github.com/fumaly/harmus/blob/main/docs/docker.md" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="${HARMUS_VERSION}" \
      org.opencontainers.image.base.name="docker.io/library/debian:bookworm-slim"       org.opencontainers.image.architecture="${TARGETARCH}"

ENV DEBIAN_FRONTEND=noninteractive \
    LANG=C.UTF-8 \
    LC_ALL=C.UTF-8 \
    TERM=xterm-256color \
    HOME=/home/harmus \
    HARMUS_INSTALL_METHOD=docker

RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl git less ripgrep \
 && rm -rf /var/lib/apt/lists/*

RUN case "${TARGETARCH}" in \
        amd64) target=linux-x64 ;; \
        arm64) target=linux-arm64 ;; \
        *) echo "harmus: unsupported architecture ${TARGETARCH}" >&2; exit 1 ;; \
    esac \
 && asset="harmus-v${HARMUS_VERSION}-${target}.tar.gz" \
 && mkdir -p /tmp/harmus /opt/harmus \
 && curl -fsSL "${HARMUS_RELEASE_BASE}/${asset}" -o "/tmp/harmus/${asset}" \
 && curl -fsSL "${HARMUS_RELEASE_BASE}/SHA256SUMS" -o /tmp/harmus/SHA256SUMS \
 && cd /tmp/harmus \
 && grep " ${asset}\$" SHA256SUMS > expected.txt \
 && sha256sum -c expected.txt \
 && tar -xzf "${asset}" -C /opt/harmus \
 && ln -sf /opt/harmus/bin/harmus /usr/local/bin/harmus \
 && ln -sf /opt/harmus/bin/harmus-core /usr/local/bin/harmus-core \
 && ln -sf /opt/harmus/bin/harmus-tui /usr/local/bin/harmus-tui \
 && rm -rf /tmp/harmus

# Never run as root. uid 1000 is preferred so a bind-mounted workspace keeps
# the usual ownership; some base images already use it, so fall back gracefully.
RUN set -eux; \
    if ! id -u harmus >/dev/null 2>&1; then \
        useradd --create-home --uid 1000 --shell /bin/bash harmus \
            || useradd --create-home --shell /bin/bash harmus; \
    fi; \
    mkdir -p /home/harmus/.harmus /workspace; \
    chown -R harmus:"$(id -gn harmus)" /home/harmus /workspace

WORKDIR /workspace
USER harmus

# `docker run -it ghcr.io/fumaly/harmus` opens the TUI; pass `ask "…"` or
# `doctor` for headless use.
ENTRYPOINT ["harmus"]
CMD ["tui"]
