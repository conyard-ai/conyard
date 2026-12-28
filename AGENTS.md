# Working on Conyard

- Read docs/PLAN.md before changing code. If the code must differ from it, update the plan in the same change and say why.
- The agent proposes, Conyard decides: never let model text change a task's state.
- Only the `queue` module writes task state.
- Tests use the fake agent. Real models run only in `conyard doctor` and the benchmark.
- Before saying a change is done: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`.
- Work on a branch and open a pull request. Only the user merges.
