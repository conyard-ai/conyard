# Conyard brief

One self-hosted Rust service that takes coding tasks, sends each to the cheapest model that can do it, verifies the result itself, and shows everything live.

## User and machines
- One developer with several projects: Python app for a Jetson, Rust and Android work, web apps.
- Mac M1, 16 GB: holds the repos and the Claude and OpenCode logins. Conyard runs here first.
- Dell laptop server, Linux, 15 GB RAM, RTX 3050 6 GB: runs one local model at a time through OpenCode; also does Android builds.

## Workers
- Claude Code CLI (Opus for hard work, Haiku for cheap work), on the user's own subscription.
- OpenCode CLI with a $10 a month plan: Hy4 Flash and others, with limits per 5 hours, week and month. Free models: public code only.
- Dell Qwen4 35B: free but slow, 1.5 to 9 minutes a task, one task at a time.

## Measured, one run each
- Write tests for an 83-line class: Haiku 13 s, Hy4 Flash 70 s, Dell 229 s; all caught 4 of 4 planted mistakes.
- Fix a planted bug: Hy4 Flash 22 s, Dell 95 s; both exact.
- Dell failures: called a healthy file corrupted; repeated a denied command until the time limit.
- A Claude session ignored a soft "use cheap agents" rule and spent $0.84; with a firm rule, $0.58.

## Decided
- Own small Rust core that launches the existing agent CLIs. Not a fork, not a new coding agent.
- Mac first. The service opens pull requests; only the user merges.
- Private code may go to paid models, never to free ones.
- The user keeps using a stable copy while Conyard develops itself in a dev copy.

## Wanted
Modern, light, fast, easy to change, live dashboard, GitHub issues as the task list, low token cost, results that can be trusted.
