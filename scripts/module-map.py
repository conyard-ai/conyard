#!/usr/bin/env python3
"""Prints a map of the Rust modules: purpose, what they use and what uses them.

It reads the text and does not compile it. Known limits: a name that came in by `use a::*` or
by `as`, a path that starts with `::`, and test files of their own are not told apart.
"""

import argparse
import json
import re
import sys
from pathlib import Path

# Modules that nothing uses yet, and why they stay: name -> reason, with an issue where there is one.
ALLOWED = {
    "engine::health": "unconnected (#806)",
    "engine::leaks": "unconnected (#806)",
    "engine::lint": "unconnected (#806)",
    "engine::overview::tail": "unconnected (#806)",
    "engine::phases": "unconnected (#806)",
    "engine::plan_use": "unconnected (#806)",
    "web::view::ideas": "unconnected (#806)",
    "web::view::steps": "unconnected (#806)",
    "web::view::theme": "unconnected (#806)",
    "web::view::tray": "unconnected (#806)",
    "engine::locks::linux": "lock.rs includes it by its path",
    "engine::locks::macos": "lock.rs includes it by its path",
    "engine::breaks": "only its part engine::breaks::run is called",
}

IDENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
TOKEN = re.compile(r"::|\{|\}|,|\*|[A-Za-z_][A-Za-z0-9_]*")
ROOT = re.compile(r"(?<![A-Za-z0-9_:])(crate|super|self|conyard_[A-Za-z_][A-Za-z0-9_]*)(?=\s*::)")
SHORT = re.compile(r"(?<![A-Za-z0-9_:.])([a-z_][A-Za-z0-9_]*)((?:\s*::\s*[A-Za-z_][A-Za-z0-9_]*)+)")
ITEM = re.compile(
    r"(?:pub(?:\([^)]*\))?\s+)?(?:(?:unsafe|async|const|extern)\s+)*"
    r"(?:fn|impl|mod|use|struct|enum|trait|type|static|const|let|union|macro_rules|extern)\b"
)
CHAIN = re.compile(r"\s*::\s*([A-Za-z_][A-Za-z0-9_]*)")
USE = re.compile(r"\buse\b")
CFG = re.compile(r"#\[cfg(?=\()")
CHAR = re.compile(r"'(?:\\(?:u\{[^}]*\}|x[0-9a-fA-F]{2}|.)|[^\\'\n])'")
SENTENCE = re.compile(r'[.!?](?=["\')\]]*(?:\s|$))')
RAW_STRING = re.compile(r'(?:[bc]?r|r[bc])(#*)"')
PLAIN_STRING = re.compile(r'[bc]?"')


def blank(out, code, start, end):
    for k in range(start, end):
        if code[k] != "\n":
            out[k] = " "


def match_delim(code, start, opening, closing):
    depth = 1
    for k in range(start + 1, len(code)):
        depth += (code[k] == opening) - (code[k] == closing)
        if depth == 0:
            return k + 1
    return len(code)


def comment_end(code, start):
    """The place after a block comment, which may hold other block comments."""
    j, depth = start + 2, 1
    while j < len(code) and depth:
        pair = code[j : j + 2]
        delta = (pair == "/*") - (pair == "*/")
        depth += delta
        j += 2 if delta else 1
    return j


def plain(code):
    """Blanks comments and literals, keeping newlines and character positions."""
    out, n, i = list(code), len(code), 0
    while i < n:
        if code.startswith("//", i):
            j = code.find("\n", i)
            j = n if j < 0 else j
        elif code.startswith("/*", i):
            j = comment_end(code, i)
        elif m := RAW_STRING.match(code, i):
            hashes = "#" * len(m.group(1))
            end = code.find('"' + hashes, m.end())
            j = n if end < 0 else end + 1 + len(hashes)
        elif m := PLAIN_STRING.match(code, i):
            j = m.end()
            while j < n and code[j] != '"':
                j += 2 if code[j] == "\\" else 1
            j = min(j + 1, n)
        elif m := CHAR.match(code, i):
            j = m.end()
        else:
            i += 1
            continue
        blank(out, code, i, j)
        i = j
    return "".join(out)


def only_test(cfg):
    """Whether this condition can hold only in a test: `test`, or `all` and `any` around it."""
    cfg = cfg.strip()
    m = re.fullmatch(r"(all|any)\s*\((.*)\)", cfg, re.S)
    if not m:
        return cfg == "test"
    parts, depth, start = [], 0, 0
    inner = m.group(2)
    for k, c in enumerate(inner + ","):
        depth += (c == "(") - (c == ")")
        if c == "," and depth == 0:
            parts.append(inner[start:k])
            start = k + 1
    parts = [only_test(p) for p in parts if p.strip()]
    return any(parts) if m.group(1) == "all" else bool(parts) and all(parts)


def without_tests(code):
    """Blanks every item that exists only in a test."""
    out, n, i = list(code), len(code), 0
    while m := CFG.search(code, i):
        end = match_delim(code, m.end(), "(", ")")
        if not only_test(code[m.end() + 1 : end - 1]):
            i = end
            continue
        j = match_delim(code, m.start() + 1, "[", "]")
        while True:
            while j < n and code[j].isspace():
                j += 1
            if not code.startswith("#[", j):
                break
            j = match_delim(code, j + 1, "[", "]")
        # A field, a variant or a match arm ends at its comma. In an item a comma may stand
        # between type parameters, so only its block or semicolon ends it.
        single = not ITEM.match(code, j)
        k, depth = j, 0
        while k < n:
            c = code[k]
            if not depth and (c in ")]}" or (single and c == ",")):
                break
            if c == "{" and not depth:
                k = match_delim(code, k, "{", "}")
                break
            depth += (c in "([{") - (c in ")]}")
            if c == ";" and not depth:
                k += 1
                break
            k += 1
        blank(out, code, m.start(), k)
        i = k
    return "".join(out)


def purpose_of(text):
    # A licence and attributes may stand before the first line that starts with `//!`.
    code, at = plain(text), 0
    while at < len(text) and not text.startswith("//!", at):
        if text.startswith("//", at):
            at = (text.find("\n", at) + 1) or len(text)
        elif text.startswith("/*", at):
            at = comment_end(text, at)
        elif code.startswith("#![", at):
            at = match_delim(code, at + 2, "[", "]")
        elif code[at].isspace():
            at += 1
        else:
            break
    lines = []
    for s in map(str.strip, text[at:].splitlines()):
        if not s.startswith("//!"):
            break
        lines.append(s[3:].strip())
    text = re.sub(r"\s+", " ", " ".join(lines)).strip()
    m = SENTENCE.search(text)
    return text[: m.end()].strip() if m else text


def root(word, source, crates):
    """Returns the absolute segments of a path root, or None."""
    if word == "crate":
        return (source[0],)
    if word == "super":
        return source[:-1]
    if word == "self":
        return source
    if word.startswith("conyard_") and word[8:] in crates and word[8:] != source[0]:
        return (word[8:],)
    return None


def parse_use(toks, pos, prefix, out):
    if pos >= len(toks):
        return pos
    if toks[pos] == "{":
        pos += 1
        while pos < len(toks) and toks[pos] != "}":
            pos = parse_use(toks, pos, prefix, out)
            pos += toks[pos : pos + 1] == [","]
        return pos + (pos < len(toks))
    if toks[pos] == "*":
        out.append(prefix)
    if not IDENT.fullmatch(toks[pos]):
        return pos + 1
    word = toks[pos]
    cur = prefix if word == "self" else prefix[:-1] if word == "super" else prefix + (word,)
    pos += 1
    if toks[pos : pos + 1] == ["::"]:
        if toks[pos + 1 : pos + 2] == ["*"]:
            out.append(cur)
            return pos + 2
        return parse_use(toks, pos + 1, cur, out)
    out.append(cur)
    return pos + 2 if toks[pos : pos + 1] == ["as"] else pos


def use_end(code, j):
    depth, k = 0, j
    while k < len(code) and (code[k] != ";" or depth):
        depth += (code[k] in "({[") - (code[k] in ")}]")
        k += 1
    return min(k + 1, len(code))


def candidates(code, source, crates, children):
    """Module paths named by use trees and by ordinary paths."""
    found, rest = [], list(code)
    for m in USE.finditer(code):
        j = m.end()
        while j < len(code) and code[j].isspace():
            j += 1
        w = IDENT.match(code, j)
        if w and (w.group() in ("crate", "super", "self") or
                  (w.group().startswith("conyard_") and root(w.group(), source, crates))):
            k = use_end(code, j)
            toks = TOKEN.findall(code[j:k])
            base = root(toks[0], source, crates)
            if base and len(toks) > 1 and toks[1] == "::":
                parse_use(toks, 2, base, found)
            blank(rest, code, m.start(), k)
    rest = "".join(rest)
    # A name brought in by `use`, and a child module, start a path without any root:
    # `view::board::page()` after `use crate::view`, or `up::status()` after `mod up`.
    short = {cand[-1]: cand for cand in found if cand}
    short.update({child: source + (child,) for child in children})
    for m in SHORT.finditer(rest):
        if m.group(1) in short:
            found.append(short[m.group(1)] + tuple(IDENT.findall(m.group(2))))
    for m in ROOT.finditer(rest):
        base = root(m.group(1), source, crates)
        if not base:
            continue
        chain, j = [], m.end()
        while cm := CHAIN.match(rest, j):
            chain.append(cm.group(1))
            j = cm.end()
        segs = list(base)
        for part in chain:
            segs = segs[:-1] if part == "super" else segs if part == "self" else segs + [part]
        found.append(tuple(segs))
    return found


def build(folder):
    srcs = {p.name: p / "src" for p in (folder / "crates").iterdir()
            if p.is_dir() and (p / "src").is_dir()}
    crates = sorted(srcs)
    modules = {}
    for crate in crates:
        src = srcs[crate]
        for path in sorted(src.rglob("*.rs")):
            parts = list(path.relative_to(src).with_suffix("").parts)
            if parts in (["lib"], ["main"]):
                parts = []
            elif parts[-1] == "mod":
                parts.pop()
            modules["::".join([crate] + parts)] = {
                "crate": crate,
                "path": path,
                "purpose": purpose_of(path.read_text()),
            }
    uses = {name: set() for name in modules}
    for name, m in modules.items():
        code = without_tests(plain(m.pop("path").read_text()))
        children = [n.rsplit("::", 1)[1] for n in modules if "::" in n and n.rsplit("::", 1)[0] == name]
        for cand in candidates(code, tuple(name.split("::")), crates, children):
            for k in range(len(cand), 0, -1):
                target = "::".join(cand[:k])
                if target in modules:
                    uses[name].update({target} - {name})
                    break
    for name, m in modules.items():
        m["uses"] = sorted(uses[name])
        m["used_by"] = sorted(o for o, ts in uses.items() if name in ts)
    unused = sorted(n for n in modules if "::" in n and not modules[n]["used_by"])
    return {"crates": crates, "modules": modules, "unused": unused}


def markdown(data):
    fmt = lambda xs: ", ".join(f"`{x}`" for x in xs) or "—"
    lines = []
    for crate in data["crates"]:
        lines += [f"## {crate}", ""]
        for name, m in data["modules"].items():
            if m["crate"] == crate:
                lines += [f"- `{name}` — {m['purpose']}", f"  uses: {fmt(m['uses'])}",
                          f"  used by: {fmt(m['used_by'])}"]
        lines.append("")
    lines += ["## Used by nothing", ""] + [
        f"- `{n}` — {data['modules'][n]['purpose']}" for n in data["unused"]]
    return "\n".join(lines).rstrip() + "\n"


def direct_users(data, name):
    """Users that reach the module itself, not only a path through it to a child."""
    modules = data["modules"]
    out = []
    for user in modules[name]["used_by"]:
        if user.startswith(name + "::") or name.startswith(user + "::"):
            continue
        uses = modules[user]["uses"]
        children = [t for t in uses if t.startswith(name + "::") and t in modules]
        if (name in uses and not children) or any(
                t.startswith(name + "::") and t not in modules for t in uses):
            out.append(user)
    return out


def check(data, allowed):
    """Names each module that nothing uses, and each stale allowance."""
    modules, unused = data["modules"], set(data["unused"])
    lines = [n for n in data["unused"] if n not in allowed]
    for n, reason in sorted(allowed.items()):
        if n not in modules:
            lines.append(f"{n}: {reason} — does not exist")
        elif n not in unused and direct_users(data, n):
            lines.append(f"{n}: {reason} — used by now")
    if lines:
        print("\n".join(lines))
        print("Connect the module, remove it, or add it to ALLOWED with its issue.")
        return 1
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("folder", nargs="?", help="folder to map (default: this project)")
    ap.add_argument("--json", action="store_true", help="print one JSON object")
    ap.add_argument("--check", action="store_true", help="name each module that nothing uses")
    ap.add_argument("--allow", action="append", metavar="NAME",
                    help="allow NAME in --check (repeatable; replaces ALLOWED)")
    args = ap.parse_args()
    folder = Path(args.folder) if args.folder else Path(__file__).resolve().parent.parent
    data = build(folder)
    if args.check:
        allowed = ({n: "allowed by --allow" for n in args.allow} if args.allow is not None
                   else ALLOWED if args.folder is None else {})
        sys.exit(check(data, allowed))
    print(json.dumps(data, indent=2, sort_keys=True) if args.json else markdown(data), end="")


if __name__ == "__main__":
    main()
