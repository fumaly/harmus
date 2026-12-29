#!/usr/bin/env bash
# Generate homebrew-tap/Formula/harmus.rb from real release checksums.
#
#   scripts/gen-formula.sh [path/to/SHA256SUMS] [--template]
#
# The checksum file is the SHA256SUMS asset published with the GitHub release
# (dist/SHA256SUMS when the release was just built locally). Without
# --template every platform asset must be present: the formula is only usable
# once every checksum is real.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

SUMS="dist/SHA256SUMS"
TEMPLATE=0
while [ $# -gt 0 ]; do
        case "$1" in
                --template) TEMPLATE=1; shift ;;
                -*) echo "unknown option: $1" >&2; exit 2 ;;
                *) SUMS="$1"; shift ;;
        esac
done

# A template carries no real checksums: a hash from a local build is not a
# release artifact, so it must never be written into the tap.
if [ "$TEMPLATE" = "1" ]; then
        SUMS=""
fi

VERSION="$(tr -d '[:space:]' < VERSION)"
REPO="fumaly/harmus"
BASE="https://github.com/$REPO/releases/download/v$VERSION"
OUT="homebrew-tap/Formula/harmus.rb"
MISSING=0
PLACEHOLDER="0000000000000000000000000000000000000000000000000000000000000000"

hash_for() {
        local asset="$1"
        if [ ! -f "$SUMS" ]; then
                echo "$PLACEHOLDER"
                return
        fi
        local found
        found="$(awk -v a="$asset" '$2 == a || $2 == "*" a { print $1; exit }' "$SUMS")"
        if [ -z "$found" ]; then
                MISSING=1
                echo "$PLACEHOLDER"
        else
                echo "$found"
        fi
}

MACOS_ARM="$(hash_for "harmus-v$VERSION-macos-arm64.tar.gz")"
MACOS_X64="$(hash_for "harmus-v$VERSION-macos-x64.tar.gz")"
LINUX_X64="$(hash_for "harmus-v$VERSION-linux-x64.tar.gz")"
LINUX_ARM="$(hash_for "harmus-v$VERSION-linux-arm64.tar.gz")"

if [ "$MISSING" = 1 ] && [ "$TEMPLATE" = 0 ]; then
        echo "error: $SUMS is missing one or more platform archives." >&2
        echo "       build every target first, or pass --template to write a" >&2
        echo "       formula marked as a pre-release template." >&2
        exit 1
fi

HEADER=""
if [ "$TEMPLATE" = 1 ] || [ "$MISSING" = 1 ]; then
        HEADER='# ---------------------------------------------------------------------------
# PRE-RELEASE TEMPLATE — NOT INSTALLABLE YET
#
# Every checksum below is real only if a hash appears in the SHA256SUMS asset
# of the v'"$VERSION"' release. All-zero checksums mean the archive for that
# platform has not been built yet, and `brew install` will refuse to install.
#
# Finalize it after the release artifacts exist:
#   scripts/gen-formula.sh <downloaded SHA256SUMS>
# ---------------------------------------------------------------------------
'
fi

mkdir -p "$(dirname "$OUT")"
cat > "$OUT" <<RUBY
${HEADER}class Harmus < Formula
  desc "Terminal coding agent with a Rust engine and an OpenTUI interface"
  homepage "https://github.com/$REPO"
  version "$VERSION"
  license "MIT"

  # Every platform installs the same prebuilt release archive that npm, Nix,
  # Docker, and the official installer use: the Rust binaries, the CLI bundle,
  # and the Bun runtime it needs. Nothing is compiled here and nothing is
  # downloaded after install.
  on_macos do
    on_arm do
      url "$BASE/harmus-v$VERSION-macos-arm64.tar.gz"
      sha256 "$MACOS_ARM"
    end
    on_intel do
      url "$BASE/harmus-v$VERSION-macos-x64.tar.gz"
      sha256 "$MACOS_X64"
    end
  end

  on_linux do
    on_intel do
      url "$BASE/harmus-v$VERSION-linux-x64.tar.gz"
      sha256 "$LINUX_X64"
    end
    on_arm do
      url "$BASE/harmus-v$VERSION-linux-arm64.tar.gz"
      sha256 "$LINUX_ARM"
    end
  end

  def install
    # The launcher resolves its companion binaries from its own location, so
    # the whole archive is installed as one tree and only linked into bin.
    libexec.install Dir["*"]

    bin.install_symlink libexec/"bin/harmus"
    bin.install_symlink libexec/"bin/harmus-core"
    bin.install_symlink libexec/"bin/harmus-tui" if (libexec/"bin/harmus-tui").exist?

    bash_completion.install libexec/"share/completions/harmus.bash" => "harmus"
    zsh_completion.install libexec/"share/completions/harmus.zsh" => "_harmus"
    fish_completion.install libexec/"share/completions/harmus.fish"
  end

  def caveats
    <<~EOS
      Harmus is installed with its own Bun runtime; no toolchain is required.

      Check for updates with:
        harmus update --check

      Upgrades are owned by Homebrew:
        brew upgrade harmus

      Configuration and sessions live in ~/.harmus.
    EOS
  end

  test do
    assert_match "Harmus v#{version}", shell_output("#{bin}/harmus version")
    assert_match version.to_s, shell_output("#{bin}/harmus-core version")
    assert_predicate libexec/"lib", :directory?

    # The update engine must recognise a Homebrew install and hand upgrades to
    # brew instead of replacing files inside the Cellar.
    output = shell_output("#{bin}/harmus update --status")
    assert_match(/Installation:\\s+Homebrew/, output)
  end
end
RUBY

echo "wrote $OUT"
if [ "$MISSING" = 1 ] || [ "$TEMPLATE" = 1 ]; then
        echo "note: the formula is a pre-release template (placeholder checksums)" >&2
fi
