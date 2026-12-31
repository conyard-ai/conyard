#!/usr/bin/env python3
"""Lists Rust tests below OLD that are nowhere below NEW.

    removed-tests.py OLD NEW

Prints `<test name> <old file>`, sorted. Exit 1 if any, 0 if none, 2 on error.
A test that moved is not removed. When several tests share a name, each one counts. It reads
the text and does not compile it. A test that only stands in a comment or in quotes is none.
"""

import re
import sys
from collections import Counter
from pathlib import Path

TEST = re.compile(r"#\s*\[\s*test\s*\]")
ATTRIBUTE = re.compile(r"#\s*\[")
# A raw text, a text, a letter, a line comment, or the start of a block comment.
TOKEN = re.compile(
    r"""(?:[bc]?r)(#*)".*?"\1|[bc]?"(?:\\.|[^"\\])*"|'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'\n])'"""
    r"""|//[^\n]*|/\*""",
    re.S,
)
BLANK = re.compile(r"\s*")
FN = re.compile(
    r"(?:(?:pub(?:\([^)]*\))?|async|const|unsafe|extern(?:\s+\"[^\"]*\")?)\s+)*"
    r"fn\s+(?:r#)?([^\W\d]\w*)"
)


def code_only(text):
    """The code without comments and without what stands in quotes, where a `/*` means nothing."""
    out, at = [], 0
    while m := TOKEN.search(text, at):
        out.append(text[at : m.start()])
        at = m.end()
        if m.group() == "/*":
            depth = 1
            while at < len(text) and depth:
                pair = text[at : at + 2]
                delta = (pair == "/*") - (pair == "*/")
                depth += delta
                at += 2 if delta else 1
        out.append(" " if m.group().startswith("/") else '""')
    return "".join(out) + text[at:]


def after_attributes(text, at):
    """The place behind blanks, comments and further attributes, also over several lines."""
    while True:
        at = BLANK.match(text, at).end()
        attribute = ATTRIBUTE.match(text, at)
        if not attribute:
            return at
        depth = 0
        for at in range(attribute.end() - 1, len(text)):
            depth += (text[at] == "[") - (text[at] == "]")
            if depth == 0:
                break
        at += 1


def tests(root, files):
    """Test names in `files`, paired with their paths relative to `root`."""
    found = []
    for path in files:
        try:
            text = code_only(path.read_text("utf-8", "replace"))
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
