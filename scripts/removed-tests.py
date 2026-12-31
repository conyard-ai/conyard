#!/usr/bin/env python3
"""Lists Rust tests below OLD that are nowhere below NEW.

    removed-tests.py OLD NEW

Prints `<test name> <old file>`, sorted. Exit 1 if any, 0 if none, 2 on error.
A test that moved is not removed. When several tests share a name, each one counts. It reads
the text and does not compile it, so a test inside a string would count too.
"""

import re
import sys
from collections import Counter
from pathlib import Path

TEST = re.compile(r"#\[\s*test\s*\]")
BLANK = re.compile(r"\s*")
FN = re.compile(
    r"(?:(?:pub(?:\([^)]*\))?|async|const|unsafe|extern(?:\s+\"[^\"]*\")?)\s+)*"
    r"fn\s+(?:r#)?([^\W\d]\w*)"
)


def without_comments(text):
    """Blanks comments; block comments may hold others. A `//` inside a text ends its line too."""
    out, at = [], 0
    while at < len(text):
        if text.startswith("//", at):
            at = text.find("\n", at)
            if at < 0:
                break
        elif text.startswith("/*", at):
            depth, at = 1, at + 2
            while at < len(text) and depth:
                pair = text[at : at + 2]
                delta = (pair == "/*") - (pair == "*/")
                depth += delta
                at += 2 if delta else 1
            out.append(" ")
        else:
            out.append(text[at])
            at += 1
    return "".join(out)


def after_attributes(text, at):
    """The place behind blanks, comments and further attributes, also over several lines."""
    while True:
        at = BLANK.match(text, at).end()
        if not text.startswith("#[", at):
            return at
        depth = 0
        for at in range(at + 1, len(text)):
            depth += (text[at] == "[") - (text[at] == "]")
            if depth == 0:
                break
        at += 1


def tests(root, files):
    """Test names in `files`, paired with their paths relative to `root`."""
    found = []
    for path in files:
        try:
            text = without_comments(path.read_text(errors="replace"))
        except OSError as error:
            fail(f"Cannot read {path}: {error.strerror}")
        for test in TEST.finditer(text):
            name = FN.match(text, after_attributes(text, test.end()))
            if name:
                found.append((name.group(1), path.relative_to(root).as_posix()))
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
    left = Counter(name for name, _ in new)
    names = Counter(name for name, _ in old)
    kept = set(new)
    removed = []
    for name, rel in sorted(old):
        # Where a name is missing once or more, name first the files that lost it.
        if names[name] > left[name] and (name, rel) not in kept:
            removed.append((name, rel))
            names[name] -= 1
    for name, rel in sorted(old):
        if names[name] > left[name]:
            removed.append((name, rel))
            names[name] -= 1
    removed.sort()
    for name, rel in removed:
        print(f"{name} {rel}")
    return 1 if removed else 0


if __name__ == "__main__":
    sys.exit(main())
