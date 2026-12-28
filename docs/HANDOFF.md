# Handoff to the main Conyard session

This session owns Conyard. The other session covers only the user's local setup and Claude usage.

## State, 2026-12-28
- The repository is public since 2026-12-28, with cleaned history. Earlier pull requests are in the private `conyard-private`.
- Branches: work goes to `develop` (the default branch), releases go from `develop` to `master`. See AGENTS.md.
- M0 and M1 are built. `conyard run` does one task with Hy4 Flash and proves the result. M2 is next: issues 10, 11, 12, 16, 19 and 20.
- Routine work on Conyard goes to Hy4 Flash through OpenCode Go; Claude designs and checks.
- Conyard cannot check itself yet: its own tests start locks, and macOS does not allow a lock inside a lock. Solve this before M6.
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
- Approved models: Claude, Haiku, Hy4 Flash (`opencode-go/hy4-flash`), the Dell's Qwen4. **Ask before any other model**, even one included in the subscription, and never swap one in when an approved model fails. Build this into the router: an unapproved model cannot run.
- The user watches Claude usage closely. Read PLAN.md once, open other files only when needed, no research rounds or extra reviews unless asked, one milestone per session.
- Only the user merges pull requests.
