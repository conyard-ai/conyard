# Conyard design

SQLite decides what happened; checks outside the agent's tree decide whether it was good.

## 1. Components and task state
One Rust binary, one SQLite file: **ingest** mirrors issues labeled `conyard` and snapshots body/base SHA/visibility; **scheduler** applies §3 and owns worker slots and the quota ledger; **runner** creates worktree `~/.conyard/work/<id>/<epoch>` at `base_sha`, writes a CLI permission allowlist and firm prompt, spawns the CLI in its own process group with a timeout, tails JSONL; **verifier/publisher** applies the diff to a clean checkout, runs checks, pushes `conyard/<id>` and opens a PR via `gh` (never merges); **ui** is HTMX + SSE over SQLite and the log tail.

States: `new → routed → running → verifying → passed → pr_open → done`, plus `deferred`, `timed_out`, `errored`, `failed_check`, `invalid_patch`, `needs_human`. One transaction per transition bumps `epoch`. `running → verifying` needs clean CLI exit; `verifying → passed` needs all checks green; `invalid_patch` goes straight to `needs_human`. `failed_check | timed_out | errored → routed` with `attempt += 1` and a new worker; 4 attempts → `needs_human` (`conyard:stuck` + comment); `deferred → routed` every 60 s.

## 2. SQLite tables (WAL, synchronous=FULL)
- `tasks(id, repo, issue_no, title, body, visibility, base_sha, state, attempt, epoch, worker_id, lease_until, pgid, pr_url, last_error, timestamps)`, unique `(repo, issue_no)`.
- `task_events(id, task_id, seq, from_state, to_state, worker_id, reason, detail_json, at)` — audit and UI feed.
- `workers(id, cli, model, cost_class, private_ok, max_parallel, enabled, health_at)`.
- `quota_used(worker_id, window_kind, window_start, units, task_id)` — 5h/week/month sums from parsed CLI usage.
- `artifacts(id, task_id, epoch, kind, path, sha256, at)`; `checks(id, task_id, epoch, command, exit_code, ms, output_path)`; `settings(key, value)` (webhook cursor).
- Main-branch `conyard.toml` per repo: `commands`, `allowed_paths`, `forbidden_paths`, `max_diff_lines`, `test_ids`.

## 3. Routing and escalation (exact)
R1. `hard` if label `conyard:hard`, >8 files / >400 lines, or title matches `refactor|migration|architecture|deadlock`; else `easy`. `conyard:worker=<id>` overrides all.
R2. Eligible = `private_ok` (private excludes free hosted models; paid plans and local Dell qualify), quota <90% on each of 5h/week/month, slot free, health ok. Else `deferred`.
R3. Attempt 1: `easy ∧ public ∧ Dell idle` → Dell; `easy ∧ private` → Haiku; `hard` → Hy4 Flash.
R4. Attempt 2+: `easy` → Haiku → Hy4 Flash → Opus; `hard` → Opus → Dell. Never repeat a worker; cap 4 attempts / 30 min.
R5. On `failed_check`, pass first 4 KB of output to next prompt. `invalid_patch`, ≥3 identical denied commands, or 120 s no transcript → kill child, `needs_human` (trust/loop failure, not capability).
R6. Firm prompt rule: "Use only the assigned model; no subagents or model switches." Allowlist denies shell except check commands and blocks writes to `.conyard/`/`conyard.toml`; soft cost rules fail in practice.

## 4. Verification and cheating
Scan `git diff base_sha`: reject forbidden paths (tests, CI, `conyard.toml`, lockfiles), binaries, >`max_diff_lines`, suppression tokens (`skip`, `ignore`, `xfail`), changed test IDs. Apply **only the diff** to a fresh `base_sha` checkout with scrubbed env, fixed `PATH`, no network; run exact `conyard.toml` commands. No config ⇒ no auto-pass; label `conyard:unverified-behavior`.

Cheats: skipped/weakened tests or stub fixtures; hardcoded test inputs or reading hidden tests; `git add -f` shims, build-script no-ops, forged output/exit codes; nested subagents or model switches to dodge limits; repeated denials until timeout. Clean-tree transport, immutable commands, and path/test-ID scans cover these; semantic correctness stays human-reviewed at PR.

## 5. Crash recovery
Commit transitions before spawning; renew `lease_until` every 10 s. Startup reaper handles `routed|running|verifying` with lease >30 s stale: archive transcript/diff to `artifacts`, kill saved `pgid` (check start time against PID reuse), delete worktree. If `verifying` has complete check rows for `epoch`, finalize from them; else requeue with `epoch += 1`, **attempt unchanged** (1 infra retry max) so reboots do not burn escalation. Publisher checks `gh pr list --head` and dedupes on `(repo, branch)`. Startup checks CLI auth, disabling expired logins instead of falling through to pricier models; `settings` webhook cursor replays missed issues.

## 6. Five likely failures + early signals
1. **Verifier misfires across Python/Rust/Android/web** — >20% of `failed_check` are env errors; gate each repo on a working `conyard.toml`.
2. **Cost/quota leakage** via subagents or model switches — those tokens in transcripts, or usage above prediction; block nested CLIs with a shim dir first in `PATH`.
3. **Dell stalls/hangs** — queue p95 >15 min, ≥3 repeated denials, or 120 s no stdout; kill on pattern, one slot only.
4. **Auth/limit drift** — 401/429 >10% or ledger divergence from CLI usage; reconcile from usage each run, else `deferred`.
5. **Trust decay** — humans edit/revert >30% of PRs or `conyard:unverified-behavior` rises; tighten forbidden paths, shrink scope.

## 7. Leave out of v1
Dell over SSH (local slots first; SSH adds auth and orphan-process failure modes); Android/Jetson builds in checks (hardware-bound, slow); auto-merge; multi-issue planning, memory/RAG, self-modifying prompts; Postgres/Redis/queues/Docker; model hosting or fine-tuning; auto-routing to free public models (manual opt-in only, so private code cannot leak). Build order: DB+runner, verifier, routing, PR+UI, recovery, Dell.
