#!/bin/bash
# Usage: tree.sh MAIN PULL... Merges the commit MAIN and the head of each
# further PULL into the checked out head of the first PULL, and starts the
# report of this job. The list of the compiler's changes, to which each change
# adds its line at the end, takes the lines of both sides.
set -euo pipefail
main="$1" first="$2"
shift 2
report() { tee -a "$GITHUB_STEP_SUMMARY"; }

# Joins the conflicting file $1 where both sides only add lines of its list.
join_list() {
  local side other
  for side in 1 2 3; do git show ":$side:$1" > "$RUNNER_TEMP/list-$side"; done
  for side in 2 3; do
    # What the side changes, without the lines that it adds to the list.
    other=$(diff "$RUNNER_TEMP/list-1" "$RUNNER_TEMP/list-$side" |
      sed -n '/^[<>]/p' | sed -E '/^>     (".*",|\/\/.*)$/d')
    [ -z "$other" ] || return 1
  done
  git merge-file -p --union "$RUNNER_TEMP/list-2" "$RUNNER_TEMP/list-1" \
    "$RUNNER_TEMP/list-3" > "$1"
}

# Merges the commit $1, which the report calls $2.
merge() {
  local as=(-c user.name=checks -c user.email=checks@localhost)
  git "${as[@]}" merge --quiet --no-edit "$1" && return
  local list=runtime/core/compiler/src/version.rs conflicts
  conflicts=$(git diff --name-only --diff-filter=U)
  if [ "$conflicts" = "$list" ] && join_list "$list"; then
    git add "$list"
    git "${as[@]}" commit --quiet --no-edit
    echo "- The list in \`$list\` has the lines of both sides." | report
    return
  fi
  {
    echo "**Nothing ran: $2 conflicts.**"
    echo
    sed 's/^/- /' <<< "$conflicts"
  } | report
  echo "::error::$2 conflicts"
  exit 1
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
