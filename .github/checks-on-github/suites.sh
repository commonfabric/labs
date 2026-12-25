#!/bin/bash
# Usage: suites.sh MAIN ITEM... Runs whole Rust test programs, with the tests
# that the continuous integration of the pull request runs too. Runs in the
# checkout. An ITEM is
#
#   libraries     the tests of all libraries
#   NAME          the integration tests with this name
#   CRATE/tests   all tests of this crate, in a group of its own
#   server_lib    all library tests of the server, in a group of its own
#   NAME=VALUE    a variable for the tests of this group
#   +             the start of another group, which runs after this one
#
# Tests that fail run once more on the commit MAIN, which is built in the
# folder ON_MAIN if this variable has one.
set -uo pipefail
main="$1"
shift
work="$(mktemp -d)"
on_main="${ON_MAIN:-$work}"
result=0
report() { tee -a "$GITHUB_STEP_SUMMARY"; }

# Prints a line for each program with its result, and then what failed.
results() {
  echo '```text'
  awk '/^ +Running /{ program = $NF; gsub(/.*\/|\)/, "", program) }
    /^test result: /{ print program ": " $0 }' "$1"
  grep -E '^test .* FAILED$|^error' "$1" | sort -u
  echo '```'
}

# Prints each test in whose output a projection differs from a new one. The
# tests in KNOWN_PANICS are left out.
wrong_projections() {
  awk '/^ +Running /{ name = "a test that the output does not name" }
    /^---- .* stdout ----$/{ name = $2 }
    /Incremental projection disagrees with fresh hydration/{ print name }' "$1" |
    sort -u | grep -vxF -f <(tr ' ' '\n' <<< "${KNOWN_PANICS:--}")
}

# Runs the group with the items "$@".
group() {
  local item code failed programs variables=() options=() from=() arguments=() panics
  for item in "$@"; do
    case $item in
      # The output of a test that passes shows the panics of its threads.
      CF_CHECK_LOADS=1) variables+=("$item") arguments=(-- --show-output) ;;
      *=*) variables+=("$item") ;;
      libraries) from=(--workspace) options+=(--lib) ;;
      server_lib) from=(-p commonfabric-core-server) options+=(--lib) ;;
      */tests) from=(-p "commonfabric-core-${item%/tests}") ;;
      *) from=(--workspace) options+=(--test "$item") ;;
    esac
  done
  (cd runtime/core &&
    env "${variables[@]}" cargo test --locked --no-fail-fast "${from[@]}" "${options[@]}" "${arguments[@]}") 2>&1 |
    tee "$work/tests.txt"
  code=${PIPESTATUS[0]}
  {
    echo "### Rust tests: $*"
    echo
    echo "Exit code $code."
    echo
    results "$work/tests.txt"
  } | report
  mapfile -t panics < <(wrong_projections "$work/tests.txt")
  if [ "${#panics[@]}" != 0 ]; then
    result=1
    printf 'A projection was wrong in: %s\n' "${panics[@]}" | report
  fi
  [ "$code" = 0 ] && return
  result=1

  mapfile -t failed < <(sed -nE 's/^test (.*) \.\.\. FAILED$/\1/p' "$work/tests.txt" | sort -u)
  # Cargo ends with the options that select each failed program.
  mapfile -t programs < <(sed -nE 's/^ +`-p [^ ]+ (--lib|--test [^ `]+)`$/\1/p' "$work/tests.txt" |
    sort -u | tr ' ' '\n')
  if [ "${#failed[@]}" = 0 ] || [ "${#programs[@]}" = 0 ]; then return; fi
  [ -d "$on_main/main" ] || git worktree add --quiet --detach "$on_main/main" "$main"
  # Two checkouts must not share the folder of a build.
  (cd "$on_main/main/runtime/core" &&
    env "${variables[@]}" CARGO_TARGET_DIR="$on_main/target" cargo test --locked --workspace \
      --no-fail-fast "${programs[@]}" -- --exact "${failed[@]}") 2>&1 |
    tee "$work/main.txt"
  {
    echo "### The failed tests on main \`$main\`"
    echo
    results "$work/main.txt" | grep -v ' 0 passed; 0 failed'
  } | report
}

items=()
for item in "$@" +; do
  if [ "$item" != + ]; then
    items+=("$item")
    continue
  fi
  [ "${#items[@]}" = 0 ] || group "${items[@]}"
  items=()
done
exit "$result"
