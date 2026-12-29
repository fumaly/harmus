# ---------------------------------------------------------------------------
# PRE-RELEASE TEMPLATE — NOT INSTALLABLE YET
#
# Every checksum below is real only if a hash appears in the SHA256SUMS asset
# of the v1.0.0 release. All-zero checksums mean the archive for that
# platform has not been built yet, and `brew install` will refuse to install.
#
# Finalize it after the release artifacts exist:
#   scripts/gen-formula.sh <downloaded SHA256SUMS>
# ---------------------------------------------------------------------------
class Harmus < Formula
  desc "Terminal coding agent with a Rust engine and an OpenTUI interface"
  homepage "https://github.com/fumaly/harmus"
  version "1.0.0"
  license "MIT"

  # Every platform installs the same prebuilt release archive that npm, Nix,
  # Docker, and the official installer use: the Rust binaries, the CLI bundle,
  # and the Bun runtime it needs. Nothing is compiled here and nothing is
  # downloaded after install.
  on_macos do
    on_arm do
      url "https://github.com/fumaly/harmus/releases/download/v1.0.0/harmus-v1.0.0-macos-arm64.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
    on_intel do
      url "https://github.com/fumaly/harmus/releases/download/v1.0.0/harmus-v1.0.0-macos-x64.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
  end

  on_linux do
    on_intel do
      url "https://github.com/fumaly/harmus/releases/download/v1.0.0/harmus-v1.0.0-linux-x64.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
    end
    on_arm do
      url "https://github.com/fumaly/harmus/releases/download/v1.0.0/harmus-v1.0.0-linux-arm64.tar.gz"
      sha256 "0000000000000000000000000000000000000000000000000000000000000000"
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
    assert_match(/Installation:\s+Homebrew/, output)
  end
end
