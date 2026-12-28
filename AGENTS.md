# Working on Conyard

- Read docs/PLAN.md before changing code. If the code must differ from it, update the plan in the same change and say why.
- The agent proposes, Conyard decides: never let model text change a task's state.
- Only the `queue` module writes task state.
- Tests use the fake agent. Real models run only in `conyard doctor` and the benchmark.
- Before saying a change is done: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`.
- Work on a branch from `develop` and open a pull request to `develop`. Only the user merges.
- `master` holds releases. A release is a pull request from `develop` to `master`, merged with a merge commit and tagged `vX.Y.Z`.
- An urgent fix starts from `master` as `hotfix/<name>`, goes to `master`, and is then merged into `develop` too.
- Never push straight to `develop` or `master`, never force-push them and never delete them. GitHub does not enforce this on the current plan.
