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
# Only the downloads get the token, and no program that a check starts.
export -n GH_TOKEN
old=$(GH_TOKEN="$GH_TOKEN" deno run -A "$here/published.ts" "$commit" "$RUNNER_TEMP/release-before" | tail -1) || exit 1
failed=0

# Runs "CF test" for each of two files.
both() { "$1" "$2" "$3" && "$1" "$2" "$4"; }

# Runs all pattern tests of the checkout. If one fails, all run again with the
# release before, to see which of the two programs is right.
patterns() { # CF BEFORE
  "$1" test "$GITHUB_WORKSPACE/patterns/" && return 0
  echo "== The same tests with the release before"
  "$2" test "$GITHUB_WORKSPACE/patterns/" &&
    echo "== RESULT: all pass with the release before"
  return 1
}

# Succeeds if the check of the commands finds a fault with 57846c0882, which
# has no evidence of a press.
earlier() {
  local before
  before=$(GH_TOKEN="$GH_TOKEN" deno run -A "$here/published.ts" 57846c0882 "$RUNNER_TEMP/without-evidence" | tail -1) || return 1
  if python3 -I "$here/press/check_commands.py" "$before" "$1" "$2"; then
    echo "== RESULT: FAULT, no difference to 57846c0882"
    return 1
  fi
  echo "== RESULT: the check fails with 57846c0882, as it has to"
}

# Succeeds if the check of the open tab, damaged as KIND says, prints WANTED.
damaged() { # KIND WANTED OLD NEW DIR
  deno run -A "$here/open-tab/open_tab.ts" "$3" "$4" "$5" "--break=$1" 2>&1 |
    tee "$5.damaged"
  if grep -q "$2" "$5.damaged"; then
    echo "== RESULT: the check notices --break=$1, as it has to"
  else
    echo "== RESULT: FAULT, the check does not notice --break=$1"
    return 1
  fi
}

# Succeeds if a page of OLD shows the error after the way back from 31261e72ff,
# which stores a device under the name that OLD reads.
control() { # OLD DIR
  local newer
  newer=$(GH_TOKEN="$GH_TOKEN" deno run -A "$here/published.ts" 31261e72ff "$RUNNER_TEMP/release-control" | tail -1) || return 1
  deno run -A "$here/open-tab/device_back.ts" "$1" "$newer" "$2" --wants=invalid
}

for name in "$@"; do
  # NAME@COMMIT has a release before of its own.
  if [[ $name = *@* ]]; then
    commit=${name#*@} name=${name%@*}
    old=$(GH_TOKEN="$GH_TOKEN" deno run -A "$here/published.ts" "$commit" "$RUNNER_TEMP/release-$commit" | tail -1) || exit 1
  fi
  out="$RUNNER_TEMP/$name-$commit"
  stores="$here/stores/store_check.py"
  case $name in
    press) what="Evidence of a press"
      run=(python3 -I "$here/press/check_press.py" "$old" "$cf" "$out") ;;
    reasons) what="Reasons of refusals in a space of the release before"
      run=(python3 -I "$stores" reasons "$old" "$cf" "$out") ;;
    homes) what="A home that cannot be opened"
      run=(python3 -I "$stores" homes "$old" "$cf" "$out") ;;
    labels) what="A stricter label in a store that either program goes on with"
      run=(python3 -I "$stores" labels "$old" "$cf" "$out") ;;
    scans) what="1,000 changes while the home cannot be opened"
      run=(python3 -I "$stores" scans "$cf" "$cf" "$out" 1000) ;;
    removed) what="A list with a reference to a removed row"
      run=(python3 -I "$here/rows/removed_rows.py" "$old" "$cf") ;;
    removed-search) what="The same with a search over that list"
      run=(env SEARCH=1 python3 -I "$here/rows/removed_rows.py" "$old" "$cf") ;;
    removed-tests) what="Pattern tests with a removed row"
      run=(both "$cf" test "$here/rows/removed-row/main.test.tsx"
        "$here/rows/removed-row/guarded.test.tsx") ;;
    services) what="Services by name, in stores of either program"
      run=(python3 -I "$here/rows/services.py" "$old" "$cf"
        "$GITHUB_WORKSPACE/patterns/examples/llm/main.tsx") ;;
    commands) what="Commands with the evidence of a press"
      run=(python3 -I "$here/press/check_commands.py" "$old" "$cf" "$out") ;;
    commands-earlier) what="The same with 57846c0882, where it has to fail"
      run=(earlier "$cf" "$out") ;;
    older-card) what="A card whose list has a new field after a save"
      run=(python3 -I "$here/rows/older_card.py" "$old" "$cf") ;;
    optional-field) what="An optional field, with $commit as the release before"
      run=(python3 -I "$here/rows/optional_field.py" "$old" "$cf") ;;
    index-change) what="Lists whose indexes change, with $commit as the release before"
      run=(python3 -I "$here/rows/index-change/index_change.py" "$old" "$cf") ;;
    one-index-set) what="Two patterns with different indexes on one list"
      run=(python3 -I "$here/rows/one-index-set/one_index_set.py" "$old" "$cf") ;;
    one-index-set-large) what="The same with 200,000 lines"
      run=(env FILL=400 python3 -I "$here/rows/one-index-set/one_index_set.py" "$old" "$cf") ;;
    half-index) what="A text index whose build was killed, opened by either program"
      run=(python3 -I "$here/rows/half_index.py" "$old" "$cf") ;;
    half-index-mail) what="The same with 40,000 messages and an index that is built again"
      run=(python3 "$here/rows/wayback/wayback.py" "$cf" "$old"
        "$GITHUB_WORKSPACE/runtime/core/workloads/mail/main.ts" 40000) ;;
    way-back) what="The way back to $commit with a wish that has no value"
      run=(python3 -I "$here/rows/way_back_beside_a_wish.py" "$old" "$cf") ;;
    while-saving) what="What others notice while a save builds an index"
      run=(python3 -I "$here/rows/one-index-set/while_saving.py" "$old" "$cf") ;;
    patterns) what="All pattern tests"
      run=(patterns "$cf" "$old") ;;
    spaces) what="The time to open 1,000 spaces"
      run=(python3 -I "$here/rows/spaces.py" "$cf" 1000 --services) ;;
    branch-refusal) what="A refused event in the log of a branch, with $commit as the release before"
      run=(python3 -I "$here/rows/branch_refusal.py" "$old" "$cf") ;;
    open-tab) what="A tab that stays open while the program changes, with $commit as the release before"
      run=(deno run -A "$here/open-tab/open_tab.ts" "$old" "$cf" "$out") ;;
    open-tab-strict) what="The same, where each difference of the sub-pattern is a fault"
      run=(deno run -A "$here/open-tab/open_tab.ts" "$old" "$cf" "$out" --strict-part) ;;
    open-tab-frames | open-tab-text) what="The same with a damaged tab (${name#open-tab-})"
      run=(damaged "${name#open-tab-}" "^== RESULT: [0-9]* faults" "$old" "$cf" "$out") ;;
    open-tab-reload) what="The same with a tab that is loaded again"
      run=(damaged reload "the tab was RELOADED" "$old" "$cf" "$out") ;;
    device-back) what="A signed-in browser profile over a change to this program and back to $commit"
      run=(deno run -A "$here/open-tab/device_back.ts" "$old" "$cf" "$out") ;;
    device-back-kept) what="The same, where a sign-in after the way back is a fault"
      run=(deno run -A "$here/open-tab/device_back.ts" "$old" "$cf" "$out" --wants=back) ;;
    device-back-control) what="The same with 31261e72ff in the place of this program, where $commit has to show the error"
      run=(control "$old" "$out") ;;
    branch-older) what="A branch of the newer program in $commit, with differences reported"
      run=(deno run -A "$here/branch-older/branch_older_server.ts" "$old" "$cf" "$out" --report) ;;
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
