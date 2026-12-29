#!/usr/bin/env python3
"""Write the release manifest from the archives in a directory.

    scripts/release-manifest.py dist > dist/release-manifest.json

The manifest lists every asset with its SHA-256 and the platform metadata the
build recorded in `manifest-<target>.json`, so a mirror, a package manager, or
an auditor can check what a release contains without unpacking it.
"""
import hashlib
import json
import pathlib
import sys


def digest(path: pathlib.Path) -> str:
    sha = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            sha.update(chunk)
    return sha.hexdigest()


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    root = pathlib.Path(sys.argv[1])
    if not root.is_dir():
        print(f"no such directory: {root}", file=sys.stderr)
        return 2

    targets = {}
    for manifest in sorted(root.glob("manifest-*.json")):
        data = json.loads(manifest.read_text())
        targets[data["target"]] = data

    archives = []
    for path in sorted(list(root.glob("harmus-v*.tar.gz")) + list(root.glob("harmus-v*.zip"))):
        # harmus-v<version>-<os>-<arch>.<ext>
        stem = path.name
        for suffix in (".tar.gz", ".zip"):
            if stem.endswith(suffix):
                stem = stem[: -len(suffix)]
                break
        parts = stem.split("-")
        target = "-".join(parts[2:]) if len(parts) > 2 else "unknown"
        version = parts[1].lstrip("v") if len(parts) > 1 else "unknown"
        archives.append(
            {
                "name": path.name,
                "version": version,
                "target": target,
                "sha256": digest(path),
                "size": path.stat().st_size,
                "manifest": targets.get(target),
            }
        )

    manifest = {
        "name": "harmus",
        "version": archives[0]["version"] if archives else "unknown",
        "assets": archives,
        "targets": sorted(targets),
        "layout": [
            "bin/harmus",
            "bin/harmus-core",
            "bin/harmus-tui",
            "lib/harmus.js",
            "lib/bun",
            "lib/sdk",
            "share/completions",
            "share/licenses",
            "VERSION",
            "harmus-manifest.json",
        ],
        "provenance": {
            "source": "https://github.com/fumaly/harmus",
            "workflow": ".github/workflows/release.yml",
        },
    }
    json.dump(manifest, sys.stdout, indent=2, sort_keys=True)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
