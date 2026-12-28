# Conyard plan

> Pending: the per-project `.conyard/` folder and three open questions, see HANDOFF.md.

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

**All four must hold at the end of M3.** If not, stop and keep the simpler setup (Claude plus Haiku agents plus `dell-task`). Claude usage means the dollar value Claude Code reports, failed attempts and planning included. In M3 "merged" means the user accepted the diff.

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
| hard | Yes for design, security, concurrency, unclear bugs |
| can_wait | Yes if hours do not matter; allows the Dell |

Claude writes contracts from a loose request. A task touching more than about 5 files is split first. Missing `goal` or `done_when` means the task does not start.

### States

```text
queued → running → checking → publishing → review → merged
   ▲        │          │                       └→ rejected
   └────────┴──────────┘ retry or escalate
any → needs_you   any → cancelled
```

- Every transition is one database transaction that also writes an event. Only the queue module writes state.
- Every run has an attempt number and a lease, renewed every 10 seconds. A finishing run must present both, or its result is dropped. An expired attempt is first marked dead in the database, then its process group is killed and confirmed gone, and only then may the task run again.
- The exact patch and check results are saved before a task leaves `checking`, so finished work is never paid for twice.
- `needs_you` always carries one plain question or reason.

## 4. Data

- `projects(id, path, config_hash, enabled)`
- `tasks(id, project_id, source, source_key, contract_json, state, priority, created_at)`, unique `(project_id, source, source_key)`. Adding the same task again returns the existing one.
- `attempts(id, task_id, n, worker, base_sha, state, lease_until, pid, pgid, pid_started, session_id, patch_path, patch_sha, stop_reason, tokens_in, tokens_out, cost_usd, started_at, ended_at)`
- `checks(id, attempt_id, name, phase, exit_code, ms, tests_json, log_path)`; phase is baseline or result
- `publications(task_id unique, branch, pushed_sha, pr_url, state)`
- `events(id, task_id, attempt_id, at, kind, data_json)`: append only, feeds the live view
- `workers(id, cli, model, tier, private_ok, slots, cooling_until, used_json)`

Raw agent output is a file per attempt, `runs/<task>/<n>/events.jsonl`. Keep 30 days.

## 5. Project file

`conyard.toml` lives on the project's main branch and is always read from there, never from the agent's copy.

```toml
private = true                     # missing means private; free models need an explicit false
setup  = "..."                      # optional, cached
checks = ["python3 -m unittest discover -s tests"]
tests = ["tests/**"]               # new files allowed; existing ones only if the contract names them
test_format = "unittest"           # how to read test names and results
protected = [".github/**", "conyard.toml"]   # never changed by an agent
timeout_s = 300
max_diff_lines = 400
```

## 6. Router

Plain rules in one table, evaluated top to bottom. No model chooses the model.

First, who is allowed. These always win:

1. Private project: remove free hosted models. The Dell is the user's own machine, so it may see private code.
2. Remove workers that failed their last live test, are cooling down or are full.
3. Remove workers past their usage limit: 85% of any window. Opus takes only hard tasks and escalations once Claude is past 60%, and stops at 95%.

Then, who is best among those left:

4. The user named a worker: use it. If rules 1 to 3 removed it, go to `needs_you` with the reason; never swap silently.
5. `hard`: Opus. Starting cheap on hard work wastes time and money. If Opus is past its limit, wait for the window to reset.
6. `can_wait`, not hard, and the Dell is free: Dell Qwen4. Otherwise: Hy4 Flash; Haiku when Go is limited.
7. Checks failed: one repair turn in the same session with the failing output. Still failing: one fresh start on Opus with a short note on what failed, if its limit allows; otherwise wait. A task with a named worker never escalates by itself. Then `needs_you`.

- Two tasks in one project run together only if their `paths` do not overlap.
- Escalate only on hard signals: failed check, empty diff, timeout, loop. Never on model opinion or step count.
- A listed model may still refuse: DeepSeek V4 Pro is in the list but blocked by the account's region setting. So each worker must pass a tiny live test before it gets work.
- Claude reports its 5-hour and weekly use in every run (`rate_limit_event`), so rule 3 uses real numbers. OpenCode Go reported a cost of 0 in our runs, so count tokens ourselves and cool the worker down on a limit error.
- The Dell counts as busy when the portal's `/live/` shows an Android build. Conyard never starts Magnitude by itself. The Dell only serves the model; the agent, the files and the checks stay on the Mac, so no Linux sandbox is needed.
- Rule 6 is a starting guess. The benchmark in M3 sets it, and results per kind of task keep it honest.

## 7. Running an agent

1. **Baseline first.** Run the checks on the untouched base. If they fail, stop with `needs_you` before spending anything.
2. Give the agent a plain copy of the files in `~/.conyard/work/<task>/<n>/files`. **Git's data stays outside, in a separate folder only Conyard uses**, made with `--no-hardlinks`. Tested: an agent that can edit its copy's git settings can make a plain `git diff` run any program, outside every lock. With separate git data, Conyard collects changes safely, new files included.
3. Launch lean, in its own process group:
   - `claude -p --output-format stream-json --verbose --model M --tools "Read,Edit,Write,Grep,Glob,Bash" --strict-mcp-config --setting-sources project --settings '{"disableAllHooks":true}' --max-budget-usd N`. Hooks must be off: in our test a project's own hook ran a command on launch.
   - `opencode run --standalone --format json -m M` with a permission file that denies everything not listed
   - Conyard puts the project's rules (`AGENTS.md`, `CLAUDE.md`) into the prompt itself; with these options Claude ignored `CLAUDE.md` in our test
   - Never with permission checks switched off. Leaving out user settings also stops the user's own "delegate to agents" rule from starting agents inside agents.
4. **Lock the agent process too** with its own profile: it sees only its files, its own CLI's login and the network. Tested: Haiku and Hy4 Flash both finish an edit inside it, while other projects and SSH keys stay unreadable. Pass a clean environment. **Open point for M1:** the tested profile (`docs/evidence/agent-lock.sb`) still allows writing to all of `~/.claude`, which holds the user's settings. Narrow it to what a run needs. A hijacked agent could still leak its own files or its own CLI login over the network; that is the accepted risk, and why outside issue text is not run automatically.
5. The only shell command allowed is `conyard-check`. It asks the service over a local socket to run the project's checks in the stricter, offline lock, because macOS does not allow one lock inside another. One fixed name avoids the denied-command loops we saw. Tested with Haiku and Hy4 Flash: the command ran; other commands, files outside the folder and `conyard-check; touch ...` were all denied.
6. Each worker supports `start` and `resume`. Resume is used for the one repair turn. Tested on Claude and OpenCode, inside the lock.
7. Stop on: time limit, cost limit, the same step 3 times, or no output for 3 minutes (10 on the Dell). Interrupt, wait, terminate, kill the whole group.

## 8. Checking the result

In this order, stopping at the first failure:

1. Collect the changes with Conyard's own git data. Reject changes outside `paths`, any `protected` file, existing tests the contract does not name, binaries, links leaving the project, or a diff over the size limit.
2. Apply the patch to a fresh copy of the base commit.
3. Run `checks` in the offline lock.
4. Compare test names and results with the baseline: every test that existed and passed must still exist and pass, and none may be newly skipped. Counting tests is not enough, since two empty tests can replace one good one.
5. Prove new tests mean something. Bug fix: the new test must fail on the old code and pass on the new. `tests` task: it must fail when the behaviour named in `done_when` is broken, using the break given in the contract. Without one, the result says "test strength not proven".
6. Flag for closer review: new skip markers, hard-coded expected values, deleted code, dependency changes.

**Sandbox:** macOS `sandbox-exec`. Tested here with `docs/evidence/check-lock.sb`: writing outside, reading logins and other projects, internet and LAN were all blocked. A Python app's 103 tests passed at the same speed, and a Rust project built and passed its 6. Apple marks the tool as deprecated, so it sits behind one small interface and a startup self-test; if the self-test fails, Conyard refuses to run checks.

What this cannot catch: code that passes and is still wrong. That is why the user reviews every pull request, and why `done_when` should be a test.

## 9. Publishing

- Conyard pushes and opens the pull request; agents never get a GitHub token.
- The branch is `conyard/<task>`. `publishing` is its own state: push, open and record are separate steps, each safe to repeat.
- The description shows: contract, worker, attempts, checks with real output, cost, flags.
- **At most 5 pull requests wait for review.** Then new tasks for that project hold. The queue module reserves the slot in the same transaction that starts publishing, so two tasks cannot both take the last one. Teams running agents report review, not coding, as the bottleneck.
- Issues count only when the user's own account opened them and added the `conyard` label. Issue text is data in the prompt, never instructions to Conyard.

## 10. Restart and sleep

On start: mark unfinished attempts `interrupted`, kill any surviving process group even if its leader is gone (checking start times, since ids are reused), save the diff of any leftover work folder next to its log, then delete the folder and requeue. Publishing is repeatable: look for the branch and pull request first, then continue from there. An interruption does not count as a failure, but three on one task means `needs_you`. While work runs, keep the Mac awake with `caffeinate`. Back up the database before every migration.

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
| M1 | `conyard run`: one task, Hy4 Flash, isolated copy, locked checks, diff | Fixes the planted bug in a Python app; a cheating fake agent is rejected |
| M2 | Database, queue, attempts, recovery, Claude and Dell workers | Killing Conyard mid-run loses nothing and leaves no processes |
| M3 | Router, usage tracking, 20-task benchmark from the command line | Numbers for section 1: **go or stop** |
| M4 | MCP for Claude, pull requests, GitHub issues, review limit | Claude hands over a task, and it becomes a pull request with evidence |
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
