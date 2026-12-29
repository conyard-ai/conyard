# Working on Conyard

- Read docs/PLAN.md before changing code. If the code must differ from it, update the plan in the same change and say why.
- The agent proposes, Conyard decides: never let model text change a task's state.
- Only the `queue` module writes task state.
- Tests use the fake agent. Real models run only in `conyard doctor` and the benchmark.
- Before saying a change is done: `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`.
- Work on a branch from `develop` and open a pull request to `develop`. Only the user merges.
- `master` holds releases. A release is a pull request from `develop` to `master`, merged with a merge commit and tagged `vX.Y.Z`.
- An urgent fix starts from `master` as `hotfix/<name>`, goes to `master`, and is then merged into `develop` too.
- Never push straight to `develop` or `master`, never force-push them and never delete them. GitHub enforces reviews and CI for everyone but the owner. An agent uses the owner's login, so it must keep to these rules itself.
- This repository is public, and so are its issues, pull requests, comments and reviews. Never add personal data, home paths, network addresses, or names and code of the owner's other projects.
- Never name anyone's machines, hardware, servers, subscriptions or models. Write "local machine", "local model", "hosted model", "small" or "strong". Measurements of a private setup stay private; publish only what they mean for the project.
- Every idea, bug and finding becomes an issue right away, also when it is not fixed now. Give it one priority label, an `area:` label and a milestone.
- Work in this order: P0, then P1, then P2, then P3. Inside one priority, take issues that block others first.
- A finding is recorded first and solved in its own task, not on the side. Only something that blocks everybody may be fixed at once, and it still gets its issue.
- Keep tasks atomic: one behaviour, one to three files with its tests, about 100 to 200 changed lines, at most five things to prove. Split larger work before an agent starts, and name every file and every existing test that may change.
- Never fix a setting in the code. What another user could want differently, such as an address, a provider, a model, a port, a limit or a pause, belongs in the local settings file, with its default in one place. Limits that protect the user stay in the code.
