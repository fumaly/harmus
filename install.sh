#!/usr/bin/env sh
# Harmus installer — Linux and macOS.
#
#   curl -fsSL https://raw.githubusercontent.com/fumaly/harmus/main/install.sh | sh
#
# Installs the official release archive for this platform into ~/.harmus:
# the `harmus` launcher, the Rust engine `harmus-core`, the OpenTUI interface
# `harmus-tui`, the bundled CLI, and the Bun runtime it needs. No Rust or Bun
# toolchain is required.
#
# Options (flags, or the matching environment variables):
#   --version <x.y.z>   release to install          (HARMUS_VERSION, default: newest stable)
#   --home <dir>        install root               (HARMUS_HOME, default: ~/.harmus)
#   --repo <owner/name> releases repository       (HARMUS_REPO, default: fumaly/harmus)
#   --source [<dir>]    build from a checkout      (HARMUS_SRC_DIR)
#   --skip-tui          skip harmus-tui on a source build (HARMUS_SKIP_TUI=1)
#   --help
#
# The archive and its SHA-256 are downloaded from the GitHub release and checked
# before anything is unpacked. The previous installation is kept as
# .backup-install-<version> until the new binaries report the expected version.

set -eu

REPO="${HARMUS_REPO:-fumaly/harmus}"
HOME_DIR="${HARMUS_HOME:-$HOME/.harmus}"
VERSION="${HARMUS_VERSION:-}"
MODE="auto"
SRC_DIR="${HARMUS_SRC_DIR:-}"
SKIP_TUI="${HARMUS_SKIP_TUI:-0}"
BIN_DIR="$HOME_DIR/bin"

say() { printf '\033[36mharmus:\033[0m %s\n' "$1"; }
warn() { printf '\033[33mharmus:\033[0m %s\n' "$1" >&2; }
die() { printf '\033[31mharmus:\033[0m %s\n' "$1" >&2; exit 1; }

while [ $# -gt 0 ]; do
        case "$1" in
        --version) VERSION="$2"; shift 2 ;;
        --home) HOME_DIR="$2"; BIN_DIR="$HOME_DIR/bin"; shift 2 ;;
        --repo) REPO="$2"; shift 2 ;;
        --source)
                MODE="source"
                shift
                if [ $# -gt 0 ] && [ "${1#-}" = "$1" ]; then
                        SRC_DIR="$1"
                        shift
                fi
                ;;
        --prebuilt) MODE="prebuilt"; shift ;;
        --skip-tui) SKIP_TUI=1; shift ;;
        --help | -h)
                sed -n '2,30p' "$0" | sed 's/^# \{0,1\}//'
                exit 0
                ;;
        *) die "unknown flag: $1" ;;
        esac
done

platform_target() {
        case "$(uname -s)-$(uname -m)" in
        Linux-x86_64 | Linux-amd64) echo "linux-x64" ;;
        Linux-aarch64 | Linux-arm64) echo "linux-arm64" ;;
        Darwin-arm64) echo "macos-arm64" ;;
        Darwin-x86_64) echo "macos-x64" ;;
        *) echo "" ;;
        esac
}

sha256_of() {
        if command -v sha256sum >/dev/null 2>&1; then
                sha256sum "$1" | awk '{ print $1 }'
        elif command -v shasum >/dev/null 2>&1; then
                shasum -a 256 "$1" | awk '{ print $1 }'
        else
                return 1
        fi
}

latest_version() {
        curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" 2>/dev/null |
                sed -nE 's/.*"tag_name": *"v?([^"]*)".*/\1/p' | head -n 1
}

# --- prebuilt release ------------------------------------------------------
install_prebuilt() {
        target="$(platform_target)"
        [ -n "$target" ] || die "no prebuilt release for $(uname -s)/$(uname -m); use --source"

        if [ -z "$VERSION" ]; then
                VERSION="$(latest_version || true)"
                [ -n "$VERSION" ] || die "could not determine the newest release; pass --version"
        fi

        asset="harmus-v$VERSION-$target.tar.gz"
        # HARMUS_RELEASE_BASE points the installer at a mirror (used by the
        # distribution tests); the default is the GitHub release.
        base="${HARMUS_RELEASE_BASE:-https://github.com/$REPO/releases/download/v$VERSION}"
        tmp="$(mktemp -d)"
        trap 'rm -rf "$tmp"' EXIT

        say "downloading Harmus v$VERSION for $target…"
        curl -fsSL -o "$tmp/$asset" "$base/$asset" || die "download failed: $base/$asset"
        curl -fsSL -o "$tmp/SHA256SUMS" "$base/SHA256SUMS" || die "could not download SHA256SUMS"

        expected="$(awk -v a="$asset" '$2 == a || $2 == "*" a { print $1; exit }' "$tmp/SHA256SUMS")"
        [ -n "$expected" ] || die "$asset is not listed in SHA256SUMS — refusing to install"
        actual="$(sha256_of "$tmp/$asset")" || die "no sha256 tool available (sha256sum or shasum)"
        [ "$actual" = "$expected" ] || die "checksum mismatch for $asset (expected $expected, got $actual)"
        say "checksum verified."

        mkdir -p "$tmp/pkg"
        tar -xzf "$tmp/$asset" -C "$tmp/pkg" || die "could not unpack $asset"
        [ -x "$tmp/pkg/bin/harmus-core" ] || die "$asset does not contain bin/harmus-core"

        staged_version="$("$tmp/pkg/bin/harmus-core" version 2>/dev/null | head -n 1 || true)"
        case "$staged_version" in
        *"$VERSION"*) ;;
        *) die "the downloaded harmus-core reports '$staged_version', expected $VERSION" ;;
        esac

        mkdir -p "$HOME_DIR"
        backup="$HOME_DIR/.backup-install-$VERSION"
        rm -rf "$backup"
        mkdir -p "$backup"
        for dir in bin lib share; do
                if [ -e "$HOME_DIR/$dir" ]; then
                        mv "$HOME_DIR/$dir" "$backup/$dir"
                fi
        done

        if ! ( cp -R "$tmp/pkg/bin" "$HOME_DIR/bin" &&
                cp -R "$tmp/pkg/lib" "$HOME_DIR/lib" &&
                cp -R "$tmp/pkg/share" "$HOME_DIR/share" ); then
                warn "copy failed — restoring the previous installation"
                for dir in bin lib share; do
                        rm -rf "$HOME_DIR/$dir"
                        [ -d "$backup/$dir" ] && mv "$backup/$dir" "$HOME_DIR/$dir"
                done
                die "installation aborted; the previous version is still in place"
        fi

        installed="$("$HOME_DIR/bin/harmus" version 2>/dev/null | head -n 1 || true)"
        case "$installed" in
        *"v$VERSION"*) ;;
        *)
                warn "the new installation does not start ($installed) — restoring the previous one"
                for dir in bin lib share; do
                        rm -rf "$HOME_DIR/$dir"
                        [ -d "$backup/$dir" ] && mv "$backup/$dir" "$HOME_DIR/$dir"
                done
                die "installation failed; the previous version is still in place"
                ;;
        esac

        cp "$tmp/pkg/VERSION" "$HOME_DIR/VERSION" 2>/dev/null || true
        cat > "$HOME_DIR/install.json" <<JSON
{
  "method": "install.sh",
  "version": "$VERSION",
  "prefix": "$HOME_DIR",
  "installedAt": "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
}
JSON
        say "installed $installed"
}

# --- source build ----------------------------------------------------------
install_source() {
        if [ -z "$SRC_DIR" ]; then
                SRC_DIR="$(mktemp -d)/harmus"
                command -v git >/dev/null 2>&1 || die "git is required for a source install"
                tag="${VERSION:+v$VERSION}"
                tag="${tag:-main}"
                say "cloning $REPO at $tag…"
                git clone --depth 1 --branch "$tag" "https://github.com/$REPO.git" "$SRC_DIR" ||
                        die "clone failed"
        fi
        [ -f "$SRC_DIR/package.json" ] || die "no Harmus sources at $SRC_DIR"

        command -v bun >/dev/null 2>&1 || die "a source install needs Bun: https://bun.sh/install"
        command -v cargo >/dev/null 2>&1 || die "a source install needs Rust: https://rustup.rs"
        ( cd "$SRC_DIR" && bun install )

        mkdir -p "$BIN_DIR"
        say "building harmus-core…"
        ( cd "$SRC_DIR/crates" && cargo build --release --locked -p harmus-core )
        cp "$SRC_DIR/crates/target/release/harmus-core" "$BIN_DIR/harmus-core"

        if [ "$SKIP_TUI" != "1" ]; then
                say "fetching the OpenTUI native library and building harmus-tui…"
                if eval "$( cd "$SRC_DIR" && sh scripts/fetch-opentui-native.sh )" &&
                        ( cd "$SRC_DIR/crates" && OPENTUI_LIB_DIR="$SRC_DIR/crates/opentui-native/lib" \
                                cargo build --release --locked -p harmus-tui ); then
                        cp "$SRC_DIR/crates/target/release/harmus-tui" "$BIN_DIR/harmus-tui"
                else
                        warn "harmus-tui did not build — continuing without the TUI"
                fi
        fi

        cat > "$BIN_DIR/harmus" <<LAUNCHER
#!/usr/bin/env sh
# Harmus CLI launcher — created by install.sh --source
export HARMUS_BIN_DIR="\$HOME_DIR/bin"
export HARMUS_REPO_DIR="$SRC_DIR"
exec bun "$SRC_DIR/packages/harmus/src/bin.ts" "\$@"
LAUNCHER
        chmod +x "$BIN_DIR/harmus" "$BIN_DIR/harmus-core"
        [ -f "$BIN_DIR/harmus-tui" ] && chmod +x "$BIN_DIR/harmus-tui"

        # A source checkout is updated with git, not by the updater.
        cat > "$HOME_DIR/install.json" <<JSON
{
  "method": "manual",
  "readOnly": true,
  "reason": "source checkout at $SRC_DIR",
  "prefix": "$HOME_DIR",
  "installedAt": "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
}
JSON
        say "built Harmus from $SRC_DIR"
}

if [ "$MODE" = "source" ]; then
        install_source
elif [ "$MODE" = "prebuilt" ]; then
        install_prebuilt
else
        if target="$(platform_target)" && [ -n "$target" ]; then
                install_prebuilt || die "the prebuilt install failed; retry with --source to build from a checkout"
        else
                warn "no prebuilt release for $(uname -s)/$(uname -m); building from source"
                install_source
        fi
fi

# --- PATH ------------------------------------------------------------------
if [ "${HARMUS_SKIP_PATH:-0}" = 1 ]; then
        PATH_DONE=1
else
        PATH_DONE=0
fi
case ":$PATH:" in
*":$BIN_DIR:"*) ;;
*) [ "$PATH_DONE" = 1 ] ||
        PROFILE=""
        for f in "$HOME/.profile" "$HOME/.zprofile" "$HOME/.bash_profile" "$HOME/.zshrc"; do
                if [ -f "$f" ]; then
                        PROFILE="$f"
                        break
                fi
        done
        if [ -n "$PROFILE" ]; then
                if ! grep -q "HARMUS_BIN_DIR" "$PROFILE" 2>/dev/null; then
                        printf '\n# Harmus (added by install.sh)\nexport HARMUS_BIN_DIR="%s"\nexport PATH="$HARMUS_BIN_DIR:$PATH"\n' "$BIN_DIR" >>"$PROFILE"
                        say "added $BIN_DIR to PATH via $PROFILE (open a new terminal)"
                fi
        else
                say "add $BIN_DIR to your PATH to use the harmus command"
        fi
        ;;
esac

cat <<DONE

  harmus       $BIN_DIR/harmus
  harmus-core  $BIN_DIR/harmus-core
$([ -f "$BIN_DIR/harmus-tui" ] && echo "  harmus-tui   $BIN_DIR/harmus-tui (OpenTUI interface)")
$([ -f "$HOME_DIR/lib/bun" ] && echo "  bun          $HOME_DIR/lib/bun (bundled runtime)")

next steps:
  1. harmus models     # pick a model (API key or local runtime)
  2. harmus init       # scaffold .harmus/, harmus.md, .harmusignore
  3. harmus            # the interactive TUI, or: harmus ask "..."
  4. harmus update     # check for newer releases

  docs: https://github.com/$REPO/blob/main/docs/installation.md
DONE
