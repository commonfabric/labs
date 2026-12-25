#!/bin/bash
# Usage: tree.sh MAIN PULL... Merges the commit MAIN and the head of each
# further PULL into the checked out head of the first PULL, and starts the
# report of this job.
set -euo pipefail
main="$1" first="$2"
shift 2
report() { tee -a "$GITHUB_STEP_SUMMARY"; }

# Merges the commit $1, which the report calls $2.
merge() {
  if ! git -c user.name=checks -c user.email=checks@localhost \
    merge --quiet --no-edit "$1"; then
    {
      echo "**Nothing ran: $2 conflicts.**"
      echo
      git diff --name-only --diff-filter=U | sed 's/^/- /'
    } | report
    echo "::error::$2 conflicts"
    exit 1
  fi
}

{
  echo "## #$first${*:+ with $*}"
  echo
  echo "- #$first: \`$(git rev-parse HEAD)\`"
} | report
git fetch --quiet origin "$main"
echo "- Main: \`$main\`" | report
merge "$main" "main"
for pull in "$@"; do
  git fetch --quiet origin "refs/pull/$pull/head"
  head=$(git rev-parse FETCH_HEAD)
  echo "- #$pull: \`$head\`" | report
  merge "$head" "#$pull"
done
echo | report
