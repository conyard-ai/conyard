# Contributing to Conyard

Conyard needs macOS or Linux, and Rust 1.101. On Linux, install `bubblewrap` and the SQLite headers (`libsqlite3-dev` on Debian and Ubuntu). On Windows, use WSL.

Pick an existing issue or open one before you start work.

Fork the repository, create a branch from `develop`, and open a pull request to `develop`. Never open a pull request to `master`. Keep one topic per pull request.

Before you ask for review, run the checks that CI runs:

```sh
bash scripts/check.sh
```

If a lock cannot start on your machine, add `--quick` to skip the tests that need one:

```sh
bash scripts/check.sh --quick
```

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

## Priorities

| Label | Meaning | When |
|---|---|---|
| `P0` | A wrong verdict, a security hole, lost data, or something that blocks everything else | Now, before other work |
| `P1` | Needed before the current milestone is usable | Next |
| `P2` | Planned, blocks nothing | After P1 |
| `P3` | A good idea without a date | Later |

Every issue has exactly one of these. `idea` marks something not decided yet, and `finding` something noticed while working on another task. An epic has the priority of its most urgent open task.
