# Handoff prompt: build `fumaly/homebrew-tap`

This file is a one-shot brief for an AI agent that will create and maintain the
Homebrew tap repository. It is not part of Harmus's distribution pipeline: no
formula, generator, or checksum lives in this repository any more.

Copy everything below the line into a new agent session that has `GITHUB_TOKEN`
access to `fumaly`.

---

You are the maintainer of the Homebrew tap for **fumaly** software. Create and
populate the repository `fumaly/homebrew-tap` so that `brew tap fumaly/tap` and
`brew install fumaly/tap/harmus` work on macOS and Linux for the releases that
already exist. Do the work, do not produce a plan.

## Repository

- Organization: `fumaly`
- Repository: `fumaly/homebrew-tap` (public, default branch `main`)
- Tap name users type: `fumaly/tap` (Homebrew strips the `homebrew-` prefix)
- Create it if it does not exist: `gh repo create fumaly/homebrew-tap --public
  --description "Homebrew formulae for fumaly software"`
- Do not touch any other fumaly repository. Read from them; never write to them.

## Scope for this first pass

One formula: **Harmus**, `Formula/harmus.rb`. Structure the repository so that
later formulae (other fumaly tools) drop into `Formula/` without redesign:
`README.md` lists formulae in a table, `Formula/` holds one file per project,
and one reusable workflow generates or verifies any formula whose upstream
publishes GitHub release archives.

## Source of truth for a release

Every formula installs a **published GitHub release archive**; nothing is built
from source on the user's machine.

- Releases: `https://github.com/fumaly/harmus/releases`
- Asset names: `harmus-v<version>-<target>.tar.gz`, and `.zip` on Windows
- Per-target names: `linux-x64`, `linux-arm64`, `macos-x64`, `macos-arm64`,
  `windows-x64`
- Download URL pattern:
  `https://github.com/fumaly/harmus/releases/download/v<version>/harmus-v<version>-<target>.tar.gz`
- `SHA256SUMS` in the same release, `sha256sum -c` format, one line per archive
- Archive layout: `bin/harmus`, `bin/harmus-core`, `bin/harmus-tui`,
  `lib/harmus.js`, `lib/bun`, `lib/sdk/`, `share/completions/`,
  `share/licenses/`, `VERSION`, `harmus-manifest.json`

Read the real `SHA256SUMS` from the published release with `curl` and use those
hashes. Never invent, guess, or reuse a hash from another version, and never
copy a hash out of a local build. If the release or an asset does not exist yet,
stop and report which assets are missing instead of writing a formula that
installs nothing.

## Formula requirements

`Formula/harmus.rb` must:

- Report `version` from the release tag, and derive URLs from it
- Declare one `url` + `sha256` per platform, chosen by `on_macos` /
  `on_linux` and `Hardware::CPU.arm?` / `.intel?`; use `on_arm`/`on_intel`
  only if you also verify the tap documents a minimum Homebrew version
- Cover `macos-arm64`, `macos-x64`, `linux-x64`, and `linux-arm64` if those
  assets exist; omit a platform rather than pointing it at a missing archive
- Install the archive into `libexec` and symlink `bin/harmus`,
  `bin/harmus-core`, and `bin/harmus-tui` into `bin` — the launcher resolves
  `lib/` relative to its own location, so the tree must stay intact
- Install the `share/completions/*` files into
  `bash_completion`/`zsh_completion`/`fish_completion`
- Install `share/licenses/*` into `pkgshare` as license notices
- Declare `license "MIT"`
- Have a `test do` block that runs `harmus --version`, asserts the output
  contains the formula version, runs `harmus-core version`, and asserts the
  engine reports the same version
- Provide `caveats` that mention `harmus doctor` and that updates come from
  `brew upgrade harmus` — the Harmus updater detects a Cellar path and never
  writes into it
- Not depend on `node`, `bun`, or `rust`: the archive bundles its runtime
- Not use `post_install` network access or run downloaded scripts

## Automation

Add `.github/workflows/update-formula.yml` that can:

- Run on `workflow_dispatch` with `version` and optional `formula` inputs, and on
  a weekly `schedule` that checks `fumaly/harmus` for a new release
- Fetch that release's `SHA256SUMS`, rewrite the `url`/`sha256`/`version` lines
  of `Formula/harmus.rb` (or regenerate the file from a template), run
  `brew audit --strict --online harmus` if Homebrew is available in the job,
  then commit and open a pull request
- Use least-privilege permissions (`contents: write`, `pull-requests: write`),
  no long-lived secrets beyond `GITHUB_TOKEN`, and no `curl | sh`

Add a CI workflow that runs `brew style` / `brew audit --strict` and
`brew install --build-from-source` or `brew install` in a macOS runner for each
changed formula.

## Verification before you finish

1. `ruby -c Formula/harmus.rb` and `brew style Formula/harmus.rb` (install
   Homebrew if the environment lacks it; if you cannot run Homebrew at all, say
   so explicitly instead of claiming a pass)
2. `brew audit --strict --online harmus` if Homebrew is available
3. `brew install fumaly/tap/harmus` from a clean state, then:
   `harmus --version` prints the formula version, `harmus-core version` matches,
   `harmus-tui version` matches, and `harmus doctor` identifies the install as
   Homebrew
4. `brew upgrade harmus` after bumping the formula to the next release, then
   confirm the version changed and `~/.harmus` configuration and sessions are
   untouched
5. `brew uninstall harmus` leaves `~/.harmus` in place
6. Every `sha256` in the formula matches the published `SHA256SUMS`

Report exactly which of these you ran, which passed, and which you could not run
in your environment.

## README requirements

`README.md` at the repository root, written for a developer who has never used a
Homebrew tap:

- What a tap is and what this one contains (table: formula, project, platforms)
- `brew tap fumaly/tap`, then `brew install harmus`, and the one-liner
  `brew install fumaly/tap/harmus`
- How updates work: `brew update && brew upgrade harmus`; a note that Harmus's
  own updater detects Homebrew and prints that command instead of self-updating
- How to uninstall: `brew uninstall harmus`, `brew untap fumaly/tap`, and that
  user configuration in `~/.harmus` is not removed
- Supported platforms exactly as the formula supports them
- Where upstream releases live and how the formula is generated
- A short "adding a formula" section for future fumaly projects
- No fabricated download counts, stars, badges for workflows that do not exist,
  or platform claims the formula cannot honour

## Constraints

- Do not add a formula for a project that has no published release archives
- Do not vendor binaries into the repository
- Do not modify `fumaly/harmus` or any other upstream repository; if upstream is
  missing something the formula needs, report it
- Do not push formula updates that install an archive you have not verified
  against its published `SHA256SUMS`
- Keep the commit history legible: one commit for the scaffold, one per formula
  update

Deliver: the repository created and pushed, `Formula/harmus.rb` with real
checksums, `README.md`, the two workflows, and a report listing every command
you ran with its result, plus anything you could not verify.
