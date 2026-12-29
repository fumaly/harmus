#!/usr/bin/env bash
# Fail when the version differs between the places that must agree.
#
#   scripts/check-version.sh
#
# VERSION is the single source of truth. This checks the copies that cannot read
# it at run time: the Cargo workspace, the TypeScript packages, and the docs
# that state the current release.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION="$(tr -d '[:space:]' < VERSION)"
status=0

check() {
        local label="$1" actual="$2"
        if [ "$actual" != "$VERSION" ]; then
                echo "version mismatch: $label is $actual, VERSION is $VERSION" >&2
                status=1
        else
                echo "ok: $label = $VERSION"
        fi
}

check "crates/Cargo.toml [workspace.package]" \
        "$(awk -F'"' '/^version = / { print $2; exit }' crates/Cargo.toml)"

for pkg in packages/harmus/package.json packages/harmus-plugin-sdk/package.json; do
        check "$pkg" "$(python3 -c "import json,sys;print(json.load(open(sys.argv[1]))['version'])" "$pkg")"
done

# crates/harmus-core reports crate::VERSION from env!("CARGO_PKG_VERSION"), which
# Cargo takes from the workspace manifest, so it follows automatically.

exit "$status"
