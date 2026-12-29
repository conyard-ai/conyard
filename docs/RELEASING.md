# Releasing Conyard

`master` holds releases. Only the owner opens the release pull request, and only a person merges it. Never push straight to `develop` or `master`, force-push, or delete them ([AGENTS.md](../AGENTS.md), [GOVERNANCE.md](../GOVERNANCE.md)).

## Version numbers

Semantic Versioning (`X.Y.Z`): incompatible change, new feature, fix. Before `1.0`, use `0.Y.Z`, where `Y` may carry breaking changes. The tag is `vX.Y.Z`. The version lives in one place: `[workspace.package] version` in `Cargo.toml`, inherited by all four crates through `version.workspace = true` and printed by `conyard --version`.

## Before a release

- `develop` is up to date; its CI (Linux) and the macOS checks after the last merge are green.
- `bash scripts/check.sh` passes locally (format, clippy, all tests, live test).
- No open `P0` issues; the milestone's work is done.
- `CHANGELOG.md` lists every user-visible change under `[Unreleased]`, with issue links, no secrets or personal data.

## Steps in order

1. `git checkout develop && git pull`
2. Set `version = "X.Y.Z"` in `[workspace.package]` of `Cargo.toml` and move `[Unreleased]` to `X.Y.Z` (see below), then:
```sh
bash scripts/check.sh
target/debug/conyard --version
```
3. Commit on a branch from `develop`, open a pull request to `develop`, and let a person review and merge it:
```sh
git switch -c prepare-vX.Y.Z
git add Cargo.toml CHANGELOG.md && git commit -m "Release vX.Y.Z"
git push -u origin prepare-vX.Y.Z
```
4. Open the release pull request from `develop` to `master` (CI allows only `develop` and `hotfix/*` into `master`):
```sh
git checkout develop && git pull
gh pr create --base master --head develop --title "Release vX.Y.Z"
```
5. A person (the owner) checks green CI and merges with **Create a merge commit**, never squash or rebase (`git checkout master && git pull && git merge --no-ff develop && git push origin master` does the same).
6. Tag the merge commit on `master`, then publish the GitHub release for that tag using this version's changelog section as notes:
```sh
git tag -a vX.Y.Z -m "vX.Y.Z"
git push origin vX.Y.Z
```

## Unreleased becomes the version

Rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD` (merge day), add a fresh empty `## [Unreleased]` above it, and update the links at the bottom of `CHANGELOG.md`:

```md
[Unreleased]: https://github.com/conyard-ai/conyard/compare/vX.Y.Z...develop
[X.Y.Z]: https://github.com/conyard-ai/conyard/releases/tag/vX.Y.Z
```

Keep the existing issue links; for the first release `[X.Y.Z]` can point to `https://github.com/conyard-ai/conyard/commits/vX.Y.Z`.

## Taking back a bad release

Never delete or force-push `develop` or `master`. If `vX.Y.Z` points at the wrong commit and nobody has used it, the owner may delete the tag (`git tag -d vX.Y.Z`, `git push --delete origin vX.Y.Z`) and tag the right commit. Otherwise leave history alone and ship a fix:

1. `git checkout master && git pull && git switch -c hotfix/<name>`
2. Back out the bad merge with `git revert -m 1 <merge-commit>` (or fix it), then run `bash scripts/check.sh`.
3. Set version `X.Y.(Z+1)`, move the new notes from `[Unreleased]` under `X.Y.(Z+1)`, and commit.
4. Open a pull request to `master`; a person merges it with a merge commit and tags `vX.Y.(Z+1)` as in steps 5–6.
5. Open a pull request from the hotfix branch to `develop` so the fix is in the next release.
