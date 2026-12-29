#!/usr/bin/env bash
# Re-runs the jobs of run $RUN_ID in $REPO that no hosted runner picked up
# (sc-396; see .github/workflows/ci-retry.yml). DRY_RUN=1 only prints them.
set -euo pipefail
: "${REPO:?}" "${RUN_ID:?}"

IFS=$'\t' read -r workflow branch event < <(gh api "repos/$REPO/actions/runs/$RUN_ID" \
  -q '"\(.workflow_id)\t\(.head_branch)\t\(.event)"')
# A newer run of the same workflow on the branch supersedes this one.
newest=$(gh api "repos/$REPO/actions/workflows/$workflow/runs?branch=$branch&event=$event&per_page=1" -q '.workflow_runs[0].id')
if [ "$newest" != "$RUN_ID" ]; then
  echo "run $RUN_ID is superseded by $newest; nothing to do"
  exit 0
fi

# Cancelled with no steps: never started. Then the annotation says why.
unstarted=$(gh api "repos/$REPO/actions/runs/$RUN_ID/jobs?filter=latest&per_page=100" \
  -q '.jobs[] | select(.conclusion == "cancelled" and (.steps | length) == 0) | "\(.id)\t\(.name)"')
found=0
while IFS=$'\t' read -r id name; do
  [ -n "$id" ] || continue
  if gh api "repos/$REPO/check-runs/$id/annotations" -q '.[].message' |
    grep -q 'was not acquired by Runner'; then
    found=1
    echo "no runner picked up \"$name\" (job $id)"
    if [ "${DRY_RUN:-}" = 1 ]; then
      continue
    fi
    # One job per attempt: a run takes one re-run at a time. Its next
    # completion brings this workflow back for any other.
    gh api -X POST "repos/$REPO/actions/jobs/$id/rerun" >/dev/null
    echo "re-running it"
    exit 0
  fi
done <<<"$unstarted"
[ "$found" = 1 ] || echo "no unstarted jobs in run $RUN_ID"
