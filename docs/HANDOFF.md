# Handoff to the main Conyard session

This session owns Conyard. The other session covers only the user's local setup and Claude usage.

## State, 2026-12-28
- The repository is `conyard-ai/conyard`, public since 2026-12-28, with cleaned history. Earlier pull requests are in the private `conyard-private`.
- Branches: work goes to `develop` (the default branch), releases go from `develop` to `master`. See AGENTS.md.
- `conyard` works through a queue, survives crashes, runs on macOS and Linux, checks itself, and goes from an issue to a pull request. Next: the open P1 issues of M2.
- The agent lock is an allowlist on macOS, and each attempt gets one lent login (`crates/engine/src/login.rs`). Next P1 issues: 32, 33, 45, 46, 85.
- UI: docs/UI.md is the design. Build its steps 1 to 3 from the P1 and P2 issues of M5, one story per pull request, with the hosted model through Conyard.
- The local model does small tasks but not reviews yet (#114). Use `--worker WORKER` for reviews.
- Work order and priorities are in CONTRIBUTING.md. Every finding becomes an issue.
- Routine work on Conyard goes through Conyard itself, with the hosted model or the local model. Claude designs, reviews and does the protected files.
- CI needs only Linux. A Mac is used after merges.
- PLAN.md now contains the project folder (section 5), local-first routing (section 6) and the user's answers below. PLAN.md wins where this file differs.

## New direction from the user
Conyard should be smart and autonomous. Every project gets its own folder, `.conyard/`, holding its data, context, map, config, tuning and working strategy, so any agent that starts work there has what it needs.

First proposed layout; the current one is in PLAN.md section 5:

| Part | Holds |
|---|---|
| `project.toml` | Checks, privacy, approved models, budget. Replaces `conyard.toml` |
| `map.md` | Structure and where to find things |
| `strategy.md` | How to work here, rules, priorities |
| `knowledge/` | Findings, decisions, past mistakes, each tied to the files it rests on |
| `playbooks/` | Steps for repeated jobs |
| `local/` | Tuning and results per model, not in git |

- `conyard init`: detect languages and tests without AI, then one approved cheap model writes the map.
- Each task gets a small package of the relevant parts, never the whole folder.
- After a task, save what was learned. Mark knowledge stale when its files change.
- Agents may only suggest changes to `.conyard/`. The user or Conyard's own checks approve them.
- It would replace the workbench notes; the context center would index every project's folder.

## Answers from the user, 2026-12-28
1. Autonomy: Conyard finds work but starts only what the user approves. Later it works from a board, like Jira, in priority order.
2. Budget: use as little as possible. Main and heavy work runs locally, then OpenCode until 50 to 60% of the current session, then Claude, used wisely with the best fit model per task.
3. Git: generic and autonomous. The folder travels with its project, so an imported project brings it along.

## Budget rules, firm
- Approved models: Claude, the small hosted model, the hosted model (the hosted model), the local model. **Ask before any other model**, even one included in the subscription, and never swap one in when an approved model fails. Build this into the router: an unapproved model cannot run.
- The user watches Claude usage closely. Read PLAN.md once, open other files only when needed, no research rounds or extra reviews unless asked, one milestone per session.
- Only the user merges pull requests.
