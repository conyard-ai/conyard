# How Conyard is run

Small on purpose, and made to grow.

| Role | Can | How you get there |
|---|---|---|
| Contributor | Open issues and pull requests | Open one |
| Reviewer | Is asked to review an area they know | Several good pull requests in that area |
| Maintainer | Review, approve and merge, sort issues | Invited after steady, careful work |
| Owner | Releases, settings, roles, final decisions | @masteroi |

## How a change gets in

1. An issue says what and why. Small fixes can skip this.
2. A pull request goes to `develop`, with green CI and one approval.
3. Changes to the locks, the verifier, the router or CI need the owner's approval, because everything else depends on them.
4. A release is a pull request from `develop` to `master`, made by the owner.

## Decisions

Decisions are made in the open, on issues, with reasons. If people disagree, the area's maintainer decides, then the owner. A change of direction also updates [docs/PLAN.md](docs/PLAN.md).

## As we grow

The repository belongs to the GitHub organization [conyard-ai](https://github.com/conyard-ai), so roles go to teams and not to one person's account. Until the first maintainer joins, the owner does the maintainer work.
