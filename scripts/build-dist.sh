#!/usr/bin/env bash
# Build the release artifacts for one platform from this checkout.
#
#   scripts/build-dist.sh [--target <target>] [--out <dir>] [--bun <path>]
#                         [--no-archive] [--no-npm]
#
# Produces, under <out> (default: dist/):
#   harmus-v<VERSION>-<target>.tar.gz     the canonical binary archive
#   harmus-v<VERSION>-<target>.tar.gz.sha256
#   SHA256SUMS                            all checksums produced so far
#   stage-<target>/                       the archive contents, before packing
#   npm/harmus/                           harmus            (once per version)
#   npm/harmus-<target>/                  harmus-<target>   (platform binaries)
#   manifest-<target>.json                the release manifest entry
#
# The archive layout is fixed:
#   bin/harmus                  launcher (Rust)
#   bin/harmus-core             agent engine
#   bin/harmus-tui              terminal interface (Unix only)
#   lib/harmus.js               bundled CLI (run by the bundled Bun)
#   lib/bun                     bundled Bun runtime
#   lib/sdk/                    @fumaly/harmus-plugin-sdk sources
#   share/web/                  the web app served by harmus connect
#   share/completions/          bash, zsh, fish completions
#   share/licenses/             license notices (Harmus + OpenTUI)
#   VERSION, harmus-manifest.json, README.md, CHANGELOG.md, LICENSE

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

VERSION="$(tr -d '[:space:]' < VERSION)"
OUT="${OUT:-$ROOT/dist}"
BUN_PATH=""
ARCHIVE=1
NPM=1

detect_target() {
        case "$(uname -s)-$(uname -m)" in
                Linux-x86_64 | Linux-amd64) echo "linux-x64" ;;
                Linux-aarch64 | Linux-arm64) echo "linux-arm64" ;;
                Darwin-arm64) echo "macos-arm64" ;;
                MINGW* | MSYS* | CYGWIN*) echo "windows-x64" ;;
                *) echo "unsupported" ;;
        esac
}

TARGET="$(detect_target)"
while [ $# -gt 0 ]; do
        case "$1" in
                --target) TARGET="$2"; shift 2 ;;
                --out) OUT="$2"; shift 2 ;;
                --bun) BUN_PATH="$2"; shift 2 ;;
                --no-archive) ARCHIVE=0; shift ;;
                --no-npm) NPM=0; shift ;;
                -h | --help)
                        sed -n '2,26p' "$0" | sed 's/^# \{0,1\}//'
                        exit 0
                        ;;
                *) echo "unknown argument: $1" >&2; exit 2 ;;
        esac
done

case "$TARGET" in
        linux-x64 | linux-arm64 | macos-arm64 | windows-x64) ;;
        unsupported)
                echo "this host is not a supported release target" >&2
                exit 2
                ;;
        *)
                echo "unsupported release target: $TARGET" >&2
                exit 2
                ;;
esac

STAGE="$OUT/stage-$TARGET"
rm -rf "$STAGE"
mkdir -p "$OUT" "$STAGE/bin" "$STAGE/lib/sdk" "$STAGE/share/completions" "$STAGE/share/licenses"

if [ "$TARGET" != "windows-x64" ] && [ -z "${OPENTUI_LIB_DIR:-}" ]; then
        # opentui-sys panics without this, and a build that forgets to export it
        # is the most common way to break a release build.
        eval "$(sh scripts/fetch-opentui-native.sh)"
        export OPENTUI_LIB_DIR
fi

echo "==> building Rust binaries (release)"
cargo build --release --manifest-path crates/Cargo.toml \
        -p harmus-core -p harmus-launcher
if [ "$TARGET" != "windows-x64" ]; then
        cargo build --release --manifest-path crates/Cargo.toml -p harmus-tui
fi

EXE=""
if [ "$TARGET" = "windows-x64" ]; then EXE=".exe"; fi
# Honour CARGO_TARGET_DIR: a build that pins its own output directory (a release
# container, a Nix build) must not have host binaries copied into the archive.
TARGET_DIR="${CARGO_TARGET_DIR:-crates/target}/release"
cp "$TARGET_DIR/harmus-core$EXE" "$STAGE/bin/harmus-core$EXE"
cp "$TARGET_DIR/harmus$EXE" "$STAGE/bin/harmus$EXE"
if [ -f "$TARGET_DIR/harmus-tui$EXE" ]; then
        cp "$TARGET_DIR/harmus-tui$EXE" "$STAGE/bin/harmus-tui$EXE"
fi
chmod +x "$STAGE/bin/"* 2>/dev/null || true

echo "==> bundling the CLI (bun build --target=bun)"
command -v bun >/dev/null 2>&1 || { echo "bun is required to bundle the CLI" >&2; exit 2; }
bun build packages/harmus/src/bin.ts --target=bun --outfile "$STAGE/lib/harmus.js" >/dev/null

echo "==> web app"
if [ -d apps/web/dist/deploy/static ]; then
        mkdir -p "$STAGE/share/web"
        cp -R apps/web/dist/deploy/static/. "$STAGE/share/web/"
else
        echo "apps/web/dist/deploy/static is missing: the archive would ship without" >&2
        echo "the web app, so harmus connect would serve the fallback page." >&2
        echo "build it first:  cd apps/web && bun install && bun run build" >&2
        exit 1
fi

echo "==> bundling the plugin SDK"
cp packages/harmus-plugin-sdk/package.json "$STAGE/lib/sdk/package.json"
cp -R packages/harmus-plugin-sdk/src "$STAGE/lib/sdk/src"

echo "==> bundling Bun runtime"
if [ -z "$BUN_PATH" ]; then
        BUN_PLATFORM="$TARGET"
        ASSET="$(python3 -c "import json;print(json.load(open('scripts/bun-runtime.json'))['platforms']['$BUN_PLATFORM']['asset'])")"
        SHA="$(python3 -c "import json;print(json.load(open('scripts/bun-runtime.json'))['platforms']['$BUN_PLATFORM']['sha256'])")"
        BASE="$(python3 -c "import json;print(json.load(open('scripts/bun-runtime.json'))['baseUrl'])")"
        BUN_VERSION="$(python3 -c "import json;print(json.load(open('scripts/bun-runtime.json'))['version'])")"
        ZIP="$OUT/cache/$ASSET"
        mkdir -p "$OUT/cache"
        if [ ! -f "$ZIP" ]; then
                echo "    downloading $ASSET ($BUN_VERSION)"
                curl -fsSL "$BASE/bun-v$BUN_VERSION/$ASSET" -o "$ZIP"
        fi
        ACTUAL="$(shasum -a 256 "$ZIP" 2>/dev/null | cut -d' ' -f1 || sha256sum "$ZIP" | cut -d' ' -f1)"
        if [ "$ACTUAL" != "$SHA" ]; then
                echo "checksum mismatch for $ASSET: expected $SHA, got $ACTUAL" >&2
                rm -f "$ZIP"
                exit 1
        fi
        rm -rf "$OUT/cache/bun-extract"
        mkdir -p "$OUT/cache/bun-extract"
        if command -v unzip >/dev/null 2>&1; then
                unzip -q "$ZIP" -d "$OUT/cache/bun-extract"
        else
                python3 - "$ZIP" "$OUT/cache/bun-extract" <<'PY'
import sys, zipfile
zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])
PY
        fi
        BUN_PATH="$(find "$OUT/cache/bun-extract" -type f -name 'bun*' | grep -E 'bun(\.exe)?$' | head -1)"
fi
cp "$BUN_PATH" "$STAGE/lib/$(basename "$BUN_PATH")"
chmod +x "$STAGE/lib/"bun* 2>/dev/null || true

echo "==> completions and notices"
cp completions/harmus.bash completions/harmus.zsh completions/harmus.fish "$STAGE/share/completions/"
cp LICENSE "$STAGE/LICENSE"
cp README.md CHANGELOG.md VERSION "$STAGE/"
if [ -f crates/opentui-native/LICENSE ]; then
        cp crates/opentui-native/LICENSE "$STAGE/share/licenses/opentui-native-LICENSE"
fi
cp LICENSE "$STAGE/share/licenses/harmus-LICENSE"

echo "==> manifest"
COMMIT="$(git rev-parse HEAD 2>/dev/null || echo unknown)"
BUILT_AT="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
CORE_VERSION="$("$STAGE/bin/harmus-core$EXE" version | head -1)"
python3 - "$STAGE/harmus-manifest.json" <<PY
import json, sys
manifest = {
    "name": "harmus",
    "version": "$VERSION",
    "commit": "$COMMIT",
    "target": "$TARGET",
    "os": "$(uname -s | tr '[:upper:]' '[:lower:]')",
    "arch": "$(uname -m)",
    "builtAt": "$BUILT_AT",
    "layout": "bin/harmus, bin/harmus-core, bin/harmus-tui, lib/harmus.js, lib/bun, lib/sdk, share/web, share/completions, share/licenses",
    "binaryVersions": {"core": "$CORE_VERSION"},
    "bunVersion": "$(python3 -c "import json;print(json.load(open('scripts/bun-runtime.json'))['version'])")",
    "provenance": {"source": "https://github.com/fumaly/harmus", "workflow": ".github/workflows/release.yml"},
}
json.dump(manifest, open(sys.argv[1], "w"), indent=2, sort_keys=True)
open(sys.argv[1], "a").write("\n")
PY
cp "$STAGE/harmus-manifest.json" "$OUT/manifest-$TARGET.json"

if [ "$NPM" = 1 ]; then
        echo "==> npm packages"
        OUT="$OUT" TARGET="$TARGET" VERSION="$VERSION" STAGE="$STAGE" EXE="$EXE" \
                bash scripts/build-npm.sh
fi

if [ "$ARCHIVE" = 1 ]; then
        echo "==> archive"
        SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1704067200}"
        if [ "$TARGET" = "windows-x64" ]; then
                ASSET="harmus-v$VERSION-$TARGET.zip"
                rm -f "$OUT/$ASSET"
                python3 - "$STAGE" "$OUT/$ASSET" "$SOURCE_DATE_EPOCH" <<'PY'
import os
import sys
import time
import zipfile

stage, archive, epoch = sys.argv[1], sys.argv[2], int(sys.argv[3])
date_time = time.gmtime(epoch)[:6]

with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as zf:
    entries = []
    for root, dirs, files in os.walk(stage):
        for name in dirs + files:
            path = os.path.join(root, name)
            entries.append((os.path.relpath(path, stage).replace(os.sep, "/"), path))
    for arcname, path in sorted(entries):
        is_dir = os.path.isdir(path)
        info = zipfile.ZipInfo(arcname + ("/" if is_dir else ""), date_time=date_time)
        info.create_system = 3
        info.external_attr = (os.stat(path).st_mode & 0xFFFF) << 16
        if is_dir:
            info.external_attr |= 0x10
            zf.writestr(info, b"")
        else:
            info.compress_type = zipfile.ZIP_DEFLATED
            with open(path, "rb") as src:
                zf.writestr(info, src.read())
PY
        else
                ASSET="harmus-v$VERSION-$TARGET.tar.gz"
                rm -f "$OUT/$ASSET"
                python3 - "$STAGE" "$OUT/$ASSET" "$SOURCE_DATE_EPOCH" <<'PY'
import gzip
import os
import sys
import tarfile

stage, archive, epoch = sys.argv[1], sys.argv[2], int(sys.argv[3])

with open(archive, "wb") as raw:
    with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=epoch, compresslevel=9) as gz:
        with tarfile.open(fileobj=gz, mode="w", format=tarfile.PAX_FORMAT) as tf:
            entries = [("./", stage)]
            for root, dirs, files in os.walk(stage):
                for name in dirs + files:
                    path = os.path.join(root, name)
                    entries.append(("./" + os.path.relpath(path, stage), path))
            for arcname, path in sorted(entries):
                info = tf.gettarinfo(path, arcname)
                info.uid = info.gid = 0
                info.uname = info.gname = "root"
                info.mtime = epoch
                if info.isfile():
                    with open(path, "rb") as src:
                        tf.addfile(info, src)
                else:
                    tf.addfile(info)
PY
        fi
        python3 - "$OUT/$ASSET" "$OUT/$ASSET.sha256" <<'PY'
import hashlib
import pathlib
import sys

archive, checksum = sys.argv[1], sys.argv[2]
digest = hashlib.sha256(pathlib.Path(archive).read_bytes()).hexdigest()
pathlib.Path(checksum).write_text(digest + "\n")
PY
        (cd "$OUT" && for f in *.tar.gz *.zip; do
                [ -f "$f" ] || continue
                printf '%s  %s\n' "$(cat "$f.sha256")" "$f"
        done > SHA256SUMS)
        echo "    $OUT/$ASSET"
fi

echo "done: Harmus v$VERSION ($TARGET) -> $OUT"
