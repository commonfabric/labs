#!/bin/bash
# Usage: loads.sh MAIN [PULL...] Runs the tests that notice a page that the
# server wrongly leaves out after a commit. With CF_CHECK_LOADS=1 it also
# evaluates each page that it leaves out and compares. Without a PULL they run
# in the checkout as it is, and otherwise in a tree of each PULL with MAIN.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
main="$1"
shift
ON_MAIN="$(mktemp -d)"
export ON_MAIN GITHUB_STEP_SUMMARY="${GITHUB_STEP_SUMMARY:-/dev/null}"
tests() {
  "$here/suites.sh" "$main" CF_CHECK_LOADS=1 server_lib + \
    CF_CHECK_LOADS=1 gesture_delivery space_admin_wire
}

[ $# -gt 0 ] || { tests; exit; }
result=0
for pull in "$@"; do
  git fetch --quiet origin "refs/pull/$pull/head" &&
    git checkout --quiet --force --detach FETCH_HEAD &&
    "$here/tree.sh" "$main" "$pull" && tests
  code=$?
  echo "== LOADS #$pull ends with $code"
  [ $code = 0 ] || result=1
done
exit $result
