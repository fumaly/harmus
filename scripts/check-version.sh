#!/usr/bin/env bash
# Fail when the version differs between the places that must agree.
#
#   scripts/check-version.sh
#
# VERSION is the single source of truth. This checks the copies that cannot read
# it at run time: the Cargo workspace, the TypeScript packages, the runtime
# version constants, and the workspace dependency that pins the SDK.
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

check "apps/desktop/Cargo.toml [package]" \
        "$(awk -F'"' '/^version = / { print $2; exit }' apps/desktop/Cargo.toml)"

for pkg in packages/harmus/package.json packages/harmus-plugin-sdk/package.json apps/web/package.json; do
        check "$pkg" "$(python3 -c "import json,sys;print(json.load(open(sys.argv[1]))['version'])" "$pkg")"
done

check "packages/harmus/src/version.ts" \
        "$(sed -n 's/^export const VERSION = "\(.*\)";/\1/p' packages/harmus/src/version.ts)"

check "packages/harmus-plugin-sdk/src/version.ts" \
        "$(sed -n 's/^export const SDK_VERSION = "\(.*\)";/\1/p' packages/harmus-plugin-sdk/src/version.ts)"

check "packages/harmus/package.json SDK dependency" \
        "$(python3 -c "import json;print(json.load(open('packages/harmus/package.json'))['dependencies']['@fumaly/harmus-plugin-sdk'])" | sed 's/^workspace://')"

# A lock file that disagrees with the manifests makes `cargo test --locked`
# fail in CI, so check the local packages in the locks here first.
for lock in crates/Cargo.lock apps/desktop/Cargo.lock; do
        while IFS=$'\t' read -r name version; do
                check "$lock $name" "$version"
        done < <(awk '
                        /^\[\[package\]\]/ { name = "" }
                        /^name = / { name = $3; gsub(/"/, "", name) }
                        /^version = / { version = $3; gsub(/"/, "", version)
                                if (name ~ /^harmus/) print name "\t" version }
                ' "$lock")
done

# crates/harmus-core reports crate::VERSION from env!("CARGO_PKG_VERSION"), which
# Cargo takes from the workspace manifest, so it follows automatically.

exit "$status"
