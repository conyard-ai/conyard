# Contributing to Conyard

Conyard needs macOS and Rust 1.101.

Pick an existing issue or open one before you start work.

Fork the repository, create a branch from `develop`, and open a pull request to `develop`. Never open a pull request to `master`. Keep one topic per pull request.

Before you ask for review, run these commands:

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

The tests use a fake agent and cost nothing. `scripts/live-test.sh` tries the whole program in a throwaway home. Tests that start a lock belong in a module named `needs_lock`. A bug fix needs a test that fails on the old code.

CI on a pull request from a fork starts after a maintainer approves it. The maintainer reviews and merges pull requests.

Code written with AI is welcome. You must understand it and have tested it yourself.

Contributions are under Apache-2.0. Do not include secrets or personal data.

## Priorities

| Label | Meaning | When |
|---|---|---|
| `P0` | A wrong verdict, a security hole, lost data, or something that blocks everything else | Now, before other work |
| `P1` | Needed before the current milestone is usable | Next |
| `P2` | Planned, blocks nothing | After P1 |
| `P3` | A good idea without a date | Later |

Every issue has exactly one of these. `idea` marks something not decided yet, and `finding` something noticed while working on another task. An epic has the priority of its most urgent open task.
