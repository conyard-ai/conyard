# Conyard

Takes a coding task, gives it to the cheapest model likely to finish it, proves the result with its own checks, and opens a pull request for review.

Status: M1 is built: one task, Hy4 Flash, checked in a locked copy. M2 (queue and more workers) is next.

- [docs/PLAN.md](docs/PLAN.md): design, rules and milestones. Read this first.
- [docs/brief.md](docs/brief.md): goals, machines and measurements.
- [docs/evidence](docs/evidence): independent designs, reviews and the two tested lock profiles.

Tasks are GitHub issues, grouped by milestone.

## Self-test

```sh
cargo run -- doctor            # tools, locks and one tiny call per approved worker
cargo run -- doctor --offline  # the same without model calls
```

The approved workers are listed in `~/.conyard/settings.toml`, created on the first run. A model that is not listed cannot run. A stopped Dell shows as `skip`, not as a failure.

## Run a task

Start inside the project folder. See `docs/task.example.toml` for the task file.

```sh
conyard init
git add .conyard/ && git commit -m "Add Conyard checks"
conyard enable
conyard run task.toml --project PATH
```

`conyard init` writes `.conyard/project.toml` with the checks. Commit `.conyard/` on the main branch so Conyard can read it. `conyard enable` shows the checks and asks you to approve them.

Exit code 0 means the result is verified. Exit code 1 means it needs you. Exit code 2 means Conyard could not run.

The patch and logs are in `~/.conyard/runs`. Nothing is applied to the project automatically.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Report security problems privately, see [SECURITY.md](SECURITY.md). Licensed under [Apache-2.0](LICENSE).
