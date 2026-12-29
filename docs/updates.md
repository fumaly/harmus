# Updating Harmus

Harmus 1.0.0 can check for and install its own updates, but only in ways that
respect whoever installed it.

```sh
harmus update --check    # report; change nothing
harmus update            # show the plan, then ask
harmus update --yes      # install without the question
harmus update --status   # local state only, no network
harmus update --json     # machine-readable report
harmus update --rollback # undo the last self-managed update
```

In the TUI: `/update` checks, shows the release notes, asks for confirmation, and
installs on a worker thread. `harmus update --status` also appears in
`harmus doctor`.

## What the report tells you

```
Harmus Update

Installed version: 1.0.0
Latest version:    1.0.1
Installation:      Homebrew (/opt/homebrew/Cellar/harmus/1.0.0)
Channel:           stable

An update is available.

What's new:
  - Improved provider reliability.
  - Fixed terminal rendering issues.

Run: brew upgrade harmus
```

Every report includes the installed version, the newest release in the channel,
the detected installation source with its prefix, the channel, the release
notes, and the exact command or instruction that performs the update.

## Installation source detection

The updater never guesses from a version string. It looks for evidence, in this
order:

1. `HARMUS_INSTALL_METHOD` / `HARMUS_LAUNCHER` — set by the Docker image and by
   the npm shim.
2. `install.json` / `.harmus-install.json` in the install prefix — written by
   `install.sh`, `install.ps1`, and by Harmus itself after a self-update.
3. The executable path: `/nix/store/…` (Nix), `node_modules` plus a manager
   marker (npm, Bun, pnpm, Yarn), a Homebrew prefix (`/opt/homebrew/Cellar`,
   `/home/linuxbrew`, …).
4. A container environment outside `$HOME` (Docker).
5. The bundled layout (`lib/harmus.js` beside `bin/`) or a prefix named
   `.harmus` (official installer).
6. Otherwise: a manual installation.

Unidentifiable installations get the safe manual path: Harmus explains where the
archives are and never edits a tree it cannot attribute.

## What happens per source

| Source | What `harmus update` does |
| --- | --- |
| Official installer (`~/.harmus`) | Downloads, verifies, stages, and replaces `bin/`, `lib/`, `share/` itself |
| Manual installation | Same, after showing the plan; the replaced tree is backed up |
| npm | Tells you to run `npm install -g @fumaly/harmus@latest` |
| Bun | `bun add -g @fumaly/harmus@latest` |
| pnpm | `pnpm add -g @fumaly/harmus@latest` |
| Yarn | `yarn global add @fumaly/harmus@latest` (Classic) |
| Homebrew | `brew upgrade harmus` |
| Nix | `nix profile upgrade '.*harmus.*'`, or `nix flake update harmus` for a flake input |
| Docker | `docker pull ghcr.io/fumaly/harmus:latest`, then start a new container |
| Source checkout | `git pull`, then rebuild — the tree is marked read-only for the updater |

Harmus never runs an upgrade command for a package manager. It prints the
command, because a package manager that finds its files replaced will fight
you on the next upgrade.

## The self-managed update, step by step

1. Resolve the newest release in the channel from the GitHub API (or the cache).
2. Find the archive for this platform. If none exists, stop and say so.
3. Download `SHA256SUMS` and the archive to `<prefix>/update/stage-<version>-…`.
4. Compare the SHA-256. A mismatch aborts with nothing replaced.
5. Extract into the staging directory (path traversal is rejected).
6. Run the staged `harmus-core version` and require the expected version.
7. Move the current `bin/`, `lib/`, `share/` to `.backup-<old>-to-<new>`.
8. Move the staged directories into place.
9. Run the installed `harmus version` and require the expected version. Any
   failure restores the backup and reports the error.
10. Write `install.json` with the new version.
11. Keep the last two backups; `harmus update --rollback` restores the newest.

Configuration (`~/.harmus/config.json`), sessions, caches, and your project files
are outside the replaced directories and are never touched.

### Rollback

```sh
harmus update --rollback
```

The backup directory is renamed back and removed from the list. If the rollback
fails part-way, the backup is left in place and the error names it.

### Recovery after a damaged installation

If a self-managed update left a tree that cannot start, reinstall non-destructively
from the release:

```sh
curl -fsSL https://raw.githubusercontent.com/fumaly/harmus/main/install.sh | sh
```

The installer keeps the previous tree as `.backup-install-<version>` and restores
it when the new one fails to report its version.

## Channels

| Channel | Content |
| --- | --- |
| `stable` (default) | Published, non-prerelease releases only |
| `preview` | Prereleases as well, when one is newer than the newest stable |

```sh
harmus update --channel preview --check     # one-off
```

Set it permanently in `~/.harmus/config.json`:

```json
{
  "updates": {
    "channel": "preview"
  }
}
```

A stable-channel user is never offered a prerelease, and no channel installs
anything without approval.

## Configuration

```json
{
  "updates": {
    "enabled": true,
    "notify": true,
    "channel": "stable",
    "startupCheck": true,
    "checkIntervalHours": 24,
    "timeoutSecs": 6
  }
}
```

| Key | Meaning |
| --- | --- |
| `enabled` | `false` disables every check, including `harmus update` |
| `notify` | show the startup notice when an update exists |
| `channel` | `stable` or `preview` |
| `startupCheck` | check once at startup, at most once per `checkIntervalHours` |
| `checkIntervalHours` | cache lifetime; `0` disables the cache |
| `timeoutSecs` | per-request timeout, 1–120 |

Environment variables:

| Variable | Effect |
| --- | --- |
| `HARMUS_UPDATE_OFFLINE=1` | never make a network request; use the cache |
| `HARMUS_UPDATE=off` | disable update checks (same as `updates.enabled=false`) |
| `HARMUS_UPDATE_CHANNEL=preview` | override the channel |
| `HARMUS_UPDATE_CACHE_DIR` | where release metadata is cached |
| `HARMUS_INSTALL_PREFIX` | override the detected install root |
| `HARMUS_INSTALL_METHOD` | force a source (`npm`, `homebrew`, `docker`, …) |

## Notifications and caching

- A startup check is on by default (`startupCheck`), runs at most once per cache
  interval, uses a bounded timeout, and only prints a line: it never installs.
- Release metadata is cached in `~/.harmus/cache/update/`; a stale cache is
  still shown, labelled `(cached)`, when the network is unavailable.
- GitHub's 60-requests-per-hour unauthenticated limit is handled by using the
  cache and telling you the check failed, rather than failing the command.
- Nothing about you is sent: the request is a plain GET of the public release
  list. No project content, no credentials, no session data.

## Nix and Docker are never self-updated

- **Nix**: the store is immutable. Harmus prints the profile or flake update
  command. The store path is never written to.
- **Docker**: the image is immutable and shared. Harmus prints the pull command
  and tells you to start a new container. Nothing inside the container is
  patched.

See [nix.md](nix.md) and [docker.md](docker.md).
