# Map

## The way of a task through the engine
`intake` reads the contract, `queue` stores the task, `work` claims it, `run` makes one attempt, `runner` starts the agent, `verify` proves the result, `publish` opens the pull request.

## Files of the engine
- `queue.rs`: all states and events, the only place that writes them. Everything else calls its functions.
- `work.rs`: the loop of a worker, and add, retry and cancel. `work/recovery.rs`: the lease of a running attempt, and recovery after a crash or a sleep. `work/view.rs`: what list and show print.
- `run.rs`: one attempt: baseline, first message, turns, `result.json`. `package.rs` picks these notes.
- `runner.rs`: starts the agent program and reads its event lines (`Progress`). `usage.rs` and `meter.rs` count tokens from the same lines.
- `verify.rs`, `check.rs`: proof and checks. `grades.rs`: the report card. `breaks.rs`: small breaks from a patch.
- `overview.rs`: data for all cards. `story.rs`: data for one task. `waits.rs`: why a task waits. `reasons.rs`: why tasks stopped, `reasons/step_ins.rs`: who stepped in.
- `agent.rs`, `agent/`: the agents. Conyard's own one is `own.rs` (loop), `talk.rs` (requests), `desk.rs` (its locked tools process) and one file for each tool; `place.rs` decides which file a tool may open. `claude.rs` starts Claude Code, with `claude_log.rs` (its event lines), `claude_lock.rs` and `check_mcp.rs` (the check as a tool). Plan: `docs/HARNESS.md`.
- `limits.rs`: switch, end and budget of a worker. `refusal.rs`: what a provider's error means.
- `publish.rs`: issues in, pull requests out, `sync`. `review.rs`: a model reads a pull request. `sources.rs`: boards.
- `lock.rs`, `locks/`, `login.rs`, `secrets.rs`, `keystore.rs`, `workspace.rs`, `process.rs`, `settings.rs`: safety.
- Protected, so a task cannot change them: the safety files above, `check.rs`, `verify.rs`, `review.rs`, `direct.rs`, `project.rs`, `keycmd.rs`, `setup.rs`, every `Cargo.toml` and the rule files. The full list is in `.conyard/project.toml`.

## Pages: web
- `view/*.rs`: pure functions that turn data into view models. No files, no clock.
- `templates/` and `templates/parts/`: the HTML. A part has its own template. Look in `assets/` for its style and in `tests/` for a `ui_*.rs` that covers it; not every part has files of its own.
- `assets/tokens.css`: all colours and sizes. Use them, never a colour of your own.
- `server.rs`, `server/`: routes, login, live updates. Protected.
- A change of a visible text usually changes its `ui_*.rs` test too.

## Commands: cli
- `main.rs`: arguments, one call for each command. `usage.rs`, `worker.rs`, `up.rs`: the larger ones.
- `tests/run.rs`: whole runs with a made-up agent. `tests/commands.rs` compares `docs/COMMANDS.md` with the help text, so a new command changes both. Options are not compared, but describe them there too.

## Terminal board: tui
`app.rs` handles keys, `view.rs` draws. It shows data and decides nothing.
