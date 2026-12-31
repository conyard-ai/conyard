# Contributing to Conyard

Conyard needs macOS or Linux, and Rust 1.101. On Linux, install `bubblewrap` and the SQLite headers (`libsqlite3-dev` on Debian and Ubuntu). On Windows, use WSL.

Pick an existing issue or open one before you start work.

Fork the repository, create a branch from `develop`, and open a pull request to `develop`. Never open a pull request to `master`. Keep one topic per pull request.

Releases are described in [docs/RELEASING.md](docs/RELEASING.md).

Before you ask for review, run the checks that CI runs:

```sh
bash scripts/check.sh
```

If a lock cannot start on your machine, add `--quick` to skip the tests that need one:

```sh
bash scripts/check.sh --quick
```

The scripts of the board are parsed with [Node.js](https://nodejs.org) when it is installed; `scripts/check-js.sh` does only that. On GitHub it always runs.

The tests use a fake agent and cost nothing. `scripts/live-test.sh` tries the whole program in a throwaway home. Tests that start a lock belong in a module named `needs_lock`. A bug fix needs a test that fails on the old code.

CI runs on Linux. The same tests run on a Mac after a merge, because GitHub's Macs can be busy for long. If you change `crates/engine/src/locks/macos.rs` or a `.sb` file, run the tests on a Mac first.

CI on a pull request from a fork starts after a maintainer approves it. The maintainer reviews and merges pull requests.

Code written with AI is welcome. You must understand it and have tested it yourself.

Contributions are under Apache-2.0. Do not include secrets or personal data.

## Reviews

Every pull request gets an assignee, and the labels and milestone of the issue it closes, so link the issue with `Closes #12`.

With the label `ai-review`, a maintainer's own model reads the change and comments. It can be wrong, and it never approves: a person does. You can ask your own model before you open a pull request, or for one that is open, without posting anything:

```sh
conyard review 12 --dry-run
```

You need no access to anyone else's machine or model for any of this.

## Findings

Record a finding as an issue first, before you start work.
Solve each issue in its own task, with its own check, in order of priority.
Only something that blocks everybody may be fixed at once, and it still gets its issue.

## Changelog

A change needs a line in [CHANGELOG.md](CHANGELOG.md) when a user of Conyard can notice it: a new command or option, a result that differs, a fault fixed, or a guard made stronger. Parts that exist in the code but cannot be used yet get no line.

No line is needed for tests, for refactoring that keeps the behaviour, and for the project's own workflows, such as CI, scripts and release steps.

Write one sentence from the view of the user, never from the view of the code. Name what the user gets or is spared, not the files that changed. Put the line under `## [Unreleased]` in the fitting group: `Added`, `Changed`, `Fixed` or `Security`, in the pull request that makes the change. Give the number of the issue or pull request as a link, `([#123])`, with its address at the bottom of CHANGELOG.md where the other links are.

Good, a line under Added:

```md
- `conyard list --open` leaves out finished tasks. ([#153])
```

Bad: it talks about the code, and describes work that needs no line at all:

```md
- Refactored the queue module and added tests for `apply`. ([#123])
```

## The right size

One task changes one behaviour, that one sentence can describe. It touches one to three files with their tests, about 100 to 200 lines, and has at most five things to prove. In our runs, changes over 400 lines were never accepted, and smaller ones failed mostly because their task left something out.

Split larger work into tasks that build on each other. Name every file, and say which existing test may change.

## Priorities

| Label | Meaning | When |
|---|---|---|
| `P0` | A wrong verdict, a security hole, lost data, or something that blocks everything else | Now, before other work |
| `P1` | Needed before the current version keeps its promise | Next |
| `P2` | Planned, blocks nothing | After P1 |
| `P3` | A good idea without a date | Later |

Every issue has exactly one of these. `idea` marks something not decided yet, and `finding` something noticed while working on another task. An epic has the priority of its most urgent open task.

## Labels

| Label | Meaning |
|---|---|
| `area:*` | The part of the project, for example `area:queue`. There are: `benchmark`, `design`, `github`, `knowledge`, `locks`, `mcp`, `onboarding`, `project`, `queue`, `release`, `router`, `verifier`, `workers`. |
| `size:S` | Small work: a few files, one pull request. |
| `size:M` | Bigger work that still fits in one pull request. |
| `epic` | A group of issues that together deliver one larger piece of work. |
| `idea` | Something not decided yet. |
| `finding` | Something noticed while working on another task. |
| `bug` | The program does something wrong. |
| `enhancement` | Work that improves something that already works. |
| `good first issue` | An issue that needs little context and is safe to start with. |
| `ai-review` | A maintainer's own model reads the change and comments. It never approves. |

To sort a new issue:

1. Pick exactly one priority label.
2. Pick one `area:` label and one milestone. The versions `0.1` and `0.2` are milestones too: an issue goes there only when the promise of that version fails without it, and the owner agrees. Everything else gets one of `M2` to `M11`, by its part of Conyard. The promises and `M2` to `M6` are in [section 13 of the plan](docs/PLAN.md#13-versions-and-milestones), `M7` to `M11` on the [milestones page](https://github.com/conyard-ai/conyard/milestones).
3. If the work needs more than one pull request, split it into issues first.
