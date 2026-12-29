#!/usr/bin/env bash
# Assemble the npm packages from an already-built staging tree.
#
# Called by scripts/build-dist.sh; can also be run on its own when re-packing
# an existing stage directory:
#   OUT=dist TARGET=linux-x64 VERSION=1.0.0 STAGE=dist/stage-linux-x64 scripts/build-npm.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
: "${OUT:?}"
: "${TARGET:?}"
: "${VERSION:?}"
: "${STAGE:?}"
EXE="${EXE:-}"

TARBALL="../../../stage-$TARGET/lib/harmus.js"

platform_pkg="$OUT/npm/harmus-$TARGET"
main_pkg="$OUT/npm/harmus"
mkdir -p "$platform_pkg/bin" "$platform_pkg/lib/sdk" "$platform_pkg/share" "$main_pkg/bin"

# Platform package: binaries, CLI bundle, Bun runtime, SDK, completions.
rm -rf "$platform_pkg/bin" "$platform_pkg/lib" "$platform_pkg/share"
mkdir -p "$platform_pkg/bin" "$platform_pkg/lib/sdk" "$platform_pkg/share"
cp -R "$STAGE/bin/." "$platform_pkg/bin/"
cp "$STAGE/lib/harmus.js" "$platform_pkg/lib/harmus.js"
cp -R "$STAGE/lib/sdk/." "$platform_pkg/lib/sdk/"
cp "$STAGE/lib/"bun* "$platform_pkg/lib/" 2>/dev/null || true
cp -R "$STAGE/share/." "$platform_pkg/share/"
cp "$STAGE/LICENSE" "$platform_pkg/LICENSE"
cp "$STAGE/VERSION" "$platform_pkg/VERSION"
cp "$STAGE/harmus-manifest.json" "$platform_pkg/harmus-manifest.json"
chmod +x "$platform_pkg/bin/"* 2>/dev/null || true

case "$TARGET" in
        linux-x64) OS="linux" CPU="x64" ;;
        linux-arm64) OS="linux" CPU="arm64" ;;
        macos-x64) OS="darwin" CPU="x64" ;;
        macos-arm64) OS="darwin" CPU="arm64" ;;
        windows-x64) OS="win32" CPU="x64" ;;
        *) echo "unknown npm target: $TARGET" >&2; exit 2 ;;
esac

python3 - "$platform_pkg/package.json" "$TARGET" "$VERSION" "$OS" "$CPU" <<'PY'
import json, sys
path, target, version, os_name, cpu = sys.argv[1:6]
pkg = {
    "name": f"@fumaly/harmus-{target}",
    "version": version,
    "description": f"Harmus binaries for {target} (installed by @fumaly/harmus)",
    "license": "MIT",
    "repository": {"type": "git", "url": "https://github.com/fumaly/harmus.git"},
    "homepage": "https://github.com/fumaly/harmus",
    "os": [os_name],
    "cpu": [cpu],
    "files": ["bin", "lib", "share", "LICENSE", "VERSION", "harmus-manifest.json"],
    "engines": {"node": ">=16"},
    "publishConfig": {"access": "public"},
}
json.dump(pkg, open(path, "w"), indent=2)
open(path, "a").write("\n")
PY

# Main package: the shim plus optional dependencies on every platform package.
mkdir -p "$main_pkg/bin"
cp "$ROOT/npm/harmus/bin/harmus.js" "$main_pkg/bin/harmus.js"
chmod +x "$main_pkg/bin/harmus.js"
cp "$ROOT/npm/harmus/README.md" "$main_pkg/README.md"
cp "$ROOT/LICENSE" "$main_pkg/LICENSE"

python3 - "$main_pkg/package.json" "$VERSION" "${NPM_TARGETS:-linux-x64 linux-arm64 macos-x64 macos-arm64 windows-x64}" <<'PY'
import json, sys
path, version, targets = sys.argv[1], sys.argv[2], sys.argv[3].split()
pkg = {
    "name": "@fumaly/harmus",
    "version": version,
    "description": "Harmus: a terminal coding agent (Rust engine, OpenTUI interface, Bun CLI)",
    "license": "MIT",
    "type": "commonjs",
    "bin": {"harmus": "bin/harmus.js"},
    "files": ["bin", "README.md", "LICENSE"],
    "optionalDependencies": {f"@fumaly/harmus-{t}": version for t in targets},
    "engines": {"node": ">=16"},
    "keywords": ["agent", "coding-agent", "cli", "tui", "rust"],
    "repository": {"type": "git", "url": "https://github.com/fumaly/harmus.git"},
    "homepage": "https://github.com/fumaly/harmus",
    "bugs": {"url": "https://github.com/fumaly/harmus/issues"},
    # Provenance is requested on the CLI (`npm publish --provenance`) by the
    # release workflow; baking it in would break any other publish path.
    "publishConfig": {"access": "public"},
}
json.dump(pkg, open(path, "w"), indent=2)
open(path, "a").write("\n")
PY

echo "    npm packages: $main_pkg and $platform_pkg"
