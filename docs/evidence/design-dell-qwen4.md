# Conyard design

## 1. Components and task state machine

One Rust binary, five modules, no framework:

- **store** — SQLite, one writer task, WAL mode.
- **poller** — reads GitHub issues labelled `conyard`, creates tasks, idempotent on issue number.
- **scheduler** — picks the cheapest eligible worker, dispatches, enforces quotas and caps.
- **workers** — one trait `Worker { launch, cancel, stream }`; three adapters: Claude (Haiku/Opus), OpenCode (Hy4 Flash), Dell (SSH to the RTX box, one at a time).
- **verifier** — runs checks in the task worktree from Conyard's own copy of the scripts.
- **dashboard** — axum + SSE over the `events` table; no client-side state.

States: `queued → routed → claimed → running → verifying → passed | failed → pr_open → merged | rejected`, with side states `escalated`, `blocked` (needs the user), `aborted`. Every transition is one transaction that appends an event row *before* the side effect. The scheduler never mutates state directly; it emits an intent, and a single loop applies it. That keeps the machine total and replayable.

## 2. SQLite tables

- `tasks(id, issue, repo, class, privacy, state, attempt, cost_usd, created, updated)`
- `attempts(id, task, worker, model, pid, started, ended, exit, log_path)`
- `checks(id, task, attempt, name, result, detail)`
- `events(id, task, from, to, at, note)` — append-only, the dashboard's only source.
- `quota(worker, window, used, limit, updated)` — 5h/week/month buckets.
- `repos(path, default_branch, allow_paths)` — one row per project.

No tables for secrets, prompts, or model output bodies; logs live on disk, referenced by path.

## 3. Routing and escalation (exact)

1. If `privacy = private`, free workers are ineligible. Dell is free, so Dell never sees private code.
2. Class comes from the issue label, not from the model: `tests|docs|small-fix` → Haiku; `feature|refactor` → Hy4 Flash; `hard` → Opus.
3. Ladder: Haiku → Hy4 Flash → Opus. Escalate on failed verification, timeout, or exit ≠ 0. Never escalate on "the model said it was hard".
4. Dell is eligible only for `privacy = public`, only when the diff cap is ≤ 200 lines, and only when the task has a deterministic check. Global lock: one Dell attempt at a time.
5. Before dispatch, read `quota`. If any window is ≥ 80% used, drop one rung. If ≥ 95%, queue the task.
6. Per-task cost cap = 3× the median cost of that class. Exceeding it aborts the attempt.
7. Max 3 attempts, then `blocked` with a comment on the issue.
8. One task per repo at a time; a repo lock is taken in the same transaction as `claimed`.

## 4. Verification, and how a model cheats it

Checks run from Conyard's copy, outside the worktree, and the model never sees the script paths. Checks: build, test suite, lint, diff-size cap, allowlisted paths, no new dependencies, and a **mutation check** — revert the fix, confirm the new tests fail, re-apply.

Cheats and counters:

- *Rewrites the tests to pass* → assertion-count delta must be > 0 and the mutation check must fail on the reverted code.
- *Deletes or skips tests* → test count must not decrease; `#[ignore]`/`skip` markers are a hard fail.
- *Asserts nothing / hardcodes output* → mutation check catches it; also diff must touch at least one non-test source file for fix tasks.
- *Edits CI or the check config* → allowlist excludes `.github/`, check scripts, and lockfiles.
- *Passes then reverts* → verifier runs on a clean checkout of the pushed head, not the working tree.
- *Claims success in prose* → prose is never evidence; only `checks` rows count.

## 5. Crash recovery

On boot: read `events`, rebuild state; kill any `attempts.pid` still alive; mark tasks in `running`/`verifying` with no live lease as `orphaned` and re-queue with the attempt count preserved. Worktrees are named `conyard/task-<id>` and are never deleted while dirty. Reconcile GitHub by branch `conyard/task-<id>`: if a PR exists but the task is `queued`, adopt it rather than re-dispatch. Dispatch is keyed on `(task, attempt)`, so a restart cannot double-send.

## 6. Five likely failures, and early notice

1. **Verification too weak → false green PRs.** Notice: mutation-check pass rate per class; weekly manual spot-check of two merged PRs.
2. **Cost runaway** (a session ignoring soft rules). Notice: per-attempt cost meter; alert when a task exceeds 2× its class median.
3. **Worker drift** — expired login, changed CLI flags, plan limits. Notice: 15-minute heartbeat probe per worker; first-attempt failure rate per worker.
4. **Repo damage** — dirty state, two tasks colliding. Notice: refuse dispatch when `git status` is dirty; count `aborted` tasks per repo.
5. **Dell stalls** — repeats a denied command until the limit. Notice: wall-clock watchdog at 2× the class median, hard kill; count timeouts separately from failures.

## 7. Out of version 1

Auto-merge; parallel Dell; free models on private code; Opus as default; more than 3 attempts; LLM-as-judge review; non-GitHub task sources; Linux/Windows workers; prompt or output storage; cost forecasting; multi-user auth. Each of these adds surface before the verification loop is trusted, and the trust loop is the whole point.
