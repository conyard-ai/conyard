#!/bin/bash
# Makes a pull request easy to find: an assignee, and the area, priority and milestone of the
# issues it closes. Reads only numbers and labels, never the text of the pull request.
#
#   GH_REPO=owner/name ASSIGNEE=login scripts/label-pr.sh NUMBER
set -euo pipefail
number=${1:?Usage: scripts/label-pr.sh NUMBER}
case $number in *[!0-9]*) echo "not a number: $number" >&2; exit 2 ;; esac

change=()
[ -n "${ASSIGNEE:-}" ] && change+=(--add-assignee "$ASSIGNEE")

labels="" milestone=""
for issue in $(gh pr view "$number" --json closingIssuesReferences -q '.closingIssuesReferences[].number'); do
    labels+=$(gh issue view "$issue" --json labels -q '.labels[].name')$'\n'
    [ -n "$milestone" ] || milestone=$(gh issue view "$issue" --json milestone -q '.milestone.title // ""')
done
while read -r label; do
    [ -n "$label" ] && change+=(--add-label "$label")
done < <(grep '^area:' <<< "$labels" | sort -u)
# Only the most urgent priority counts.
priority=$(grep -E '^P[0-3]$' <<< "$labels" | sort | head -1 || true)
[ -n "$priority" ] && change+=(--add-label "$priority")
[ -n "$milestone" ] && change+=(--milestone "$milestone")
# Asks for a review by a local model, only for branches of this repository.
[ "${AI_REVIEW:-}" = true ] && change+=(--add-label ai-review)

if [ ${#change[@]} -gt 0 ]; then
    gh pr edit "$number" "${change[@]}"
fi
