#!/usr/bin/env bash
set -euo pipefail

run=${1:?usage: retry-unassigned-jobs.sh <run id>}
max_attempts=24
unassigned='was not acquired by Runner of type hosted'

skip() {
  echo "Not retrying run $run: $1"
  exit 0
}

{
  read -r status
  read -r conclusion
  read -r attempt
  read -r workflow
  read -r event
  read -r branch
} < <(gh api "repos/$GH_REPO/actions/runs/$run" \
  --jq '.status, .conclusion // "none", .run_attempt, .workflow_id, .event, .head_branch')

[[ $status == completed && $conclusion == failure ]] || skip "it is $status with conclusion $conclusion."

jobs=$(gh api --paginate "repos/$GH_REPO/actions/runs/$run/jobs?per_page=100" \
  --jq '.jobs[] | select(.conclusion | IN("success", "skipped", "neutral") | not) | .id')
[[ -n $jobs ]] || skip "no job failed."
for job in $jobs; do
  messages=$(gh api "repos/$GH_REPO/check-runs/$job/annotations" --jq '.[].message')
  [[ $messages == *"$unassigned"* ]] || skip "job $job failed for another reason."
done

newest=$(gh api --method GET "repos/$GH_REPO/actions/workflows/$workflow/runs" \
  -f branch="$branch" -f event="$event" -F per_page=1 --jq '.workflow_runs[0].id')
[[ $newest == "$run" ]] || skip "run $newest replaced it."

if [[ $event == pull_request ]]; then
  open=$(gh pr list --head "$branch" --state open --json number --jq length)
  [[ $open -gt 0 ]] || skip "its pull request is closed."
fi

if ((attempt >= max_attempts)); then
  echo "::error::GitHub gave run $run no runner in $attempt attempts. Rerun its failed jobs by hand."
  exit 1
fi

gh run rerun "$run" --failed
echo "Retrying run $run after attempt $attempt."
