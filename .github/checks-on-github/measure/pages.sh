#!/usr/bin/env bash
# Usage: pages.sh COMMIT (in runtime/core, with COMMIT checked out)
# Measures pages with references to rows of a long list, in COMMIT and in main
# with the test file of COMMIT, each twice and in both orders.
set -uo pipefail
commit=$1
file=runtime/core/server/tests/engine_verb_routing.rs
root=$(git rev-parse --show-toplevel)
main=$RUNNER_TEMP/main
git worktree add --quiet --detach "$main" origin/main || exit 1
git show "$commit:$file" > "$main/$file"
echo "== change: $(git log -1 --format='%h %s')"
echo "== main: $(git -C "$main" log -1 --format='%h %s')"

# Each checkout has a build folder of its own. In a common one, cargo takes the
# crates of the first checkout for those of the second.
build() { # CHECKOUT ; prints the path of the test program
  (cd "$1/runtime/core" && CARGO_TARGET_DIR=$PWD/target cargo test --release --locked \
    -p commonfabric-core-server --test engine_verb_routing --no-run \
    --message-format=json-render-diagnostics) |
    jq -r 'select(.reason == "compiler-artifact" and .executable != null
      and .target.name == "engine_verb_routing") | .executable'
}
change_program=$(build "$root")
[ -x "$change_program" ] || { echo "== The change does not compile"; exit 1; }
main_program=$(build "$main")
[ -x "$main_program" ] || echo "== The test file does not compile on main"

[ "$change_program" != "$main_program" ] || { echo "== Both are one program"; exit 1; }

code=0
measure() { # NAME CHECKOUT PROGRAM MEASURE_REMOVED ROUND
  [ -x "$3" ] || return 0
  echo "== $1, run $5, load before it: $(cut -d' ' -f1-3 /proc/loadavg)"
  (cd "$2/runtime/core/server" && CARGO_MANIFEST_DIR=$PWD MEASURE_REMOVED=$4 \
    timeout 1500 "$3" --exact --nocapture measure_pages_with_references) ||
    { echo "== $1, run $5 failed with status $?"; code=1; }
}
measure change "$root" "$change_program" 1 1
measure main "$main" "$main_program" 0 1
measure main "$main" "$main_program" 0 2
measure change "$root" "$change_program" 1 2
exit $code
