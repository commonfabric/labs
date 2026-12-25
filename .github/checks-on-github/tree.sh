#!/bin/bash
# Usage: tree.sh MAIN PULL... Merges the commit MAIN and the head of each
# further PULL into the checked out head of the first PULL, and starts the
# report of this job. Where a branch still adds a line to the closed list of the
# compiler's changes, main's list stays and the line gets a file of its own in
# plan-changes/.
set -euo pipefail
main="$1" first="$2"
shift 2
report() { tee -a "$GITHUB_STEP_SUMMARY"; }

# Keeps main's file $1 and writes each line that the branch $2 adds to its list
# into a file. Fails where the branch changes anything else in the file.
move_lines() {
  local side branch="" added name count=0
  git show "$main:$1" > "$RUNNER_TEMP/list-main"
  for side in 1 2 3; do git show ":$side:$1" > "$RUNNER_TEMP/list-$side"; done
  if cmp -s "$RUNNER_TEMP/list-3" "$RUNNER_TEMP/list-main"; then
    branch=2
  elif cmp -s "$RUNNER_TEMP/list-2" "$RUNNER_TEMP/list-main"; then
    branch=3
  else
    return 1
  fi
  added=$(diff "$RUNNER_TEMP/list-1" "$RUNNER_TEMP/list-$branch" |
    sed -n '/^[<>]/p')
  [ -z "$(sed -E '/^>     (".*",|\/\/.*)$/d' <<< "$added")" ] || return 1
  cp "$RUNNER_TEMP/list-main" "$1"
  name=$(tr 'A-Z' 'a-z' <<< "$2" | tr -c 'a-z0-9\n' '-')
  while read -r line; do
    count=$((count + 1))
    printf '%s\n' "$line" \
      > "$changes/$name$([ $count = 1 ] || echo "-$count").txt"
  done < <(sed -nE 's/^>     "(.*)",$/\1/p' <<< "$added")
  [ $count -gt 0 ]
}

# Merges the commit $1, which the report calls $2. The pull request $3 is the
# side that is not main.
merge() {
  local as=(-c user.name=checks -c user.email=checks@localhost)
  git "${as[@]}" merge --quiet --no-edit "$1" && return
  local list=runtime/core/compiler/src/version.rs conflicts
  local changes=runtime/core/compiler/plan-changes
  conflicts=$(git diff --name-only --diff-filter=U)
  if [ "$conflicts" = "$list" ] && move_lines "$list" "$3"; then
    git add "$list" "$changes"
    git "${as[@]}" commit --quiet --no-edit
    echo "- The line of #$3 in \`$list\` is a file in \`$changes\`." | report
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
merge "$main" "main" "$first"
for pull in "$@"; do
  git fetch --quiet origin "refs/pull/$pull/head"
  head=$(git rev-parse FETCH_HEAD)
  echo "- #$pull: \`$head\`" | report
  merge "$head" "#$pull" "$pull"
done
echo | report
