#!/usr/bin/env bash
# End-to-end test of the self-managed update path against a locally served
# release. No network access: release URLs use file://.
#
# Usage: scripts/tests/update-self-managed.sh [path-to-harmus-core]
#
# Verifies: check, download, checksum verification, staged-version check,
# atomic swap, version confirmation, rollback, and that a checksum mismatch
# leaves the working installation untouched.

set -eu

CORE="${1:-crates/target/release/harmus-core}"
if [ ! -x "$CORE" ]; then
        CORE="crates/target/debug/harmus-core"
fi
if [ ! -x "$CORE" ]; then
        echo "build harmus-core first (cargo build -p harmus-core)" >&2
        exit 2
fi
CORE="$(cd "$(dirname "$CORE")" && pwd)/$(basename "$CORE")"

case "$(uname -s)-$(uname -m)" in
        Linux-x86_64 | Linux-amd64) TARGET="linux-x64" ;;
        Linux-aarch64 | Linux-arm64) TARGET="linux-arm64" ;;
        Darwin-arm64) TARGET="macos-arm64" ;;
        *) echo "unsupported host for this test" >&2; exit 2 ;;
esac

ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }
pass() { echo "ok: $*"; }

PREFIX="$ROOT/prefix"
RELEASES="$ROOT/releases"
export HARMUS_INSTALL_PREFIX="$PREFIX"
export HARMUS_INSTALL_METHOD="install.sh"
export HARMUS_UPDATE_CACHE_DIR="$ROOT/cache"
export HARMUS_UPDATE_API="file://$ROOT/api"

# --- a fake 1.0.0 installation --------------------------------------------
mkdir -p "$PREFIX/bin" "$PREFIX/lib"
# Report a fixed 1.0.0 instead of copying $CORE: the real binary reports the
# repository version, which would make the rollback assertions below depend on
# whatever VERSION happens to be at the time.
cat > "$PREFIX/bin/harmus-core" <<'SH'
#!/bin/sh
[ "$1" = "version" ] && echo "harmus-core 1.0.0 — Harmus v1.0.0 by Harmus" && exit 0
exit 0
SH
chmod +x "$PREFIX/bin/harmus-core"
printf 'launcher\n' > "$PREFIX/bin/harmus"
chmod +x "$PREFIX/bin/harmus"
printf 'cli\n' > "$PREFIX/lib/harmus.js"

# --- a fake 9.9.9 release -------------------------------------------------
VERSION="9.9.9"
ASSET="harmus-v$VERSION-$TARGET.tar.gz"
STAGE="$ROOT/stage"
mkdir -p "$STAGE/bin" "$STAGE/lib" "$RELEASES" "$ROOT/api/repos/fumaly/harmus/releases/tags"
cat > "$STAGE/bin/harmus-core" <<SH
#!/bin/sh
[ "\$1" = "version" ] && echo "harmus-core $VERSION — Harmus v$VERSION by Harmus" && exit 0
exit 0
SH
chmod +x "$STAGE/bin/harmus-core"
printf 'new launcher\n' > "$STAGE/bin/harmus"
chmod +x "$STAGE/bin/harmus"
printf 'new cli\n' > "$STAGE/lib/harmus.js"
tar -czf "$RELEASES/$ASSET" -C "$STAGE" .
( cd "$RELEASES" && sha256sum "$ASSET" > SHA256SUMS )
cat > "$ROOT/api/repos/fumaly/harmus/releases.json" <<JSON
[
  {
    "tag_name": "v$VERSION",
    "prerelease": false,
    "draft": false,
    "published_at": "2027-01-01T00:00:00Z",
    "body": "## Highlights\n- a stable release\n- verified downloads",
    "assets": [
      {"name": "$ASSET", "browser_download_url": "file://$RELEASES/$ASSET", "size": 1},
      {"name": "SHA256SUMS", "browser_download_url": "file://$RELEASES/SHA256SUMS", "size": 1}
    ]
  }
]
JSON

cat > "$ROOT/api/repos/fumaly/harmus/releases/tags/v1.0.0.json" <<JSON
{
  "tag_name": "v1.0.0",
  "prerelease": false,
  "draft": false,
  "published_at": "2026-12-01T00:00:00Z",
  "body": "already installed",
  "assets": []
}
JSON

core_version() { "$PREFIX/bin/harmus-core" version | sed -E 's/^harmus-core ([^ ]+).*/\1/'; }

# --- 1. check -------------------------------------------------------------
out="$("$CORE" update --check --json 2>/dev/null)"
echo "$out" | grep -q '"updateAvailable":true' || fail "check did not report an available update: $out"
echo "$out" | grep -q "\"latest\":\"$VERSION\"" || fail "check did not report $VERSION: $out"
echo "$out" | grep -q '"action":"self-managed"' || fail "check did not plan a self-managed update: $out"
echo "$out" | grep -q '"source":"install.sh"' || fail "check did not detect the installer: $out"
pass "check reports $VERSION available from install.sh"

# --- 2. update ------------------------------------------------------------
"$CORE" update --yes > "$ROOT/update.log" 2>&1 || { cat "$ROOT/update.log"; fail "update failed"; }
[ "$(core_version)" = "$VERSION" ] || fail "installed version is $(core_version), expected $VERSION"
grep -q "new cli" "$PREFIX/lib/harmus.js" || fail "lib/harmus.js was not replaced"
pass "self-managed update installed $VERSION"

# --- 3. rollback ----------------------------------------------------------
"$CORE" update --rollback > "$ROOT/rollback.log" 2>&1 || { cat "$ROOT/rollback.log"; fail "rollback failed"; }
[ "$(core_version)" = "1.0.0" ] || fail "rollback left $(core_version), expected 1.0.0"
pass "rollback restored 1.0.0"

# --- 4. checksum mismatch is refused -------------------------------------
cp "$RELEASES/$ASSET" "$ROOT/good.tar.gz"
printf 'tampered' >> "$RELEASES/$ASSET"
if "$CORE" update --yes --force > "$ROOT/bad.log" 2>&1; then
        fail "an update with a bad checksum succeeded"
fi
grep -qi "checksum mismatch" "$ROOT/bad.log" || fail "no checksum-mismatch message: $(cat "$ROOT/bad.log")"
[ "$(core_version)" = "1.0.0" ] || fail "a failed update changed the installation"
cp "$ROOT/good.tar.gz" "$RELEASES/$ASSET"
pass "checksum mismatch refused, installation untouched"

# --- 5. already current ---------------------------------------------------
out="$("$CORE" update --check --json 2>/dev/null)"
echo "$out" | grep -q '"updateAvailable":true' || fail "expected an available update after rollback: $out"
"$CORE" update --yes --version 1.0.0 > "$ROOT/same.log" 2>&1 || { cat "$ROOT/same.log"; fail "pinned update to 1.0.0 failed"; }
grep -qi "latest release" "$ROOT/same.log" || grep -qi "already" "$ROOT/same.log" || fail "no up-to-date message: $(cat "$ROOT/same.log")"
pass "pinned check to the installed version reports up to date"

# --- 6. unreachable release metadata -------------------------------------
export HARMUS_UPDATE_API="file://$ROOT/api-missing"
rm -rf "$HARMUS_UPDATE_CACHE_DIR"
if "$CORE" update --check > "$ROOT/offline.log" 2>&1; then
        fail "a check with no release metadata succeeded"
fi
grep -qi "unchanged" "$ROOT/offline.log" || fail "no safe-failure message: $(cat "$ROOT/offline.log")"
[ "$(core_version)" = "1.0.0" ] || fail "a failed check changed the installation"
pass "missing release metadata fails safely"

# --- 7. package-manager and immutable installations are refused -----------
# Detection here is path-based, exactly as it is for a real Cellar or Nix store:
# no marker is written, so the layout alone has to be recognised.
export HARMUS_UPDATE_API="file://$ROOT/api"
rm -rf "$HARMUS_UPDATE_CACHE_DIR"
for pair in "homebrew:Cellar/harmus/1.0.0" "nix:nix/store/abc-harmus-1.0.0"; do
        method="${pair%%:*}"
        layout="${pair#*:}"
        tree="$ROOT/$layout"
        mkdir -p "$tree/bin" "$tree/lib"
        cp "$CORE" "$tree/bin/harmus-core"
        printf '#!/bin/sh\n' > "$tree/bin/harmus"
        chmod +x "$tree/bin/harmus"
        printf 'cli\n' > "$tree/lib/harmus.js"

        before="$(find "$tree" -type f -exec sha256sum {} + | sort)"
        env -u HARMUS_INSTALL_METHOD -u HARMUS_INSTALL_PREFIX \
                "$tree/bin/harmus-core" update --yes \
                >"$ROOT/ro-$method.log" 2>&1 || true
        after="$(find "$tree" -type f -exec sha256sum {} + | sort)"

        [ "$before" = "$after" ] || fail "a refused $method update modified the installation"
        grep -qiE "brew upgrade|nix profile|nix flake update" "$ROOT/ro-$method.log" ||
                fail "no ownership guidance in the $method refusal: $(cat "$ROOT/ro-$method.log")"
        grep -qi "installed Harmus 9.9.9" "$ROOT/ro-$method.log" &&
                fail "the $method refusal claimed to have installed the new version"
        pass "$method installation is refused without being modified"
done

echo "all self-managed update checks passed"
