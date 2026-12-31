#!/usr/bin/env python3
"""Lists Rust tests below OLD that are nowhere below NEW.

    removed-tests.py OLD NEW

Prints `<test name> <old file>`, sorted. Exit 1 if any, 0 if none, 2 on error.
"""

import re
import sys
from pathlib import Path

ATTR = re.compile(r"^\s*#\[")
TEST = re.compile(r"#\[\s*test\s*\]")
FN = re.compile(
    r"^\s*(?:(?:pub(?:\([^)]*\))?|async|const|unsafe|extern(?:\s+\"[^\"]*\")?)\s+)*"
    r"fn\s+([A-Za-z_]\w*)\b"
)


def tests(root, files):
    """Test names in `files`, paired with their paths relative to `root`."""
    found = []
    for path in files:
        rel = path.relative_to(root).as_posix()
        pending = False
        for line in path.read_text(errors="replace").splitlines():
            if ATTR.match(line):
                if TEST.search(line):
                    pending = True
                continue
            stripped = line.strip()
            if not stripped or stripped.startswith("//"):
                continue
            name = FN.match(line)
            if name and pending:
                found.append((name.group(1), rel))
            pending = False
    return found


def fail(message):
    print(message, file=sys.stderr)
    sys.exit(2)


def collect(folder):
    root = Path(folder)
    if not root.is_dir():
        fail(f"Missing folder: {folder}")
    files = [p for p in sorted(root.rglob("*.rs")) if p.is_file()]
    if not files:
        fail(f"No *.rs files below {folder}")
    return tests(root, files)


def main():
    if len(sys.argv) != 3:
        fail("Usage: removed-tests.py OLD NEW")
    old, new = collect(sys.argv[1]), collect(sys.argv[2])
    present = {name for name, _ in new}
    removed = sorted({(name, rel) for name, rel in old if name not in present})
    for name, rel in removed:
        print(f"{name} {rel}")
    return 1 if removed else 0


if __name__ == "__main__":
    sys.exit(main())
