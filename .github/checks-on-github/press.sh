#!/bin/bash
# Usage: press.sh CF COMMIT. Runs press/check_press.py with the published COMMIT
# as the release before and CF as the new one. Runs in the folder that has the
# check on a previous deployment.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
old=$(deno run -A "$here/published.ts" "$2" "$RUNNER_TEMP/press-old" | tail -1) || exit 1
unset GH_TOKEN
python3 -I "$here/press/check_press.py" "$old" "$1" "$RUNNER_TEMP/press" 2>&1 |
  tee "$RUNNER_TEMP/press.txt"
code=${PIPESTATUS[0]}
{
  echo "### The evidence of a press, with \`$2\` as the release before"
  echo
  [ "$code" = 0 ] && echo "No fault." || echo "**Failed** (exit code $code)."
  echo
  echo '```text'
  cut -c1-300 "$RUNNER_TEMP/press.txt" | tail -60
  echo '```'
  echo
} >> "$GITHUB_STEP_SUMMARY"
exit "$code"
