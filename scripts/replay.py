#!/usr/bin/env python3
"""Replays finished tasks from the commit they started at, to compare agents and settings.

  replay.py pick 41 46 ...        write down the tasks, once, before the first run
  replay.py run --worker NAME     run each task --times times, each in a Conyard of its own
  replay.py report                show what was measured
  replay.py report --compare A B   compare two rounds on their common tasks

Nothing here touches the real queue: it is only read, and each run has its own copy of the
project and its own Conyard folder. No pull request is made. All results stay on this computer.
"""

import argparse
import json
import os
import re
import shutil
import sqlite3
import statistics
import subprocess
import sys
import time
from pathlib import Path

HOME = Path(os.environ.get("CONYARD_HOME") or Path.home() / ".conyard")
BENCH = HOME / "benchmark"
TASKS = BENCH / "tasks.json"
RESULTS = BENCH / "results.jsonl"


def toml(value):
    """The few kinds of values that a contract holds. JSON strings are TOML strings too."""
    if isinstance(value, dict):
        return "{" + ", ".join(f"{k} = {toml(v)}" for k, v in value.items() if v is not None) + "}"
    if isinstance(value, list):
        return "[" + ", ".join(map(toml, value)) + "]"
    return json.dumps(value).replace("\x7f", "\\u007f")


def contract_text(contract):
    # `after` names issues of the real queue, which this Conyard does not know.
    return "".join(f"{k} = {toml(v)}\n" for k, v in contract.items() if v is not None and k != "after")


def rows():
    """What was measured so far. A line that was cut by an interruption is left out."""
    found = []
    for line in filter(None, RESULTS.read_text().splitlines() if RESULTS.exists() else []):
        try:
            found.append(json.loads(line))
        except ValueError:
            print("One broken line in the results is left out.", file=sys.stderr)
    return found


def plain(name):
    """A name that becomes a folder."""
    if not re.fullmatch(r"\w[\w.-]*", name) or ".." in name:
        raise argparse.ArgumentTypeError("only letters, digits, . _ and -")
    return name


def pick(args):
    if TASKS.exists():
        sys.exit(f"{TASKS} exists. The tasks are fixed before the first run, so it is not changed.")
    db = sqlite3.connect(f"file:{HOME / 'conyard.db'}?mode=ro", uri=True)
    chosen = []
    for number in args.ids:
        row = db.execute(
            "SELECT t.contract_json, p.path, a.base_sha FROM tasks t JOIN projects p ON p.id = t.project_id"
            " JOIN attempts a ON a.task_id = t.id WHERE t.id = ? AND t.state = 'merged' ORDER BY a.n LIMIT 1",
            [number],
        ).fetchone()
        if not row:
            sys.exit(f"Task {number} was not merged or has no attempt.")
        chosen.append({"id": number, "project": row[1], "base": row[2], "contract": json.loads(row[0])})
    BENCH.mkdir(parents=True, exist_ok=True)
    TASKS.write_text(json.dumps({"picked": time.strftime("%Y-%m-%d"), "tasks": chosen}, indent=1))
    print(f"{len(chosen)} tasks are written to {TASKS}.")


def git(folder, *args):
    subprocess.run(["git", "-C", str(folder), *args], check=True, capture_output=True, text=True)


def prepare(task, folder, overlay):
    """The project as it was, with a home folder for one run of Conyard."""
    project, home = folder / "project", folder / "home"
    subprocess.run(["git", "clone", "-q", "--no-checkout", task["project"], str(project)], check=True)
    git(project, "checkout", "-q", "-B", "main", task["base"])
    # Without it the later commits, which hold the answer, stay out of the way.
    git(project, "remote", "remove", "origin")
    if overlay:
        shutil.copytree(overlay, project, dirs_exist_ok=True)
        git(project, "add", "-A")
        git(project, "-c", "user.name=replay", "-c", "user.email=replay@example.invalid", "commit", "-qm", "Overlay")
    home.mkdir()
    shutil.copy(HOME / "settings.toml", home / "settings.toml")
    # The limit for checks holds for the whole computer.
    (HOME / "slots").mkdir(exist_ok=True)
    (home / "slots").symlink_to(HOME / "slots")
    (folder / "task.toml").write_text(contract_text(task["contract"]))
    return project, home


def measure(home, output):
    run = home / "runs/1/1"
    try:
        result = json.loads((run / "result.json").read_text())
    except (OSError, ValueError):
        last = (output.strip().splitlines() or ["no result"])[-1]
        return {"proven": False, "reason": last[:200], "broken": True}
    cached = calls = 0
    log = run / "events.jsonl"
    for line in log.read_text(errors="replace").splitlines() if log.exists() else []:
        try:
            event = json.loads(line)
        except ValueError:
            continue
        part = event.get("part") or {}
        calls += event.get("type") == "tool_use"
        if event.get("type") == "step_finish":
            cached += ((part.get("tokens") or {}).get("cache") or {}).get("read") or 0
    reason = result.get("reason")
    return {
        "proven": bool(result.get("verified")),
        "first_try": bool(result.get("verified")) and "(turn 2)" not in output,
        "reason": reason.splitlines()[0][:200] if reason else None,
        "seconds": result.get("seconds", 0),
        "tokens_in": result.get("tokens_in", 0),
        "tokens_cached": cached,
        "tokens_out": result.get("tokens_out", 0),
        "calls": calls,
        # Such a run says nothing about the agent.
        "broken": bool(reason) and "before any change" in reason,
    }


def run(args):
    tasks = json.loads(TASKS.read_text())["tasks"]
    if args.only:
        tasks = [t for t in tasks if t["id"] in args.only]
    seen = {(r["label"], r["worker"], r["task"], r["time"]) for r in rows()}
    version = subprocess.run([args.conyard, "--version"], capture_output=True, text=True).stdout.strip()
    # All tasks once, then all again, so a slow hour does not hit one task only.
    for n in range(1, args.times + 1):
        for task in tasks:
            key = (args.label, args.worker, task["id"], n)
            if key in seen:
                continue
            folder = BENCH / "runs" / args.label / args.worker / f"{task['id']}-{n}"
            if folder.exists():
                shutil.rmtree(folder)  # An unfinished run of this script.
            folder.mkdir(parents=True)
            project, home = prepare(task, folder, args.overlay)
            env = {**os.environ, "CONYARD_HOME": str(home)}
            subprocess.run([args.conyard, "enable", "--yes"], cwd=project, env=env, check=True, capture_output=True)
            command = [args.conyard, "run", str(folder / "task.toml"), "--worker", args.worker]
            out = subprocess.run(command, cwd=project, env=env, capture_output=True, text=True)
            output = out.stdout + out.stderr
            (folder / "output.txt").write_text(output)
            row = dict(zip(("label", "worker", "task", "time"), key), version=version, **measure(home, output))
            with RESULTS.open("a") as file:
                # Starts a new line itself, in case the last one was cut.
                file.write("\n" + json.dumps(row))
            shutil.rmtree(project)
            word = "proven" if row["proven"] else f"not proven: {row['reason']}"
            print(f"{task['id']} ({n}): {word}, {row.get('seconds', 0)} s", flush=True)


def report(_):
    groups = {}
    for row in rows():
        groups.setdefault((row["label"], row["worker"]), []).append(row)
    print(f"{'agent':24} {'runs':>4} {'first':>6} {'proven':>6} {'seconds':>8} {'new in':>9} {'reread':>10} {'out':>8} {'calls':>5}")
    for (label, worker), all_runs in sorted(groups.items()):
        good = [r for r in all_runs if not r["broken"]]
        proven = [r for r in good if r["proven"]]
        # Everything that was spent, failures too, for each proven result.
        each = lambda name: round(sum(r[name] for r in good) / len(proven)) if proven else "-"
        first = sum(r["first_try"] for r in good)
        print(
            f"{label + '/' + worker:24} {len(good):4} {first:6} {len(proven):6} {each('seconds'):>8}"
            f" {each('tokens_in'):>9} {each('tokens_cached'):>10} {each('tokens_out'):>8} {each('calls'):>5}"
        )
        spread = [r["seconds"] for r in proven]
        if len(spread) > 1:
            print(f"{'':24} seconds of one run: {min(spread)} to {max(spread)}, middle {statistics.median(spread):.0f}")
        if len(good) < len(all_runs):
            print(f"{'':24} {len(all_runs) - len(good)} runs could not start and are left out")


def compare(args):
    """Two rounds, weighted by task: every task counts once for each label."""
    a, b = args.compare
    by_label = {a: [], b: []}
    for row in rows():
        if row["label"] in by_label:
            by_label[row["label"]].append(row)
    good = {label: [r for r in all_runs if not r.get("broken")] for label, all_runs in by_label.items()}
    started = {label: {r["task"] for r in good_runs} for label, good_runs in good.items()}
    common = sorted(started[a] & started[b])
    fields = ("first_try", "proven", "seconds", "tokens_in", "tokens_cached", "tokens_out", "calls")

    print(f"compare {a} {b}")
    print(
        f"{'label':16} {'tasks':>5} {'runs':>4} {'first':>5} {'proven':>6} {'seconds':>8}"
        f" {'tokens_in':>9} {'tokens_cached':>13} {'tokens_out':>10} {'calls':>5}"
    )
    for label in (a, b):
        runs = [r for r in good[label] if r["task"] in common]
        # Average a task's runs first, then the tasks, so a task ran more often gains no weight.
        per_task = []
        for task in common:
            task_runs = [r for r in runs if r["task"] == task]
            per_task.append({f: sum(r.get(f, 0) for r in task_runs) / len(task_runs) for f in fields})
        mean = {f: sum(t[f] for t in per_task) / len(common) if common else 0 for f in fields}
        print(
            f"{label:16} {len(common):5} {len(runs):4} {mean['first_try'] * len(common):5.1f}"
            f" {mean['proven'] * len(common):6.1f} {mean['seconds']:8.1f} {mean['tokens_in']:9.1f}"
            f" {mean['tokens_cached']:13.1f} {mean['tokens_out']:10.1f} {mean['calls']:5.1f}"
        )
    print("first and proven count tasks; the other columns are averaged over tasks.")
    for label, other in ((a, b), (b, a)):
        only = sorted(started[label] - started[other])
        if only:
            print(f"Only {label}: {', '.join(map(str, only))}")
    for label in (a, b):
        tasks = [r["task"] for r in by_label[label] if r.get("broken")]
        never = sorted(set(tasks) - started[label])
        if never:
            print(f"Could not start: {label} {', '.join(map(str, never))}")
        # The task has other runs, and only those count.
        some = sum(task in started[label] for task in tasks)
        if some:
            print(f"{label}: {some} runs of other tasks could not start and are left out")
    if len(common) < 5:
        print("Fewer than five common tasks: these numbers decide nothing.")


def main():
    global RESULTS
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(required=True)
    one = commands.add_parser("pick")
    one.add_argument("ids", type=int, nargs="+")
    one.set_defaults(call=pick)
    one = commands.add_parser("run")
    one.add_argument("--worker", required=True, type=plain)
    one.add_argument("--times", type=int, default=3)
    one.add_argument("--label", default="today", type=plain, help="what is different in this round")
    one.add_argument("--overlay", help="a folder whose files are added to the project first")
    one.add_argument("--only", type=int, nargs="*")
    one.add_argument("--conyard", default="conyard")
    one.set_defaults(call=run)
    one = commands.add_parser("report")
    one.add_argument("--compare", nargs=2, metavar=("A", "B"))
    one.add_argument("--results", help="folder with results.jsonl")
    one.set_defaults(call=lambda a: compare(a) if a.compare else report(a))
    args = parser.parse_args()
    if getattr(args, "results", None):
        path = Path(args.results)
        RESULTS = path / "results.jsonl" if path.is_dir() else path
    args.call(args)


if __name__ == "__main__":
    main()
