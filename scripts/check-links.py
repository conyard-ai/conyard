#!/usr/bin/env python3
"""Names the links between the pages that cannot be followed.

It reads every `*.md` in the folder and below `docs/`. A `[text](target)` outside a code block and code
mark, when it does not start with `http:`, `https:` or `mailto:`, must name a file that exists and,
after `#`, one heading of that file. It prints `FILE:LINE target` and ends with 1. Limits: an indented
code block, a title in the target and a heading in a link.
"""

import argparse
import re
import sys
from pathlib import Path

LINK = re.compile(r"\[[^\]]*\]\(([^)]*)\)")
FENCE = re.compile(r"^\s*(?:```|~~~)")
MARK = re.compile(r"`+[^`]*`+")
HEAD = re.compile(r"#{1,6}\s+(.*)")
SKIP = ("http:", "https:", "mailto:")


def plain(lines):
    """Drops the lines of code blocks and the code marks of the rest, keeping every line."""
    out, block = [], False
    for line in lines:
        if FENCE.match(line):
            block = not block
            out.append("")
        else:
            out.append("" if block else MARK.sub("", line))
    return out


def anchors(lines):
    """The heading names of one page, as on GitHub: `-1`, `-2` on equal names."""
    seen, names, block = {}, [], False
    for line in lines:
        if FENCE.match(line):
            block = not block
        elif not block and (m := HEAD.match(line)):
            key = re.sub(r"\s+", "-", re.sub(r"[^\w\- ]", "", m.group(1)).lower())
            n = seen.get(key, 0)
            seen[key] = n + 1
            names.append(key if not n else f"{key}-{n}")
    return names


def raw(path):
    """The lines of one file."""
    return path.read_text(encoding="utf-8", errors="replace").splitlines()


def headings(path, cache):
    """The heading names of one file, read only once."""
    if path not in cache:
        cache[path] = anchors(raw(path))
    return cache[path]


def follows(page, target, cache):
    """Whether the target names a file that exists and, after `#`, one of its headings."""
    file, _, anchor = target.partition("#")
    at = (page.parent / file).resolve() if file else page.resolve()
    return at.is_file() and (not anchor or anchor in headings(at, cache))


def markdown(folder):
    """Every `*.md` in the folder and below its `docs/`."""
    docs = folder / "docs"
    return sorted(list(folder.glob("*.md")) + (list(docs.rglob("*.md")) if docs.is_dir() else []))


def broken(folder):
    """One `FILE:LINE target` for each link that cannot be followed."""
    cache = {}
    found = []
    for page in markdown(folder):
        for n, line in enumerate(plain(raw(page)), 1):
            for target in LINK.findall(line):
                if not target.startswith(SKIP) and not follows(page, target, cache):
                    found.append(f"{page.relative_to(folder)}:{n} {target}")
    return found


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("folder", nargs="?", help="folder of the pages (default: this project)")
    args = ap.parse_args()
    folder = Path(args.folder) if args.folder else Path(__file__).resolve().parent.parent
    found = broken(folder)
    if found:
        print("\n".join(found))
        print("Point each link at an existing page and one of its headings.")
    sys.exit(1 if found else 0)


if __name__ == "__main__":
    main()