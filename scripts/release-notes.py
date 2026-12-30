#!/usr/bin/env python3
"""Print the CHANGELOG section for a release tag as the GitHub release body.

    scripts/release-notes.py v1.0.0 > release-notes.md

The tag may be given with or without the leading ``v``. If the CHANGELOG has no
section for the tag, the script prints a short pointer instead of inventing
notes.
"""

from __future__ import annotations

import os
import pathlib
import re
import sys


def main() -> int:
    tag = sys.argv[1] if len(sys.argv) > 1 else ""
    version = tag[1:] if tag.startswith("v") else tag
    if not version:
        print("usage: release-notes.py <tag>", file=sys.stderr)
        return 2

    repo = os.environ.get("GITHUB_REPOSITORY", "fumaly/harmus")
    changelog = pathlib.Path("CHANGELOG.md").read_text(encoding="utf-8")
    heading = re.compile(rf"^## \[?{re.escape(version)}\]?[^\n]*$", re.MULTILINE)
    match = heading.search(changelog)
    if match is None:
        print(f"Release {version}.\n")
        print(f"See [CHANGELOG.md](https://github.com/{repo}/blob/main/CHANGELOG.md) for the changes.")
        return 0

    start = match.end()
    next_heading = re.compile(r"^## ", re.MULTILINE).search(changelog, start)
    section = changelog[start : next_heading.start() if next_heading else None].strip()

    print(f"## Harmus {version}\n")
    if section:
        print(section)
        print()
    print(f"Full changelog: https://github.com/{repo}/blob/main/CHANGELOG.md")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
