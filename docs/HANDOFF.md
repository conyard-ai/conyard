# Handoff to the main Conyard session

This session owns Conyard. The other session covers only the user's local setup and Claude usage.

## State, 2026-12-28
- PLAN.md is written and reviewed. 14 GitHub issues cover M0 to M3. No code yet.
- PLAN.md does **not** yet contain the project folder idea below. Add it before building M0.

## New direction from the user
Conyard should be smart and autonomous. Every project gets its own folder, `.conyard/`, holding its data, context, map, config, tuning and working strategy, so any agent that starts work there has what it needs.

Proposed layout (the user has seen this, not yet confirmed it):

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

## Ask the user first (not answered yet)
1. Autonomy: suggested that Conyard finds work itself but starts only what the user approves; small safe tasks alone later.
2. Budget: suggested at most half of the OpenCode and Claude limits, then pause and ask.
3. Git: suggested saving `.conyard/` in each project's git, except `local/`.

## Budget rules, firm
- Approved models: Claude, Haiku, Hy4 Flash (`opencode-go/hy4-flash`), the Dell's Qwen4. **Ask before any other model**, even one included in the subscription, and never swap one in when an approved model fails. Build this into the router: an unapproved model cannot run.
- The user watches Claude usage closely. Read PLAN.md once, open other files only when needed, no research rounds or extra reviews unless asked, one milestone per session.
- Only the user merges pull requests.
