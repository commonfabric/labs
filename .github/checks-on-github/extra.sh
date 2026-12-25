#!/bin/bash
# Usage: extra.sh CF COMMIT NAME... Runs the checks that some pull requests have
# of their own, with the published COMMIT as the release before and CF as the
# new one. Runs in the folder that has the check on a previous deployment.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cf="$1"
commit="$2"
shift 2
[ $# = 0 ] && exit 0
old=$(deno run -A "$here/published.ts" "$commit" "$RUNNER_TEMP/release-before" | tail -1) || exit 1
unset GH_TOKEN
failed=0

# Runs "CF test" for each of two files.
both() { "$1" "$2" "$3" && "$1" "$2" "$4"; }

for name in "$@"; do
  out="$RUNNER_TEMP/$name"
  stores="$here/stores/store_check.py"
  case $name in
    press) what="Evidence of a press"
      run=(python3 -I "$here/press/check_press.py" "$old" "$cf" "$out") ;;
    reasons) what="Reasons of refusals in a space of the release before"
      run=(python3 -I "$stores" reasons "$old" "$cf" "$out") ;;
    homes) what="A home that cannot be opened"
      run=(python3 -I "$stores" homes "$old" "$cf" "$out") ;;
    scans) what="1,000 changes while the home cannot be opened"
      run=(python3 -I "$stores" scans "$cf" "$cf" "$out" 1000) ;;
    removed) what="A list with a reference to a removed row"
      run=(python3 -I "$here/rows/removed_rows.py" "$old" "$cf") ;;
    removed-tests) what="Pattern tests with a removed row"
      run=(both "$cf" test "$here/rows/removed-row/main.test.tsx"
        "$here/rows/removed-row/guarded.test.tsx") ;;
    services) what="Services by name, in stores of either program"
      run=(python3 -I "$here/rows/services.py" "$old" "$cf"
        "$GITHUB_WORKSPACE/patterns/examples/llm/main.tsx") ;;
    spaces) what="The time to open 1,000 spaces"
      run=(python3 -I "$here/rows/spaces.py" "$cf" 1000 --services) ;;
    *) echo "No check has the name $name"; exit 2 ;;
  esac
  echo "::group::$what"
  "${run[@]}" 2>&1 | tee "$out.txt"
  code=${PIPESTATUS[0]}
  echo "::endgroup::"
  {
    echo "### $what"
    echo
    if [ "$code" = 0 ]; then echo "No fault."; else echo "**Failed** (exit code $code)."; fi
    echo
    echo '```text'
    cut -c1-300 "$out.txt" | tail -100
    echo '```'
    echo
  } >> "$GITHUB_STEP_SUMMARY"
  [ "$code" = 0 ] || failed=1
done
exit $failed
