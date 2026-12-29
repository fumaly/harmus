#!/usr/bin/env bash
# Verify that npm, Bun, pnpm, and Yarn Classic can install Harmus, and that the
# installed `harmus` runs.
#
#   scripts/tests/install-js.sh [path-to-dist/npm]
#
# Two modes:
#
#   Without HARMUS_TEST_REGISTRY, the packages are packed to tarballs and passed
#   to the installer by path. pnpm and Yarn cannot resolve *optional*
#   dependencies from a directory, so for those two the main package is
#   repacked with the platform package as a `file:` optional dependency. That
#   proves the shim, the executable linking, and the permissions under pnpm and
#   Yarn; it does not prove registry resolution of the optional dependency,
#   which the release pipeline verifies after publishing.
#
#   With HARMUS_TEST_REGISTRY=http://127.0.0.1:4873 (a writable, empty registry)
#   the packages are published there and every manager installs by name, which
#   is exactly what a user does.
set -uo pipefail

NPM_DIR="${1:-dist/npm}"
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
if [ ! -d "$NPM_DIR/harmus" ]; then
        echo "build the packages first: scripts/build-dist.sh" >&2
        exit 2
fi

VERSION="$(tr -d '[:space:]' < VERSION)"
REGISTRY="${HARMUS_TEST_REGISTRY:-}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
FAILED=0
# Never reuse a package manager's cache: a previous run may have resolved the
# same version from a different registry.
export npm_config_cache="$WORK/npm-cache"
# Yarn Classic and pnpm keep global state (lockfiles, caches) in $HOME; a stale
# entry from another registry breaks the run, so give them a private home.
mkdir -p "$WORK/home"
export YARN_CACHE_FOLDER="$WORK/yarn-cache"
export BUN_INSTALL_CACHE_DIR="$WORK/bun-cache"
PACKAGES="harmus harmus-linux-x64 harmus-linux-arm64 harmus-macos-x64 harmus-macos-arm64 harmus-windows-x64"

check() {
        local label="$1" bin="$2"
        if [ ! -x "$bin" ]; then
                echo "FAIL: $label - no executable at $bin"
                FAILED=1
                return
        fi
        local out
        out="$("$bin" version 2>&1)"
        case "$out" in
        *"v$VERSION"*) echo "ok: $label -> $out" ;;
        *)
                echo "FAIL: $label - unexpected output: $out"
                FAILED=1
                ;;
        esac
}

if [ -n "$REGISTRY" ]; then
        echo "publishing the packages to $REGISTRY"
        for pkg in $PACKAGES; do
                [ -f "$NPM_DIR/$pkg/package.json" ] || continue
                ( cd "$NPM_DIR/$pkg" && npm publish --registry "$REGISTRY" >"$WORK/publish-$pkg.log" 2>&1 ) ||
                        { echo "FAIL: could not publish @fumaly/$pkg"; FAILED=1; }
        done
        MAIN_SPEC="@fumaly/harmus@$VERSION"
        EXTRA_SPEC=""
else
        mkdir -p "$WORK/pack"
        for pkg in $PACKAGES; do
                [ -f "$NPM_DIR/$pkg/package.json" ] || continue
                ( cd "$NPM_DIR/$pkg" && npm pack --pack-destination "$WORK/pack" >/dev/null 2>&1 )
        done
        case "$(uname -s)-$(uname -m)" in
        Linux-x86_64 | Linux-amd64) platform="linux-x64" ;;
        Linux-aarch64 | Linux-arm64) platform="linux-arm64" ;;
        Darwin-arm64) platform="macos-arm64" ;;
        Darwin-x86_64) platform="macos-x64" ;;
        *) platform="" ;;
        esac
        MAIN_SPEC="$WORK/pack/fumaly-harmus-$VERSION.tgz"
        # With no registry the optional dependency cannot be resolved, so the
        # matching platform package is installed alongside the main one.
        EXTRA_SPEC="$WORK/pack/fumaly-harmus-${platform}-$VERSION.tgz"
        if [ -z "$platform" ]; then
                echo "skip: no platform package for $(uname -s)/$(uname -m)" >&2
                exit 0
        fi
fi



# npm ---------------------------------------------------------------
prefix="$WORK/npm"
npm install -g --prefix "$prefix" ${REGISTRY:+--registry "$REGISTRY"} "$MAIN_SPEC" $EXTRA_SPEC >"$WORK/npm.log" 2>&1 ||
        echo "note: npm install reported a problem (see npm.log)"
check "npm (global)" "$prefix/bin/harmus"

# npm, project-local -----------------------------------------------
project="$WORK/project"
mkdir -p "$project" && ( cd "$project" && printf '{"name":"t","private":true}\n' >package.json &&
        npm install ${REGISTRY:+--registry "$REGISTRY"} "$MAIN_SPEC" $EXTRA_SPEC >"$WORK/npm-local.log" 2>&1 )
check "npm (local)" "$project/node_modules/.bin/harmus"

# Bun ---------------------------------------------------------------
if command -v bun >/dev/null 2>&1; then
        BUN_INSTALL="$WORK/bun" bun add -g ${REGISTRY:+--registry "$REGISTRY"} "$MAIN_SPEC" $EXTRA_SPEC >"$WORK/bun.log" 2>&1 ||
                echo "note: bun add reported a problem (see bun.log)"
        check "bun (global)" "$WORK/bun/bin/harmus"
        unset BUN_INSTALL
else
        echo "skip: bun not installed"
fi

# pnpm and Yarn: the platform package as a file: optional dependency -------
if [ -z "$REGISTRY" ]; then
        local_main="$WORK/pack/local-harmus"
        cp -R "$NPM_DIR/harmus" "$local_main"
        python3 - "$local_main/package.json" "$EXTRA_SPEC" <<'PYEOF'
import json, sys
path, platform_tarball = sys.argv[1:3]
pkg = json.load(open(path))
name = next(iter(pkg.get("optionalDependencies", {})), "@fumaly/harmus-linux-x64")
pkg["optionalDependencies"] = {name: f"file:{platform_tarball}"}
json.dump(pkg, open(path, "w"), indent=2)
PYEOF
        ( cd "$local_main" && npm pack --pack-destination "$WORK/pack" >/dev/null 2>&1 )
        LOCAL_MAIN="$WORK/pack/fumaly-harmus-$VERSION.tgz"
else
        LOCAL_MAIN="$MAIN_SPEC"
fi

if command -v pnpm >/dev/null 2>&1; then
        export PNPM_HOME="$WORK/pnpm"
        mkdir -p "$PNPM_HOME/bin"
        HOME="$WORK/home" PATH="$PNPM_HOME/bin:$PATH" pnpm add -g ${REGISTRY:+--registry "$REGISTRY"} "$LOCAL_MAIN" >"$WORK/pnpm.log" 2>&1 ||
                echo "note: pnpm add reported a problem (see pnpm.log)"
        check "pnpm (global)" "$PNPM_HOME/bin/harmus"
        unset PNPM_HOME
else
        echo "skip: pnpm not installed"
fi

# Yarn Classic -----------------------------------------------------
if command -v yarn >/dev/null 2>&1; then
        yarn_version="$(yarn --version 2>/dev/null || echo 0)"
        case "$yarn_version" in
        1.*)
                prefix="$WORK/yarn"
                HOME="$WORK/home" yarn global add --prefix "$prefix" ${REGISTRY:+--registry "$REGISTRY"} "$LOCAL_MAIN" >"$WORK/yarn.log" 2>&1 ||
                        echo "note: yarn global add reported a problem (see yarn.log)"
                check "yarn classic (global)" "$prefix/bin/harmus"
                ;;
        *) echo "skip: yarn $yarn_version is not Yarn Classic; use project-local installs" ;;
        esac
else
        echo "skip: yarn not installed"
fi

if [ "$FAILED" != 0 ]; then
        echo "one or more JavaScript installs failed"
        exit 1
fi
echo "all JavaScript installs OK"
