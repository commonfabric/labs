#!/bin/bash
# Usage: previous.sh CF COMMIT... Lets CF go on with a deployment of each
# published COMMIT, and that one with what CF left. The word `self` in place of
# a COMMIT takes a copy of CF as the previous program. Runs in the folder that has
# the check; the check writes its own report.
set -uo pipefail
cf="$1"
shift
failed=0
for commit in "$@"; do
  echo "## Going on with a deployment of $commit" >> "$GITHUB_STEP_SUMMARY"
  # A release from before this field does not start with it.
  unset CHECK_WITHOUT_SERVICES
  previous="$commit"
  if [ "$commit" = self ]; then
    mkdir -p "$RUNNER_TEMP/self"
    cp "$cf" "$RUNNER_TEMP/self/cf"
    git -C "$GITHUB_WORKSPACE" rev-parse HEAD > "$RUNNER_TEMP/self/SOURCE_COMMIT"
    previous="$RUNNER_TEMP/self/cf"
  elif ! git show "$commit:runtime/core/server/src/launch.rs" | grep -q '^    services: '; then
    export CHECK_WITHOUT_SERVICES=1
  fi
  deno task -q open-previous-deployment --previous "$previous" --next "$cf"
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
