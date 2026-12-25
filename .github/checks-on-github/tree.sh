#!/bin/bash
# Usage: tree.sh COMMIT MAIN NAME. Merges MAIN into the checked out COMMIT and
# starts the report of this job.
set -euo pipefail
commit="$1" main="$2" name="$3"
test "$(git rev-parse HEAD)" = "$commit"
git fetch --quiet origin "$main"
{
  echo "## $name"
  echo
  echo "- Commit: \`$commit\`"
  echo "- Merged with main: \`$main\`"
  echo
} | tee -a "$GITHUB_STEP_SUMMARY"
if ! git -c user.name=checks -c user.email=checks@localhost \
  merge --quiet --no-edit "$main"; then
  echo "**Nothing ran: the commit conflicts with main.**" >> "$GITHUB_STEP_SUMMARY"
  echo "::error::$name conflicts with main $main"
  exit 1
fi
