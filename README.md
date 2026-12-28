# Conyard

Takes a coding task, gives it to the cheapest model likely to finish it, proves the result with its own checks, and opens a pull request for review.

Status: planning is done, building starts at M0.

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
