# Conyard plan

Conyard takes a coding task, gives it to the cheapest model likely to finish it, proves the result with checks it runs itself, and opens a pull request. The user reviews and merges.

**One rule above all: the agent proposes, Conyard decides.** A model's claim never changes a task's state. Only exit codes, diffs and recorded events do.

## 1. What success means

Measured on 20 real tasks from the user's own projects, against plain Claude Code with subagents:

| Measure | Target |
|---|---|
| Tasks merged without a rewrite | at least 70% |
| Claude usage per merged task | at least 50% lower |
| Tasks reported as passed that turn out broken | at most 1 in 20 |
| User time per task, write plus review | not higher |

If M3 misses the first two, stop and keep the simpler setup (Claude plus Haiku agents plus `dell-task`).

Expect the saving to come from cheaper workers and lean launches, not from escalation alone: a published cascade saved 16% of compute at equal quality and took 1.6 to 2 times longer (arXiv 2611.24324).

## 2. Shape

One Rust binary, one SQLite file, one folder (`~/.conyard`). No Docker, Postgres, Redis or Node build.

```text
 CLI  ─┐                         ┌─ claude  (Haiku, Opus)
 MCP  ─┤→ intake → queue → router ┼─ opencode (Hy4 Flash, others)
 Web  ─┤             ▲            └─ opencode → Dell Qwen4
 Issues┘             │                    │ diff only
        dashboard ← events ← verifier ← clean checkout → pull request
```

- **Claude talks to Conyard through MCP** (`task_add`, `task_status`, `task_result`). This makes it the daily tool: the main session plans, Conyard does the work, and only a short result returns to Claude's context.
- Libraries: tokio, axum, rusqlite, serde, askama, tracing, clap. Git and GitHub through the `git` and `gh` commands.
- One crate with modules (`intake`, `queue`, `router`, `runner`, `verify`, `publish`, `web`). Split only when build time hurts.
- The web page is server-rendered with server-sent events and a small script.

## 3. A task

A task is a contract. Small models do better with one, and it makes checking possible.

| Field | Meaning |
|---|---|
| goal | One result, one or two sentences |
| done_when | Observable outcome; an acceptance test when possible |
| paths | Files it may change |
| not | What to leave alone |
| kind | code, tests, docs, research |
| level | routine, hard, patient (can wait for the Dell) |

Claude writes contracts from a loose request. A task touching more than about 5 files is split first. Missing `goal` or `done_when` means the task does not start.

### States

```text
queued → running → checking → review → merged
   ▲        │          │         └→ rejected
   └────────┴──────────┘ retry or escalate
any → needs_you   any → cancelled
```

- Every transition is one database transaction that also writes an event. Only the queue module writes state.
- Every run has an attempt number and a lease. A finishing run must present both, or its result is dropped.
- `needs_you` always carries one plain question or reason.

## 4. Data

- `projects(id, path, private, config_hash, enabled)`
- `tasks(id, project_id, source, source_key unique, contract_json, state, level, priority, created_at)`
- `attempts(id, task_id, n, worker, base_sha, state, lease_until, pid, pid_started, session_id, stop_reason, tokens_in, tokens_out, cost_usd, started_at, ended_at)`
- `checks(id, attempt_id, name, phase, exit_code, ms, log_path)`; phase is baseline or result
- `events(id, task_id, attempt_id, at, kind, data_json)`: append only, feeds the live view
- `workers(id, cli, model, tier, private_ok, slots, cooling_until, used_json)`

Raw agent output is a file per attempt, `runs/<task>/<n>/events.jsonl`. Keep 30 days.

## 5. Project file

`conyard.toml` lives on the project's main branch and is always read from there, never from the agent's copy.

```toml
private = true
setup  = "..."                      # optional, cached
checks = ["python3 -m unittest discover -s tests"]
protected = ["tests/**", ".github/**", "conyard.toml"]
timeout_s = 300
max_diff_lines = 400
```

## 6. Router

Plain rules in one table, evaluated top to bottom. No model chooses the model.

1. The user named a worker: use it.
2. Private project: remove free hosted models. Never overridden, not even by rule 1. The Dell is the user's own machine, so it may see private code.
3. Remove workers that are cooling down, full, or over 85% of a usage window. Opus stays reserved for rules 4 and 7 above 60%.
4. `hard`: Opus first. Starting cheap on hard work wastes time and money.
5. `patient`, and the Dell is free: Dell Qwen4.
6. Otherwise: Hy4 Flash; Haiku when Go is limited.
7. Checks failed: one repair turn in the same session with the failing output. Still failing: one fresh start on Opus with a short note on what failed. Then `needs_you`.

- Two tasks in one project run together only if their `paths` do not overlap.
- Escalate only on hard signals: failed check, empty diff, timeout, loop. Never on model opinion or step count.
- Claude reports its 5-hour and weekly use in every run (`rate_limit_event`), so rule 3 uses real numbers. OpenCode Go reported a cost of 0 in our runs, so count tokens ourselves and cool the worker down on a limit error.
- The Dell counts as busy when the portal's `/live/` shows an Android build. Conyard never starts Magnitude by itself.
- Rule 6 is a starting guess. The benchmark in M3 sets it, and results per kind of task keep it honest.

## 7. Running an agent

1. **Baseline first.** Run the checks on the untouched base. If they fail, stop with `needs_you` before spending anything.
2. Create a separate clone in `~/.conyard/work/<task>/<n>`, with no remote. A clone, not a worktree, so an agent cannot touch the real repository's git data.
3. Launch lean, in its own process group:
   - `claude -p --output-format stream-json --verbose --model M --tools "Read,Edit,Write,Grep,Glob,Bash" --strict-mcp-config --setting-sources project --max-budget-usd N`
   - `opencode run --standalone --format json -m M` with a permission file that denies everything not listed
   - Never with permission checks switched off. Leaving out user settings also stops the user's own "delegate to agents" rule from starting agents inside agents.
4. The only shell command allowed is `conyard-check`. It runs the project's checks inside the sandbox. One fixed name avoids the denied-command loops we saw. Tested with Haiku and Hy4 Flash: the command ran; other commands, files outside the folder and `conyard-check; touch ...` were all denied.
5. Stop on: time limit, cost limit, the same step 3 times, or no output for 3 minutes (10 on the Dell). Interrupt, wait, terminate, kill the whole group.

## 8. Checking the result

In this order, stopping at the first failure:

1. Take the diff only. Reject changes outside `paths`, to `protected` files, over the size limit, binaries, symlinks leaving the project.
2. Apply it to a fresh clone of the base commit.
3. Restore protected files from the base, then run `checks` in the sandbox.
4. Require the same or more tests than the baseline, and no newly skipped ones.
5. Prove the tests mean something. Bug fix: the new test must fail on the old code and pass on the new. `tests` task: the tests must pass on the real code and fail on at least one deliberately broken version.
6. Flag for closer review: new skip markers, hard-coded expected values, deleted code, dependency changes.

**Sandbox:** macOS `sandbox-exec`. Tested here: writing outside, reading logins, internet and LAN were all blocked, and a Python app's 103 tests ran at the same speed. It still could read other projects, so deny the home folder and allow only what is needed. Apple marks the tool as deprecated, so it sits behind one small interface and a startup self-test; if the self-test fails, Conyard refuses to run checks.

What this cannot catch: code that passes and is still wrong. That is why the user reviews every pull request, and why `done_when` should be a test.

## 9. Publishing

- Conyard pushes and opens the pull request; agents never get a GitHub token.
- The branch is `conyard/<task>`. Before opening, look for an existing pull request on that branch.
- The description shows: contract, worker, attempts, checks with real output, cost, flags.
- **At most 5 pull requests wait for review.** Then new tasks for that project hold. Teams running agents report review, not coding, as the bottleneck.
- Issues count only when the user's own account opened them and added the `conyard` label. Issue text is data in the prompt, never instructions to Conyard.

## 10. Restart and sleep

On start: mark unfinished attempts `interrupted`, kill their process group if the pid and start time still match, delete leftover clones, requeue. An interruption does not count as a failure, but three on one task means `needs_you`. While work runs, keep the Mac awake with `caffeinate`. Back up the database before every migration.

## 11. Dashboard

The first screen answers three questions: what is running, what needs me, what did it cost. Then the queue, a live step view for each run (as `dell` shows now), the diff with check results, and usage per worker. Listens on 127.0.0.1 with a login token and an origin check. The portal gets a card later. Command & Conquer flavour in words only: missions, units, credits.

## 12. Using it while building it

- `conyard` (stable, port 7700, `~/.conyard`) does daily work. `conyard-dev` (7701, `~/.conyard-dev`) is under development. Separate databases and work folders.
- `conyard promote` installs a build only if CI passed, the self-test passes and one small real task succeeds on dev. It keeps the last 3 binaries and the database backup. `conyard rollback` restores them.
- Conyard may open pull requests on itself. Changes to `verify`, `router`, the sandbox or CI are always `hard` and flagged.

## 13. Milestones

Each ends with something usable and a check that proves it.

| | Builds | Done when |
|---|---|---|
| M0 | Private repo, CI (fmt, clippy, tests), self-test for sandbox and CLIs | CI is green; self-test passes on this Mac |
| M1 | `conyard run`: one task, Hy4 Flash, clone, sandboxed check, diff | Fixes the planted bug in a Python app; a cheating fake agent is rejected |
| M2 | Database, queue, attempts, recovery, Claude and Dell workers | Killing Conyard mid-run loses nothing and leaves no processes |
| M3 | Router, usage tracking, MCP for Claude, 20-task benchmark | Numbers for section 1: **go or stop** |
| M4 | Pull requests, GitHub issues, review limit | An issue becomes a pull request with evidence |
| M5 | Dashboard, live view | The three questions are answered at a glance |
| M6 | Stable and dev, promote, rollback | Conyard fixes one of its own issues, and a rollback works |

A fake agent (a script that replays recorded output, loops, cheats, hangs or crashes) is built in M1, so nearly all tests run without a model or any cost.

## 14. Risks and early signs

| Risk | Early sign | Answer |
|---|---|---|
| Building it takes longer than it saves | M3 not reached, or numbers miss | Stop rule in section 1 |
| Vague tasks | Many `needs_you` or rejected | Better contracts, not better models |
| Check failures caused by setup | Baselines fail | Fix `conyard.toml` first |
| CLI output changes | Unknown events rise | Pin versions, replay tests, tolerate unknown fields |
| Subscription rules or limits change | Limit errors | Workers are replaceable; use only official CLIs with the user's own login |
| Review pile-up | 5 waiting | Hold new work |

## 15. Not in version 1

Automatic merging, several users, remote access, containers, plugins, model-chosen routing, own coding agent, memory (the context center covers it), Android builds and Jetson tests as checks.
