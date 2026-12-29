#!/bin/bash
# Runs label-pr.sh for every open pull request that has no assignee yet.
# Only branches of this repository get a model's review by themselves.
#
#   GH_REPO=owner/name ASSIGNEE=login scripts/label-new-prs.sh
set -euo pipefail
cd "$(dirname "$0")"
gh pr list --limit 50 --json number,assignees,isCrossRepository \
    -q '.[] | select(.assignees | length == 0) | "\(.number) \(.isCrossRepository | not)"' |
    while read -r number own; do
        AI_REVIEW=$own ./label-pr.sh "$number" < /dev/null
    done
