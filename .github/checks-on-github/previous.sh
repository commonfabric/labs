#!/bin/bash
# Usage: previous.sh CF COMMIT... Lets CF go on with a deployment of each
# published COMMIT, and that one with what CF left. Runs in the folder that has
# the check; the check writes its own report.
set -uo pipefail
cf="$1"
shift
failed=0
for commit in "$@"; do
  echo "## Going on with a deployment of $commit" >> "$GITHUB_STEP_SUMMARY"
  deno task -q open-previous-deployment --previous "$commit" --next "$cf"
  code=$?
  case $code in
    0) result="Everything works" ;;
    1) result="**Something no longer works**" ;;
    *) result="**The check could not run or is not complete**" ;;
  esac
  printf '\n%s, with `%s` as the previous cf (exit code %s).\n\n' \
    "$result" "$commit" "$code" >> "$GITHUB_STEP_SUMMARY"
  [ $code = 0 ] || failed=1
done
# The log can be read from a command line, and the summary cannot.
cat "$GITHUB_STEP_SUMMARY"
exit $failed
